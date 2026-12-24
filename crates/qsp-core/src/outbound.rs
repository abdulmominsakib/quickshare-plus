use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use prost::Message;
use rand::rngs::OsRng;
use rand::RngCore;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use tokio::time::{interval, timeout};
use tracing::{debug, warn};

use crate::crypto::{DerivedKeys, SecureChannel, Ukey2ClientHandshake};
use crate::endpoint::EndpointInfo;
use crate::error::{CancellationReason, QspError, Result};
use crate::framing::{
    configure_turbo_socket, read_frame, send_secure, write_frame, FILE_CHUNK_SIZE,
    buffer_byte_chunk, PayloadBuffers, SANE_FRAME_LENGTH,
};
use crate::inbound::{
    build_ack_safe_disconnect, build_keepalive_frame, rand_id, send_bytes_payload,
    send_disconnection,
};
use crate::proto::offline::{
    connection_request_frame::Medium,
    connection_response_frame::ResponseStatus,
    offline_frame::Version as OfflineVersion,
    payload_transfer_frame::{
        payload_chunk::Flags as ChunkFlags, payload_header::PayloadType, PacketType, PayloadChunk,
        PayloadHeader,
    },
    v1_frame::FrameType as OfflineFrameType,
    ConnectionRequestFrame, ConnectionResponseFrame, OfflineFrame, OsInfo, PayloadTransferFrame,
    V1Frame,
};
use crate::proto::sharing_nearby::{
    connection_response_frame::Status as SharingStatus,
    file_metadata::Type as ProtoFileType,
    frame::Version as SharingVersion,
    introduction_frame::SharingUseCase,
    text_metadata::Type as ProtoTextType,
    v1_frame::FrameType as SharingFrameType,
    FileMetadata as ProtoFileMetadata, Frame as SharingFrame, IntroductionFrame,
    PairedKeyEncryptionFrame, PairedKeyResultFrame, TextMetadata as ProtoTextMetadata,
    V1Frame as SharingV1Frame,
};
use crate::qr::QuickShareQrSender;
use crate::safety::{sanitize_outbound_name, StagedFile};
use crate::types::{
    CompletedTransfer, DeviceType, QspEvent, RemoteDeviceInfo, TextKind, TransferDirection,
    TransferProgress,
};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(65);
const ACK_TIMEOUT: Duration = Duration::from_secs(30);
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);
/// How long to wait for the receiver to ack/close after a text payload.
const TEXT_ACK_WAIT: Duration = Duration::from_secs(3);
/// How long to wait for the peer's disconnect ack / EOF before dropping the socket.
const DISCONNECT_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub enum OutboundPayload {
    Files(Vec<StagedFile>),
    Text {
        content: String,
        kind: TextKind,
        title: String,
    },
}

enum OutboundReadEvent {
    Sharing(Box<SharingFrame>),
    PayloadAck(i64),
    SafeDisconnectAck,
    /// The peer ended the session itself: a Disconnection frame, or a plain end of stream.
    Closed,
    /// The connection broke. Bytes already written may never have reached the peer.
    Lost,
    Error(QspError),
}

/// Whether a peer that ended the session has taken every file.
///
/// Acking file payloads is optional: many phones never do it, and just disconnect once they
/// have everything. A peer that acked some files does support it, so a missing ack from that
/// one means the file was not saved.
fn close_means_delivered(
    completed_files: usize,
    total_files: usize,
    pending_acks: &HashSet<i64>,
) -> bool {
    let acked = total_files - pending_acks.len();
    completed_files == total_files && (acked == 0 || pending_acks.is_empty())
}

fn is_sharing_cancel(sf: &SharingFrame) -> bool {
    sf.v1.as_ref().and_then(|v| v.r#type) == Some(SharingFrameType::Cancel as i32)
}

enum FileChunkMsg {
    Data {
        payload_id: i64,
        file_name: String,
        parent_folder: Option<String>,
        total_size: i64,
        offset: i64,
        index: i32,
        bytes: Vec<u8>,
        is_last: bool,
    },
    Error(QspError),
}

/// Quick Share carries folder structure in `parent_folder` and keeps `name` a plain file name,
/// so a receiver without folder support still saves the file under a sensible name.
fn split_parent_folder(relative: &str) -> (Option<String>, String) {
    match relative.rsplit_once('/') {
        Some((dir, name)) if !dir.is_empty() => (Some(dir.to_string()), name.to_string()),
        _ => (None, relative.to_string()),
    }
}

pub async fn connect_any(addresses: &[SocketAddr]) -> Result<TcpStream> {
    let mut last_err = None;
    for addr in addresses {
        match timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(e)) => last_err = Some(e),
            Err(_) => {
                last_err = Some(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "Connection timed out",
                ))
            }
        }
    }
    Err(QspError::Io(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::NotConnected, "No reachable address")
    })))
}

#[allow(clippy::too_many_arguments)]
pub async fn run_outbound_session(
    transfer_id: String,
    local_device_name: String,
    local_device_type: DeviceType,
    local_endpoint_id: String,
    target_device: RemoteDeviceInfo,
    payload: OutboundPayload,
    qr_sender: Option<Arc<QuickShareQrSender>>,
    event_tx: broadcast::Sender<QspEvent>,
    cancel_rx: oneshot::Receiver<()>,
) -> Result<()> {
    let res = run_outbound_session_inner(
        &transfer_id,
        local_device_name,
        local_device_type,
        local_endpoint_id,
        target_device,
        payload,
        qr_sender,
        &event_tx,
        cancel_rx,
    )
    .await;

    // The single place a failed send is reported, whichever step it failed at. Without it the
    // UI would stay on "Connecting…" when the device cannot be reached.
    if let Err(ref e) = res {
        warn!("Outbound transfer {transfer_id} failed: {}", e.technical());
        let _ = event_tx.send(QspEvent::TransferFailed {
            transfer_id,
            direction: TransferDirection::Outbound,
            error: e.user_message(),
        });
    }
    res
}

type HandshakeOutput = (
    tokio::net::tcp::OwnedReadHalf,
    Arc<Mutex<tokio::net::tcp::OwnedWriteHalf>>,
    DerivedKeys,
);

/// Connect, run UKEY2 and exchange ConnectionResponse frames (steps 1-3).
async fn connect_and_handshake(
    transfer_id: &str,
    local_device_name: &str,
    local_device_type: DeviceType,
    local_endpoint_id: String,
    target_device: &RemoteDeviceInfo,
    event_tx: &broadcast::Sender<QspEvent>,
) -> Result<HandshakeOutput> {
    let stream = connect_any(&target_device.addresses).await?;
    configure_turbo_socket(&stream);
    let (mut reader, writer_raw) = stream.into_split();
    let writer = Arc::new(Mutex::new(writer_raw));

    // 1. Send ConnectionRequest
    let ep_info = EndpointInfo::new(local_device_name, local_device_type, None);
    let conn_req = OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::ConnectionRequest as i32),
            connection_request: Some(ConnectionRequestFrame {
                endpoint_id: Some(local_endpoint_id),
                endpoint_name: Some(local_device_name.as_bytes().to_vec()),
                mediums: vec![Medium::WifiLan as i32],
                endpoint_info: Some(ep_info.serialize()),
                ..Default::default()
            }),
            ..Default::default()
        }),
    };
    {
        let mut w = writer.lock().await;
        write_frame(&mut *w, &conn_req.encode_to_vec()).await?;
    }

    // 2. UKEY2 ClientInit -> ServerInit -> ClientFinish
    let hs = Ukey2ClientHandshake::start();
    {
        let mut w = writer.lock().await;
        write_frame(&mut *w, &hs.client_init_raw).await?;
    }

    let server_init_raw = timeout(HANDSHAKE_TIMEOUT, read_frame(&mut reader))
        .await
        .map_err(|_| QspError::Canceled(CancellationReason::TimedOut))??;
    let keys = hs.finish(&server_init_raw)?;

    {
        let mut w = writer.lock().await;
        write_frame(&mut *w, &hs.client_finish_raw).await?;

        #[allow(deprecated)]
        let conn_resp = OfflineFrame {
            version: Some(OfflineVersion::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OfflineFrameType::ConnectionResponse as i32),
                connection_response: Some(ConnectionResponseFrame {
                    status: Some(0),
                    handshake_data: None,
                    response: Some(ResponseStatus::Accept as i32),
                    os_info: Some(OsInfo {
                        r#type: Some(crate::inbound::local_os_type() as i32),
                    }),
                    multiplex_socket_bitmask: None,
                    nearby_connections_version: None,
                    safe_to_disconnect_version: Some(6),
                    location_hint: None,
                    keep_alive_timeout_millis: None,
                }),
                ..Default::default()
            }),
        };
        write_frame(&mut *w, &conn_resp.encode_to_vec()).await?;
    }

    let _ = event_tx.send(QspEvent::OutboundConnected {
        transfer_id: transfer_id.to_string(),
        pin_code: keys.pin_code.clone(),
        peer_fingerprint: keys.peer_fingerprint.clone(),
    });

    // 3. Wait for peer ConnectionResponse (plaintext). Keep-alives and unrelated frames are
    // skipped, bounded by one overall deadline.
    let resp_deadline = tokio::time::Instant::now() + HANDSHAKE_TIMEOUT;
    let peer_resp = loop {
        let raw = match tokio::time::timeout_at(resp_deadline, read_frame(&mut reader)).await {
            Ok(r) => r?,
            Err(_) => return Err(QspError::Timeout("ConnectionResponse")),
        };
        match OfflineFrame::decode(raw.as_slice()) {
            Ok(off)
                if off.v1.as_ref().and_then(|v| v.connection_response.as_ref()).is_some() =>
            {
                break off;
            }
            Ok(off) => debug!(
                "Skipping frame type {:?} while awaiting ConnectionResponse",
                off.v1.as_ref().and_then(|v| v.r#type)
            ),
            Err(e) => debug!("Skipping undecodable frame while awaiting ConnectionResponse: {e}"),
        }
    };
    let accepted = peer_resp
        .v1
        .as_ref()
        .and_then(|v| v.connection_response.as_ref())
        .and_then(|cr| cr.response)
        == Some(ResponseStatus::Accept as i32);
    if !accepted {
        warn!("Peer rejected the connection (ConnectionResponse != Accept)");
        return Err(QspError::Canceled(CancellationReason::UserRejected));
    }
    Ok((reader, writer, keys))
}

#[allow(clippy::too_many_arguments)]
async fn run_outbound_session_inner(
    transfer_id: &str,
    local_device_name: String,
    local_device_type: DeviceType,
    local_endpoint_id: String,
    target_device: RemoteDeviceInfo,
    payload: OutboundPayload,
    qr_sender: Option<Arc<QuickShareQrSender>>,
    event_tx: &broadcast::Sender<QspEvent>,
    mut cancel_rx: oneshot::Receiver<()>,
) -> Result<()> {
    let (mut reader, writer, keys) = tokio::select! {
        res = connect_and_handshake(
            transfer_id,
            &local_device_name,
            local_device_type,
            local_endpoint_id,
            &target_device,
            event_tx,
        ) => res?,
        _ = &mut cancel_rx => {
            return Err(QspError::Canceled(CancellationReason::UserCanceled));
        }
    };

    // Encrypted channel active
    let mut rx_channel = SecureChannel::new(&keys);
    let tx_channel = Arc::new(Mutex::new(SecureChannel::new(&keys)));

    // All sends go through send_secure (writer lock, then channel lock, held across the
    // write) so sequence numbers reach the wire in order from every task.
    let send_encrypted = {
        let writer = Arc::clone(&writer);
        let tx_channel = Arc::clone(&tx_channel);
        move |frame: OfflineFrame| {
            let writer = Arc::clone(&writer);
            let tx_channel = Arc::clone(&tx_channel);
            async move { send_secure(&writer, &tx_channel, frame.encode_to_vec()).await }
        }
    };

    // Keep-Alive task
    let keepalive_writer = Arc::clone(&writer);
    let keepalive_tx = Arc::clone(&tx_channel);
    let keepalive_task = tokio::spawn(async move {
        let mut ticker = interval(KEEP_ALIVE_INTERVAL);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let ka = build_keepalive_frame(false);
            if send_secure(&keepalive_writer, &keepalive_tx, ka.encode_to_vec())
                .await
                .is_err()
            {
                break;
            }
        }
    });

    // Background encrypted reader loop so we receive ACKs, Cancel, KeepAlive concurrently with sending
    let (rx_ev_tx, mut rx_ev_rx) = mpsc::channel::<OutboundReadEvent>(64);
    let ack_writer = Arc::clone(&writer);
    let ack_tx = Arc::clone(&tx_channel);
    let reader_task = tokio::spawn(async move {
        let mut payload_bufs = PayloadBuffers::new();
        loop {
            let raw = match read_frame(&mut reader).await {
                Ok(r) => r,
                Err(QspError::Io(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    let _ = rx_ev_tx.send(OutboundReadEvent::Closed).await;
                    break;
                }
                Err(QspError::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                            | std::io::ErrorKind::BrokenPipe
                    ) =>
                {
                    let _ = rx_ev_tx.send(OutboundReadEvent::Lost).await;
                    break;
                }
                Err(e) => {
                    let _ = rx_ev_tx.send(OutboundReadEvent::Error(e)).await;
                    break;
                }
            };
            let plain = match rx_channel.decrypt_frame(&raw) {
                Ok(p) => p,
                Err(e) => {
                    let _ = rx_ev_tx.send(OutboundReadEvent::Error(e)).await;
                    break;
                }
            };
            let off = match OfflineFrame::decode(plain.as_slice()) {
                Ok(o) => o,
                Err(e) => {
                    let _ = rx_ev_tx.send(OutboundReadEvent::Error(e.into())).await;
                    break;
                }
            };
            let Some(v1) = off.v1 else {
                continue;
            };
            match OfflineFrameType::try_from(v1.r#type.unwrap_or(0)) {
                Ok(OfflineFrameType::KeepAlive) => {
                    if v1.keep_alive.as_ref().and_then(|k| k.ack) != Some(true) {
                        let ka = build_keepalive_frame(true);
                        let _ = send_secure(&ack_writer, &ack_tx, ka.encode_to_vec()).await;
                    }
                }
                Ok(OfflineFrameType::Disconnection) => {
                    if let Some(d) = &v1.disconnection {
                        if d.ack_safe_to_disconnect == Some(true) {
                            let _ = rx_ev_tx.send(OutboundReadEvent::SafeDisconnectAck).await;
                        } else if d.request_safe_to_disconnect == Some(true) {
                            let ack = build_ack_safe_disconnect();
                            let _ = send_secure(&ack_writer, &ack_tx, ack.encode_to_vec()).await;
                        }
                    }
                    let _ = rx_ev_tx.send(OutboundReadEvent::Closed).await;
                    break;
                }
                Ok(OfflineFrameType::PayloadTransfer) => {
                    let Some(pt) = v1.payload_transfer else {
                        continue;
                    };
                    if pt.packet_type == Some(PacketType::PayloadAck as i32) {
                        if let Some(pid) = pt.payload_header.and_then(|h| h.id) {
                            let _ = rx_ev_tx.send(OutboundReadEvent::PayloadAck(pid)).await;
                        }
                        continue;
                    }
                    if pt.packet_type == Some(PacketType::Control as i32) {
                        if let Some(cm) = &pt.control_message {
                            match cm.event {
                                Some(3) => {
                                    if let Some(pid) = pt.payload_header.and_then(|h| h.id) {
                                        let _ = rx_ev_tx
                                            .send(OutboundReadEvent::PayloadAck(pid))
                                            .await;
                                    }
                                }
                                Some(2) => {
                                    let _ = rx_ev_tx
                                        .send(OutboundReadEvent::Error(QspError::Canceled(
                                            CancellationReason::UserCanceled,
                                        )))
                                        .await;
                                    break;
                                }
                                Some(1) => {
                                    let _ = rx_ev_tx
                                        .send(OutboundReadEvent::Error(QspError::Protocol(
                                            "Receiver reported a payload error".into(),
                                        )))
                                        .await;
                                    break;
                                }
                                _ => {}
                            }
                        }
                        continue;
                    }
                    let (Some(header), Some(chunk)) = (pt.payload_header, pt.payload_chunk) else {
                        continue;
                    };
                    let Some(pid) = header.id else {
                        continue;
                    };
                    let hdr_total = header.total_size.unwrap_or(0);
                    if hdr_total < 0 || (hdr_total as usize) > SANE_FRAME_LENGTH {
                        continue;
                    }
                    if let Err(e) = buffer_byte_chunk(
                        &mut payload_bufs,
                        pid,
                        hdr_total,
                        chunk.body.as_deref().unwrap_or_default(),
                    ) {
                        let _ = rx_ev_tx.send(OutboundReadEvent::Error(e)).await;
                        break;
                    }
                    let is_last = (chunk.flags.unwrap_or(0) & (ChunkFlags::LastChunk as i32)) != 0;
                    if is_last {
                        let (_, bytes) = payload_bufs.remove(&pid).unwrap();
                        if let Ok(sf) = SharingFrame::decode(bytes.as_slice()) {
                            if rx_ev_tx.send(OutboundReadEvent::Sharing(Box::new(sf))).await.is_err() {
                                break;
                            }
                        }
                    }
                }
                _ => {
                    debug!("Unhandled offline frame in outbound reader");
                }
            }
        }
    });

    let res = run_outbound_transfer_body(
        transfer_id,
        &target_device,
        &payload,
        qr_sender,
        &keys.auth_string,
        &keys.peer_fingerprint,
        &send_encrypted,
        &mut rx_ev_rx,
        &mut cancel_rx,
        event_tx,
    )
    .await;

    keepalive_task.abort();
    // Close the write half gracefully (FIN after queued data) so the peer sees a clean EOF.
    {
        let mut w = writer.lock().await;
        let _ = w.shutdown().await;
    }
    reader_task.abort();
    res
}

#[allow(clippy::too_many_arguments)]
async fn run_outbound_transfer_body<F, Fut>(
    transfer_id: &str,
    target_device: &RemoteDeviceInfo,
    payload: &OutboundPayload,
    qr_sender: Option<Arc<QuickShareQrSender>>,
    auth_string: &[u8; 32],
    peer_fingerprint: &str,
    send_encrypted: &F,
    rx_ev_rx: &mut mpsc::Receiver<OutboundReadEvent>,
    cancel_rx: &mut oneshot::Receiver<()>,
    event_tx: &broadcast::Sender<QspEvent>,
) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    // 4. Send PairedKeyEncryption
    let mut secret_id_hash = vec![0u8; 6];
    let mut signed_data = vec![0u8; 72];
    OsRng.fill_bytes(&mut secret_id_hash);
    OsRng.fill_bytes(&mut signed_data);

    let qr_sig = qr_sender
        .as_ref()
        .map(|s| s.sign_auth_token(auth_string));

    let pke = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::PairedKeyEncryption as i32),
            paired_key_encryption: Some(PairedKeyEncryptionFrame {
                signed_data: Some(signed_data),
                secret_id_hash: Some(secret_id_hash),
                optional_signed_data: None,
                qr_code_handshake_data: qr_sig,
            }),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, pke.encode_to_vec(), rand_id()).await?;

    // Wait for peer PairedKeyEncryption
    let _peer_pke = recv_sharing_or_cancel(
        rx_ev_rx,
        cancel_rx,
        HANDSHAKE_TIMEOUT,
        Some(SharingFrameType::PairedKeyEncryption),
    )
    .await?;

    // 5. Send PairedKeyResult(UNABLE) and receive peer PairedKeyResult
    let pkr = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::PairedKeyResult as i32),
            paired_key_result: Some(PairedKeyResultFrame {
                status: Some(3),
                os_type: None,
            }),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, pkr.encode_to_vec(), rand_id()).await?;

    let _peer_pkr = recv_sharing_or_cancel(
        rx_ev_rx,
        cancel_rx,
        HANDSHAKE_TIMEOUT,
        Some(SharingFrameType::PairedKeyResult),
    )
    .await?;

    // 6. Send Introduction
    let mut pending_acks: HashSet<i64> = HashSet::new();
    let mut scheduled_files: Vec<(i64, StagedFile)> = Vec::new();
    let mut text_payload_id: Option<i64> = None;
    let mut total_bytes: u64 = 0;

    let intro = match payload {
        OutboundPayload::Text {
            content,
            kind,
            title,
        } => {
            let pid = rand_id();
            text_payload_id = Some(pid);
            total_bytes = content.len() as u64;
            let proto_kind = match kind {
                TextKind::Url => ProtoTextType::Url,
                TextKind::Address => ProtoTextType::Address,
                TextKind::PhoneNumber => ProtoTextType::PhoneNumber,
                TextKind::Plain => ProtoTextType::Text,
            };
            IntroductionFrame {
                text_metadata: vec![ProtoTextMetadata {
                    text_title: Some(title.clone()),
                    r#type: Some(proto_kind as i32),
                    payload_id: Some(pid),
                    size: Some(total_bytes as i64),
                    id: Some(1),
                    is_sensitive_text: Some(false),
                }],
                start_transfer: Some(true),
                use_case: Some(SharingUseCase::NearbyShare as i32),
                ..Default::default()
            }
        }
        OutboundPayload::Files(files) => {
            let mut metas = Vec::with_capacity(files.len());
            for (idx, f) in files.iter().enumerate() {
                let pid = rand_id();
                pending_acks.insert(pid);
                scheduled_files.push((pid, f.clone()));
                total_bytes = total_bytes.saturating_add(f.size);
                let ftype = classify_file_type(&f.mime_type, &f.path);
                let (parent_folder, name) = split_parent_folder(&f.display_name);
                metas.push(ProtoFileMetadata {
                    name: Some(name),
                    r#type: Some(ftype as i32),
                    payload_id: Some(pid),
                    size: Some(f.size as i64),
                    mime_type: Some(f.mime_type.clone()),
                    id: Some((idx + 1) as i64),
                    parent_folder,
                    attachment_hash: None,
                    is_sensitive_content: Some(false),
                });
            }
            IntroductionFrame {
                file_metadata: metas,
                start_transfer: Some(true),
                use_case: Some(SharingUseCase::NearbyShare as i32),
                ..Default::default()
            }
        }
    };

    let intro_frame = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::Introduction as i32),
            introduction: Some(intro),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, intro_frame.encode_to_vec(), rand_id()).await?;

    // 7. Wait for consent Response
    let resp = loop {
        let sf = recv_sharing_or_cancel(rx_ev_rx, cancel_rx, CONSENT_TIMEOUT, None).await?;
        let Some(v1) = sf.v1 else { continue };
        match SharingFrameType::try_from(v1.r#type.unwrap_or(0)) {
            Ok(SharingFrameType::Cancel) => {
                return Err(QspError::Canceled(CancellationReason::UserCanceled));
            }
            Ok(SharingFrameType::Response) => {
                break v1
                    .connection_response
                    .ok_or(QspError::MissingField("connectionResponse"))?;
            }
            _ => {}
        }
    };

    match SharingStatus::try_from(resp.status.unwrap_or(0)) {
        Ok(SharingStatus::Accept) => {}
        Ok(SharingStatus::NotEnoughSpace) => {
            let _ = send_disconnection(send_encrypted).await;
            return Err(QspError::Canceled(CancellationReason::NotEnoughSpace));
        }
        Ok(SharingStatus::TimedOut) => {
            let _ = send_disconnection(send_encrypted).await;
            return Err(QspError::Canceled(CancellationReason::TimedOut));
        }
        Ok(SharingStatus::UnsupportedAttachmentType) => {
            let _ = send_disconnection(send_encrypted).await;
            return Err(QspError::Canceled(CancellationReason::UnsupportedType));
        }
        _ => {
            let _ = send_disconnection(send_encrypted).await;
            return Err(QspError::Canceled(CancellationReason::UserRejected));
        }
    }

    let _ = event_tx.send(QspEvent::TransferAccepted {
        transfer_id: transfer_id.to_string(),
        direction: TransferDirection::Outbound,
    });

    let start_time = Instant::now();
    let mut sent_paths: Vec<PathBuf> = Vec::new();
    let mut sent_text_content: Option<(String, TextKind)> = None;

    // 8. Stream payload(s)
    match payload {
        OutboundPayload::Text { content, kind, .. } => {
            let pid = text_payload_id.unwrap();
            send_bytes_payload(send_encrypted, content.as_bytes().to_vec(), pid).await?;
            sent_text_content = Some((content.clone(), *kind));

            // The text is delivered once written. Give the peer a short window to ack or
            // close (so it can process the payload before we tear the connection down).
            // Anything that goes wrong after this point must not fail the send.
            let mut peer_closed = false;
            let deadline = Instant::now() + TEXT_ACK_WAIT;
            loop {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    debug!("No PayloadAck for text within {TEXT_ACK_WAIT:?}; continuing");
                    break;
                }
                match timeout(rem, rx_ev_rx.recv()).await {
                    Ok(Some(OutboundReadEvent::PayloadAck(p))) if p == pid => break,
                    Ok(Some(OutboundReadEvent::SafeDisconnectAck)) => break,
                    Ok(Some(OutboundReadEvent::Closed | OutboundReadEvent::Lost)) | Ok(None) => {
                        peer_closed = true;
                        break;
                    }
                    Ok(Some(OutboundReadEvent::Error(e))) => {
                        if matches!(e, QspError::Canceled(_)) {
                            return Err(e);
                        }
                        warn!("Ignoring post-delivery error after text send: {}", e.technical());
                        peer_closed = true;
                        break;
                    }
                    Ok(Some(_)) => {}
                    Err(_) => break,
                }
            }
            if !peer_closed {
                let _ = send_disconnection(send_encrypted).await;
                // Brief wait for the peer's safe-disconnect ack or EOF.
                let dl = Instant::now() + DISCONNECT_WAIT;
                loop {
                    let rem = dl.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        break;
                    }
                    match timeout(rem, rx_ev_rx.recv()).await {
                        Ok(Some(OutboundReadEvent::SafeDisconnectAck))
                        | Ok(Some(OutboundReadEvent::Closed | OutboundReadEvent::Lost))
                        | Ok(None)
                        | Err(_) => break,
                        Ok(Some(_)) => {}
                    }
                }
            }
        }
        OutboundPayload::Files(_) => {
            let total_files = scheduled_files.len();
            for (_, f) in &scheduled_files {
                sent_paths.push(f.path.clone());
            }

            // Spawn async file reader feeding a bounded 8-slot pipeline channel
            let (chunk_tx, mut chunk_rx) = mpsc::channel::<FileChunkMsg>(8);
            let reader_files = scheduled_files;
            let file_reader_task = tokio::spawn(async move {
                for (pid, staged) in reader_files {
                    let short_name = staged
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| staged.display_name.clone());
                    let file_name = sanitize_outbound_name(&short_name);
                    let (parent_folder, _) = split_parent_folder(&staged.display_name);
                    let total_size = staged.size as i64;
                    let mut file = match File::open(&staged.path).await {
                        Ok(f) => f,
                        Err(e) => {
                            let _ = chunk_tx.send(FileChunkMsg::Error(e.into())).await;
                            return;
                        }
                    };
                    let mut offset: i64 = 0;
                    let mut index: i32 = 0;
                    let mut buf = vec![0u8; FILE_CHUNK_SIZE];
                    loop {
                        match file.read(&mut buf).await {
                            Ok(0) => {
                                // Send final EOF marker chunk (flags = 1)
                                if chunk_tx
                                    .send(FileChunkMsg::Data {
                                        payload_id: pid,
                                        file_name,
                                        parent_folder,
                                        total_size,
                                        offset,
                                        index,
                                        bytes: Vec::new(),
                                        is_last: true,
                                    })
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                                break;
                            }
                            Ok(n) => {
                                let data = buf[..n].to_vec();
                                if chunk_tx
                                    .send(FileChunkMsg::Data {
                                        payload_id: pid,
                                        file_name: file_name.clone(),
                                        parent_folder: parent_folder.clone(),
                                        total_size,
                                        offset,
                                        index,
                                        bytes: data,
                                        is_last: false,
                                    })
                                    .await
                                    .is_err()
                                {
                                    return;
                                }
                                offset += n as i64;
                                index += 1;
                            }
                            Err(e) => {
                                let _ = chunk_tx.send(FileChunkMsg::Error(e.into())).await;
                                return;
                            }
                        }
                    }
                }
            });

            let mut total_sent: u64 = 0;
            let mut bytes_since_tick: u64 = 0;
            let mut last_tick = start_time;
            let mut completed_files = 0usize;

            loop {
                tokio::select! {
                    biased;
                    _ = &mut *cancel_rx => {
                        file_reader_task.abort();
                        let _ = send_cancel_and_disconnect(send_encrypted).await;
                        return Err(QspError::Canceled(CancellationReason::UserCanceled));
                    }
                    ev = rx_ev_rx.recv() => {
                        match ev {
                            Some(OutboundReadEvent::PayloadAck(pid)) => {
                                pending_acks.remove(&pid);
                            }
                            Some(OutboundReadEvent::Sharing(sf)) if is_sharing_cancel(&sf) => {
                                file_reader_task.abort();
                                let _ = send_disconnection(send_encrypted).await;
                                return Err(QspError::Canceled(CancellationReason::UserCanceled));
                            }
                            Some(OutboundReadEvent::Error(e)) => {
                                file_reader_task.abort();
                                return Err(e);
                            }
                            Some(OutboundReadEvent::Closed)
                                if close_means_delivered(completed_files, total_files, &pending_acks) =>
                            {
                                pending_acks.clear();
                                break;
                            }
                            Some(OutboundReadEvent::Closed | OutboundReadEvent::Lost) | None => {
                                file_reader_task.abort();
                                if completed_files == total_files && pending_acks.is_empty() {
                                    // Everything was sent and acknowledged; the peer just hung up.
                                    break;
                                }
                                warn!(
                                    "Peer closed mid-transfer: {completed_files}/{total_files} files sent, {} unacked",
                                    pending_acks.len()
                                );
                                return Err(QspError::PeerClosed);
                            }
                            _ => {}
                        }
                    }
                    msg = chunk_rx.recv() => {
                        match msg {
                            None => break,
                            Some(FileChunkMsg::Error(e)) => return Err(e),
                            Some(FileChunkMsg::Data {
                                payload_id,
                                file_name,
                                parent_folder,
                                total_size,
                                offset,
                                index,
                                bytes,
                                is_last,
                            }) => {
                                let len = bytes.len() as u64;
                                let frame = OfflineFrame {
                                    version: Some(OfflineVersion::V1 as i32),
                                    v1: Some(V1Frame {
                                        r#type: Some(OfflineFrameType::PayloadTransfer as i32),
                                        payload_transfer: Some(PayloadTransferFrame {
                                            packet_type: Some(PacketType::Data as i32),
                                            payload_header: Some(PayloadHeader {
                                                id: Some(payload_id),
                                                r#type: Some(PayloadType::File as i32),
                                                total_size: Some(total_size),
                                                is_sensitive: Some(false),
                                                file_name: Some(file_name.clone()),
                                                parent_folder,
                                                ..Default::default()
                                            }),
                                            payload_chunk: Some(PayloadChunk {
                                                flags: Some(if is_last { ChunkFlags::LastChunk as i32 } else { 0 }),
                                                offset: Some(offset),
                                                body: if bytes.is_empty() { None } else { Some(bytes) },
                                                index: Some(index),
                                            }),
                                            control_message: None,
                                        }),
                                        ..Default::default()
                                    }),
                                };
                                send_encrypted(frame).await?;
                                total_sent += len;
                                bytes_since_tick += len;
                                if is_last {
                                    completed_files += 1;
                                }

                                let now = Instant::now();
                                if now.duration_since(last_tick) >= Duration::from_millis(100) || is_last {
                                    let dt = now.duration_since(last_tick).as_secs_f64().max(0.001);
                                    let total_dt = now.duration_since(start_time).as_secs_f64().max(0.001);
                                    let instant_bps = (bytes_since_tick as f64 / dt) as u64;
                                    let avg_bps = (total_sent as f64 / total_dt) as u64;
                                    let eta = if avg_bps > 0 && total_bytes > total_sent {
                                        Some((total_bytes - total_sent) / avg_bps)
                                    } else {
                                        None
                                    };
                                    last_tick = now;
                                    bytes_since_tick = 0;
                                    let _ = event_tx.send(QspEvent::TransferProgress {
                                        progress: TransferProgress {
                                            transfer_id: transfer_id.to_string(),
                                            direction: TransferDirection::Outbound,
                                            bytes_transferred: total_sent,
                                            total_bytes,
                                            instant_bps,
                                            average_bps: avg_bps,
                                            eta_seconds: eta,
                                            current_file: Some(file_name),
                                            completed_files,
                                            total_files,
                                        },
                                    });
                                }
                            }
                        }
                    }
                }
            }

            // Wait for remaining PAYLOAD_ACKs (or safe-disconnect fallback)
            if !pending_acks.is_empty() {
                let deadline = Instant::now() + ACK_TIMEOUT;
                while !pending_acks.is_empty() {
                    let rem = deadline.saturating_duration_since(Instant::now());
                    if rem.is_zero() {
                        warn!("Receiver did not ack {} file(s) within {:?}", pending_acks.len(), ACK_TIMEOUT);
                        return Err(QspError::Timeout("file save acknowledgement"));
                    }
                    match timeout(rem, rx_ev_rx.recv()).await {
                        Ok(Some(OutboundReadEvent::PayloadAck(pid))) => {
                            pending_acks.remove(&pid);
                        }
                        Ok(Some(OutboundReadEvent::SafeDisconnectAck)) => {
                            pending_acks.clear();
                        }
                        Ok(Some(OutboundReadEvent::Sharing(sf))) if is_sharing_cancel(&sf) => {
                            let _ = send_disconnection(send_encrypted).await;
                            return Err(QspError::Canceled(CancellationReason::UserCanceled));
                        }
                        // Acks arrive before Closed (ordered channel), so anything still
                        // pending here was never acknowledged.
                        Ok(Some(OutboundReadEvent::Closed))
                            if close_means_delivered(completed_files, total_files, &pending_acks) =>
                        {
                            debug!("Peer took every file and disconnected without acking");
                            pending_acks.clear();
                        }
                        Ok(Some(OutboundReadEvent::Closed | OutboundReadEvent::Lost)) | Ok(None) => {
                            warn!("Peer closed with {} file(s) unacknowledged", pending_acks.len());
                            return Err(QspError::PeerClosed);
                        }
                        Ok(Some(OutboundReadEvent::Error(e))) => return Err(e),
                        _ => {}
                    }
                }
            }
        }
    }

    if matches!(payload, OutboundPayload::Files(_)) {
        let _ = send_disconnection(send_encrypted).await;
    }

    let elapsed_ms = start_time.elapsed().as_millis() as u64;
    let avg_bps = if elapsed_ms > 0 {
        (total_bytes as u128 * 1000 / elapsed_ms as u128) as u64
    } else {
        total_bytes
    };

    let (text_content, text_kind) = match sent_text_content {
        Some((c, k)) => (Some(c), Some(k)),
        None => (None, None),
    };

    let _ = event_tx.send(QspEvent::TransferCompleted {
        completed: CompletedTransfer {
            transfer_id: transfer_id.to_string(),
            direction: TransferDirection::Outbound,
            device_name: target_device.name.clone(),
            device_type: target_device.device_type,
            saved_paths: sent_paths,
            text_content,
            text_kind,
            text_is_sensitive: false,
            qr_verified: qr_sender.is_some(),
            auto_copied: false,
            total_bytes,
            average_bps: avg_bps,
            duration_ms: elapsed_ms,
            peer_fingerprint: peer_fingerprint.to_string(),
        },
    });

    Ok(())
}

async fn recv_sharing_or_cancel(
    rx_ev_rx: &mut mpsc::Receiver<OutboundReadEvent>,
    cancel_rx: &mut oneshot::Receiver<()>,
    dur: Duration,
    expected: Option<SharingFrameType>,
) -> Result<SharingFrame> {
    let deadline = Instant::now() + dur;
    loop {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            return Err(QspError::Timeout("sharing frame"));
        }
        tokio::select! {
            _ = &mut *cancel_rx => {
                return Err(QspError::Canceled(CancellationReason::UserCanceled));
            }
            ev = timeout(rem, rx_ev_rx.recv()) => {
                match ev {
                    Err(_) => return Err(QspError::Timeout("sharing frame")),
                    Ok(Some(OutboundReadEvent::Sharing(sf))) => {
                        let Some(want) = expected else { return Ok(*sf) };
                        let ty = sf.v1.as_ref().and_then(|v| v.r#type);
                        if ty == Some(want as i32) {
                            return Ok(*sf);
                        }
                        if ty == Some(SharingFrameType::Cancel as i32) {
                            return Err(QspError::Canceled(CancellationReason::UserCanceled));
                        }
                        warn!("Skipping sharing frame {ty:?} while awaiting {want:?}");
                    }
                    Ok(Some(OutboundReadEvent::Error(e))) => return Err(e),
                    Ok(Some(OutboundReadEvent::Closed | OutboundReadEvent::Lost)) | Ok(None) => {
                        return Err(QspError::PeerClosed);
                    }
                    Ok(Some(_)) => {}
                }
            }
        }
    }
}

async fn send_cancel_and_disconnect<F, Fut>(send_encrypted: &F) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let cancel = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::Cancel as i32),
            ..Default::default()
        }),
    };
    let _ = send_bytes_payload(send_encrypted, cancel.encode_to_vec(), rand_id()).await;
    send_disconnection(send_encrypted).await
}

fn classify_file_type(mime: &str, path: &std::path::Path) -> ProtoFileType {
    if mime.starts_with("image/") {
        ProtoFileType::Image
    } else if mime.starts_with("video/") {
        ProtoFileType::Video
    } else if mime.starts_with("audio/") {
        ProtoFileType::Audio
    } else if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("apk"))
        .unwrap_or(false)
    {
        ProtoFileType::AndroidApp
    } else if mime.starts_with("text/") || mime == "application/pdf" {
        ProtoFileType::Document
    } else {
        ProtoFileType::Unknown
    }
}
