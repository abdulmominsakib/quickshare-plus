use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use prost::Message;
use rand::rngs::OsRng;
use rand::RngCore;
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncWriteExt, BufWriter};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use tokio::time::{interval, timeout};
use tracing::{debug, warn};
use uuid::Uuid;

use crate::crypto::{build_ukey2_alert, SecureChannel, Ukey2ServerHandshake};
use crate::endpoint::EndpointInfo;
use crate::error::{CancellationReason, QspError, Result};
use crate::framing::{
    buffer_byte_chunk, configure_turbo_socket, read_frame, send_secure, write_frame, PayloadBuffers,
    SANE_FRAME_LENGTH,
};
use crate::proto::offline::{
    connection_response_frame::ResponseStatus,
    offline_frame::Version as OfflineVersion,
    os_info::OsType,
    payload_transfer_frame::{
        control_message::EventType as ControlEvent, payload_chunk::Flags as ChunkFlags,
        payload_header::PayloadType, ControlMessage, PacketType, PayloadChunk, PayloadHeader,
    },
    v1_frame::FrameType as OfflineFrameType,
    ConnectionResponseFrame, DisconnectionFrame, KeepAliveFrame, OfflineFrame, OsInfo,
    PayloadTransferFrame, V1Frame,
};
use crate::proto::securegcm::ukey2_alert::AlertType;
use crate::proto::sharing_nearby::{
    connection_response_frame::Status as SharingStatus,
    frame::Version as SharingVersion,
    text_metadata::Type as ProtoTextType,
    v1_frame::FrameType as SharingFrameType,
    ConnectionResponseFrame as SharingConnResponse, Frame as SharingFrame,
    PairedKeyEncryptionFrame, PairedKeyResultFrame, V1Frame as SharingV1Frame,
};
use crate::qr::QuickShareQrCode;
use crate::safety::{
    commit_no_replace, create_dirs_inside_root, has_enough_disk_space, normalize_for_prefix,
    safe_destination_path, temporary_part_path, ReceiveRules,
};
use crate::types::{
    CompletedTransfer, DeviceType, IncomingFileMeta, IncomingTextMeta, QspEvent, RemoteDeviceInfo,
    TextKind, TransferDirection, TransferProgress, TransferRequest, VisibilityMode,
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Overall budget for the whole pre-encryption handshake (cannot be extended by idle frames).
const PRE_AUTH_DEADLINE: Duration = Duration::from_secs(30);
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct InboundConfig {
    pub download_dir: PathBuf,
    pub visibility: VisibilityMode,
    pub trusted_fingerprints: HashSet<String>,
    pub auto_accept_trusted: bool,
    pub auto_accept_qr: bool,
    pub active_qr: Option<QuickShareQrCode>,
    pub receive_rules: ReceiveRules,
}

struct PendingInboundFile {
    meta: IncomingFileMeta,
    payload_id: i64,
    destination: PathBuf,
    temp_path: PathBuf,
    bytes_received: u64,
    /// The temp file is opened on the first chunk, not up front, so a transfer with hundreds
    /// of files cannot run into the per-process open file limit (256 on macOS).
    created: bool,
}

enum DiskCmd {
    Create {
        payload_id: i64,
        temp_path: PathBuf,
        total_size: u64,
    },
    Write {
        payload_id: i64,
        bytes: Vec<u8>,
    },
    Commit {
        payload_id: i64,
        destination: PathBuf,
        temp_path: PathBuf,
        download_root: PathBuf,
        ack: oneshot::Sender<Result<PathBuf>>,
    },
    AbortAll,
}

pub struct InboundConsentHandle {
    pub tx: oneshot::Sender<bool>,
}

pub async fn run_inbound_session(
    stream: TcpStream,
    peer_addr: std::net::SocketAddr,
    config: InboundConfig,
    event_tx: broadcast::Sender<QspEvent>,
    consent_registry: Arc<Mutex<HashMap<String, InboundConsentHandle>>>,
) -> Result<()> {
    configure_turbo_socket(&stream);
    let transfer_id = Uuid::new_v4().to_string();
    let (mut reader, writer_raw) = stream.into_split();
    let writer = Arc::new(Mutex::new(writer_raw));

    let hs_deadline = tokio::time::Instant::now() + PRE_AUTH_DEADLINE;

    // 1. Read ConnectionRequest
    let req_bytes = read_non_keepalive(&mut reader, hs_deadline).await?;
    let req_frame = OfflineFrame::decode(req_bytes.as_slice())?;
    let conn_req = req_frame
        .v1
        .as_ref()
        .and_then(|v| v.connection_request.as_ref())
        .ok_or(QspError::MissingField("connectionRequest"))?;
    let ep_info = conn_req
        .endpoint_info
        .as_deref()
        .and_then(EndpointInfo::parse)
        .unwrap_or_else(|| {
            // Older/odd senders: fall back to the plain endpoint_name, else a generic device.
            warn!(
                "Unparsable endpoint_info ({} bytes); falling back to endpoint_name",
                conn_req.endpoint_info.as_deref().map(<[u8]>::len).unwrap_or(0)
            );
            let name = conn_req
                .endpoint_name
                .as_deref()
                .and_then(|b| String::from_utf8(b.to_vec()).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            EndpointInfo {
                name,
                device_type: DeviceType::Unknown,
                qr_code_data: None,
                vendor_id: None,
            }
        });

    let announced_name = ep_info
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let stable_device_fp = announced_name
        .as_deref()
        .and_then(|n| crate::crypto::device_fingerprint(n, ep_info.device_type));

    let mut remote_device = RemoteDeviceInfo {
        id: conn_req
            .endpoint_id
            .clone()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| peer_addr.ip().to_string()),
        name: announced_name.unwrap_or_else(|| "Nearby Device".to_string()),
        device_type: ep_info.device_type,
        addresses: vec![peer_addr],
        port: peer_addr.port(),
        qr_paired: false,
        fingerprint: None,
    };

    // 2. Read Ukey2ClientInit & send Ukey2ServerInit
    let client_init_raw = read_non_keepalive(&mut reader, hs_deadline).await?;
    let server_hs = match Ukey2ServerHandshake::handle_client_init(&client_init_raw) {
        Ok(hs) => hs,
        Err(e) => {
            warn!("UKEY2 ClientInit rejected: {e:?}");
            let alert = build_ukey2_alert(AlertType::BadMessage, Some(&format!("{e:?}")));
            let mut w = writer.lock().await;
            let _ = write_frame(&mut *w, &alert).await;
            return Err(e);
        }
    };
    {
        let mut w = writer.lock().await;
        write_frame(&mut *w, server_hs.server_init_bytes()).await?;
    }

    // 3. Read Ukey2ClientFinish (tolerating early ConnectionResponse or KeepAlive)
    let mut early_conn_resp: Option<OfflineFrame> = None;
    let client_finish_raw = loop {
        let raw = read_frame_by(&mut reader, hs_deadline).await?;
        if let Ok(off) = OfflineFrame::decode(raw.as_slice()) {
            if let Some(v1) = &off.v1 {
                if v1.r#type == Some(OfflineFrameType::KeepAlive as i32) {
                    continue;
                }
                if v1.r#type == Some(OfflineFrameType::ConnectionResponse as i32) {
                    early_conn_resp = Some(off);
                    continue;
                }
            }
        }
        break raw;
    };

    let keys = server_hs.finish(&client_finish_raw)?;
    let mut peer_fingerprint = stable_device_fp
        .clone()
        .unwrap_or_else(|| keys.peer_fingerprint.clone());
    remote_device.fingerprint = Some(peer_fingerprint.clone());

    // 4. Wait for peer ConnectionResponse if not received early. Keep-alives and
    // unrelated frames are skipped (bounded by the overall handshake deadline).
    if early_conn_resp.is_none() {
        loop {
            let raw = read_frame_by(&mut reader, hs_deadline).await?;
            match OfflineFrame::decode(raw.as_slice()) {
                Ok(off) => {
                    let ty = off.v1.as_ref().and_then(|v| v.r#type);
                    if ty == Some(OfflineFrameType::ConnectionResponse as i32) {
                        break;
                    }
                    debug!("Skipping frame type {ty:?} while awaiting ConnectionResponse");
                }
                Err(e) => debug!("Skipping undecodable frame while awaiting ConnectionResponse: {e}"),
            }
        }
    }

    // Send our ConnectionResponse
    #[allow(deprecated)]
    let our_resp = OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::ConnectionResponse as i32),
            connection_response: Some(ConnectionResponseFrame {
                status: Some(0),
                handshake_data: None,
                response: Some(ResponseStatus::Accept as i32),
                os_info: Some(OsInfo {
                    r#type: Some(local_os_type() as i32),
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
    {
        let mut w = writer.lock().await;
        write_frame(&mut *w, &our_resp.encode_to_vec()).await?;
    }

    // Encrypted channel starts now!
    let mut rx_channel = SecureChannel::new(&keys);
    let tx_channel = Arc::new(Mutex::new(SecureChannel::new(&keys)));

    // All sends go through send_secure: writer lock first, then channel lock, held
    // until the frame is written, so sequence numbers reach the wire in order.
    let send_encrypted = {
        let writer = Arc::clone(&writer);
        let tx_channel = Arc::clone(&tx_channel);
        move |frame: OfflineFrame| {
            let writer = Arc::clone(&writer);
            let tx_channel = Arc::clone(&tx_channel);
            async move { send_secure(&writer, &tx_channel, frame.encode_to_vec()).await }
        }
    };

    // Spawn Keep-Alive background task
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

    let result = run_encrypted_inbound(
        &mut reader,
        &mut rx_channel,
        &send_encrypted,
        &keys.auth_string,
        &keys.pin_code,
        &mut peer_fingerprint,
        stable_device_fp.as_deref(),
        &mut remote_device,
        &transfer_id,
        &config,
        &event_tx,
        &consent_registry,
    )
    .await;

    keepalive_task.abort();
    let _ = keepalive_task.await;
    // Send FIN right away so the peer sees the connection end, rather than relying on drop.
    let _ = writer.lock().await.shutdown().await;
    consent_registry.lock().await.remove(&transfer_id);

    if let Err(ref e) = result {
        warn!("Inbound transfer {transfer_id} from {peer_addr} failed: {}", e.technical());
        let _ = event_tx.send(QspEvent::TransferFailed {
            transfer_id,
            direction: TransferDirection::Inbound,
            error: e.user_message(),
        });
    }
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_encrypted_inbound<F, Fut>(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    rx_channel: &mut SecureChannel,
    send_encrypted: &F,
    auth_string: &[u8; 32],
    pin_code: &str,
    peer_fingerprint: &mut String,
    stable_device_fp: Option<&str>,
    remote_device: &mut RemoteDeviceInfo,
    transfer_id: &str,
    config: &InboundConfig,
    event_tx: &broadcast::Sender<QspEvent>,
    consent_registry: &Arc<Mutex<HashMap<String, InboundConsentHandle>>>,
) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    // 5. Send PairedKeyEncryption
    let mut secret_id_hash = vec![0u8; 6];
    let mut signed_data = vec![0u8; 72];
    OsRng.fill_bytes(&mut secret_id_hash);
    OsRng.fill_bytes(&mut signed_data);

    let qr_handshake_data = config
        .active_qr
        .as_ref()
        .map(|qr| qr.receiver_handshake_data(auth_string));

    let pke = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::PairedKeyEncryption as i32),
            paired_key_encryption: Some(PairedKeyEncryptionFrame {
                signed_data: Some(signed_data),
                secret_id_hash: Some(secret_id_hash),
                optional_signed_data: None,
                qr_code_handshake_data: qr_handshake_data,
            }),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, pke.encode_to_vec(), rand_id()).await?;

    // 6. Receive PairedKeyEncryption
    let mut payload_bufs = PayloadBuffers::new();
    let peer_pke = timeout(
        HANDSHAKE_TIMEOUT,
        recv_next_sharing_frame(
            reader,
            rx_channel,
            send_encrypted,
            &mut payload_bufs,
            SharingFrameType::PairedKeyEncryption,
        ),
    )
    .await
    .map_err(|_| QspError::Canceled(CancellationReason::TimedOut))??;

    let mut qr_verified = false;
    let pke_inner = peer_pke
        .v1
        .as_ref()
        .and_then(|v| v.paired_key_encryption.as_ref())
        .ok_or(QspError::MissingField("pairedKeyEncryption"))?;

    if let Some(qr) = &config.active_qr {
        let sig = pke_inner.qr_code_handshake_data.as_deref().unwrap_or(&[]);
        if !qr.verify_sender_proof(auth_string, sig) {
            return Err(QspError::Protocol(
                "Sender failed Quick Share QR verification.".into(),
            ));
        }
        qr_verified = true;
        *peer_fingerprint = qr.peer_fingerprint.clone();
        remote_device.qr_paired = true;
        remote_device.fingerprint = Some(peer_fingerprint.clone());
    }

    // 7. Send PairedKeyResult(UNABLE) and wait for peer PairedKeyResult
    let pkr = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::PairedKeyResult as i32),
            paired_key_result: Some(PairedKeyResultFrame {
                status: Some(3), // UNABLE
                os_type: None,
            }),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, pkr.encode_to_vec(), rand_id()).await?;

    let peer_pkr = timeout(
        HANDSHAKE_TIMEOUT,
        recv_next_sharing_frame(
            reader,
            rx_channel,
            send_encrypted,
            &mut payload_bufs,
            SharingFrameType::PairedKeyResult,
        ),
    )
    .await
    .map_err(|_| QspError::Canceled(CancellationReason::TimedOut))??;
    if peer_pkr.v1.as_ref().and_then(|v| v.r#type) != Some(SharingFrameType::PairedKeyResult as i32) {
        return Err(QspError::Protocol("Expected PairedKeyResult".into()));
    }

    // 8. Receive IntroductionFrame
    let intro_frame = timeout(
        HANDSHAKE_TIMEOUT,
        recv_next_sharing_frame(
            reader,
            rx_channel,
            send_encrypted,
            &mut payload_bufs,
            SharingFrameType::Introduction,
        ),
    )
    .await
    .map_err(|_| QspError::Canceled(CancellationReason::TimedOut))??;

    if intro_frame.v1.as_ref().and_then(|v| v.r#type) == Some(SharingFrameType::Cancel as i32) {
        return Err(QspError::Canceled(CancellationReason::UserCanceled));
    }

    let intro = intro_frame
        .v1
        .as_ref()
        .and_then(|v| v.introduction.as_ref())
        .ok_or(QspError::MissingField("introduction"))?;

    if intro.file_metadata.is_empty() && intro.text_metadata.is_empty() {
        send_response(send_encrypted, SharingStatus::UnsupportedAttachmentType).await?;
        return Err(QspError::Canceled(CancellationReason::UnsupportedType));
    }

    std::fs::create_dir_all(&config.download_dir)?;
    let download_root = normalize_for_prefix(
        &std::fs::canonicalize(&config.download_dir)
            .unwrap_or_else(|_| config.download_dir.clone()),
    );

    let is_trusted = config.trusted_fingerprints.contains(peer_fingerprint.as_str())
        || stable_device_fp.is_some_and(|fp| config.trusted_fingerprints.contains(fp));
    let trusted_device = is_trusted.then_some(remote_device.name.as_str());

    let mut files_map: HashMap<i64, PendingInboundFile> = HashMap::new();
    let mut files_meta_list: Vec<IncomingFileMeta> = Vec::new();
    let mut reserved_paths: HashSet<PathBuf> = HashSet::new();
    let mut text_meta_info: Option<(i64, IncomingTextMeta)> = None;
    let mut total_bytes: u64 = 0;

    if !intro.file_metadata.is_empty() {
        for fm in &intro.file_metadata {
            let size = fm.size.unwrap_or(-1);
            let pid = fm
                .payload_id
                .ok_or(QspError::MissingField("fileMetadata.payloadId"))?;
            let base_name = fm.name.as_deref().unwrap_or("Unnamed file");
            // `safe_destination_path` below sanitizes every component of the joined path.
            let joined_name = match fm.parent_folder.as_deref() {
                Some(dir) if !dir.is_empty() => format!("{dir}/{base_name}"),
                _ => base_name.to_string(),
            };
            let raw_name = joined_name.as_str();
            if size < 0 || raw_name.len() > 4096 || files_map.contains_key(&pid) {
                return Err(QspError::Protocol("Malformed file metadata".into()));
            }
            let size_u64 = size as u64;
            let in_folder = raw_name.contains(['/', '\\']);
            let dir = config.receive_rules.directory_for(
                &download_root,
                raw_name,
                in_folder,
                trusted_device,
            );
            let dest = safe_destination_path(raw_name, &dir, &reserved_paths);
            reserved_paths.insert(dest.clone());
            let temp = temporary_part_path(&dest);
            let mime = fm
                .mime_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".into());
            let display_name = dest
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw_name.to_string());

            let meta = IncomingFileMeta {
                name: display_name,
                size: size_u64,
                mime_type: mime,
                destination_path: Some(dest.clone()),
            };
            files_meta_list.push(meta.clone());
            files_map.insert(
                pid,
                PendingInboundFile {
                    meta,
                    payload_id: pid,
                    destination: dest,
                    temp_path: temp,
                    bytes_received: 0,
                    created: false,
                },
            );
            total_bytes = total_bytes
                .checked_add(size_u64)
                .ok_or_else(|| QspError::Protocol("Total transfer size overflow".into()))?;
        }
    } else if let Some(tm) = intro.text_metadata.first() {
        let size = tm.size.unwrap_or(-1);
        let pid = tm
            .payload_id
            .ok_or(QspError::MissingField("textMetadata.payloadId"))?;
        if size < 0 || (size as usize) > SANE_FRAME_LENGTH {
            return Err(QspError::Protocol("Text payload exceeds limit".into()));
        }
        let kind = match ProtoTextType::try_from(tm.r#type.unwrap_or(1)) {
            Ok(ProtoTextType::Url) => TextKind::Url,
            Ok(ProtoTextType::Address) => TextKind::Address,
            Ok(ProtoTextType::PhoneNumber) => TextKind::PhoneNumber,
            _ => TextKind::Plain,
        };
        let title = tm
            .text_title
            .clone()
            .unwrap_or_else(|| "Shared text".to_string());
        let is_sensitive = tm.is_sensitive_text.unwrap_or(false);
        total_bytes = size as u64;
        text_meta_info = Some((
            pid,
            IncomingTextMeta {
                kind,
                title,
                size: total_bytes,
                is_sensitive,
            },
        ));
    }

    if config.visibility == VisibilityMode::Paused {
        send_response(send_encrypted, SharingStatus::Reject).await?;
        return Err(QspError::ReceivingPaused);
    }
    if config.visibility == VisibilityMode::TrustedOnly && !is_trusted && !qr_verified {
        send_response(send_encrypted, SharingStatus::Reject).await?;
        return Err(QspError::Canceled(CancellationReason::UserRejected));
    }

    let auto_accept = (is_trusted && config.auto_accept_trusted)
        || (qr_verified && config.auto_accept_qr);

    let (consent_tx, consent_rx) = oneshot::channel();
    if !auto_accept {
        consent_registry
            .lock()
            .await
            .insert(transfer_id.to_string(), InboundConsentHandle { tx: consent_tx });

        let req_event = TransferRequest {
            transfer_id: transfer_id.to_string(),
            device: remote_device.clone(),
            pin_code: pin_code.to_string(),
            files: files_meta_list.clone(),
            text: text_meta_info.as_ref().map(|(_, t)| t.clone()),
            total_bytes,
            peer_fingerprint: peer_fingerprint.clone(),
            qr_verified,
            trusted: is_trusted,
        };
        let _ = event_tx.send(QspEvent::IncomingRequest { request: req_event });

        let accepted = match timeout(CONSENT_TIMEOUT, consent_rx).await {
            Ok(Ok(true)) => true,
            Ok(Ok(false)) => false,
            Ok(Err(_)) => false,
            Err(_) => {
                send_response(send_encrypted, SharingStatus::TimedOut).await?;
                let _ = send_disconnection(send_encrypted).await;
                return Err(QspError::Canceled(CancellationReason::TimedOut));
            }
        };

        if !accepted {
            send_response(send_encrypted, SharingStatus::Reject).await?;
            let _ = send_disconnection(send_encrypted).await;
            return Err(QspError::Canceled(CancellationReason::UserRejected));
        }
    }

    // Check disk space before accepting file transfers
    if !files_map.is_empty() && !has_enough_disk_space(&download_root, total_bytes) {
        send_response(send_encrypted, SharingStatus::NotEnoughSpace).await?;
        let _ = send_disconnection(send_encrypted).await;
        return Err(QspError::Canceled(CancellationReason::NotEnoughSpace));
    }

    // Ensure parent directories exist and verify safety
    for f in files_map.values() {
        if let Some(parent) = f.destination.parent() {
            create_dirs_inside_root(parent, &download_root)?;
        }
    }

    send_response(send_encrypted, SharingStatus::Accept).await?;
    let _ = event_tx.send(QspEvent::TransferAccepted {
        transfer_id: transfer_id.to_string(),
        direction: TransferDirection::Inbound,
    });

    // Spawn pipelined async disk writer task
    let (disk_tx, mut disk_rx) = mpsc::channel::<DiskCmd>(16);
    let writer_handle = tokio::spawn(async move {
        let mut open_files: HashMap<i64, (BufWriter<File>, PathBuf)> = HashMap::new();
        while let Some(cmd) = disk_rx.recv().await {
            match cmd {
                DiskCmd::Create {
                    payload_id,
                    temp_path,
                    total_size,
                } => {
                    let file = OpenOptions::new()
                        .create(true)
                        .write(true)
                        .truncate(true)
                        .open(&temp_path)
                        .await?;
                    if total_size > 0 {
                        let _ = file.set_len(total_size).await;
                    }
                    open_files.insert(
                        payload_id,
                        (BufWriter::with_capacity(512 * 1024, file), temp_path),
                    );
                }
                DiskCmd::Write { payload_id, bytes } => {
                    if let Some((bw, _)) = open_files.get_mut(&payload_id) {
                        bw.write_all(&bytes).await?;
                    }
                }
                DiskCmd::Commit {
                    payload_id,
                    destination,
                    temp_path,
                    download_root,
                    ack,
                } => {
                    let res = async {
                        if let Some((mut bw, _)) = open_files.remove(&payload_id) {
                            bw.flush().await?;
                            let inner = bw.into_inner();
                            inner.sync_data().await?;
                        }
                        // Never replace an existing file (destination was picked at consent time).
                        let final_path = tokio::task::spawn_blocking(move || {
                            commit_no_replace(&temp_path, &destination, &download_root)
                        })
                        .await
                        .map_err(|e| QspError::Protocol(format!("Commit task failed: {e}")))??;
                        Ok(final_path)
                    }
                    .await;
                    let _ = ack.send(res);
                }
                DiskCmd::AbortAll => {
                    for (_, (mut bw, temp)) in open_files.drain() {
                        let _ = bw.flush().await;
                        drop(bw);
                        let _ = tokio::fs::remove_file(temp).await;
                    }
                    break;
                }
            }
        }
        Ok::<(), QspError>(())
    });

    // Temp files opened so far; whatever is left of them is removed if the transfer fails.
    let mut created_temps: Vec<PathBuf> = Vec::new();

    let start_time = Instant::now();
    let mut last_tick = start_time;
    let mut bytes_since_tick: u64 = 0;
    let mut total_received: u64 = 0;
    let total_files = files_map.len();
    let mut completed_files = 0usize;
    let mut saved_paths: Vec<PathBuf> = Vec::with_capacity(total_files);
    let mut received_text: Option<(String, TextKind)> = None;

    let transfer_res: Result<()> = async {
        loop {
            if files_map.is_empty() && (text_meta_info.is_none() || received_text.is_some()) {
                break;
            }
            let raw = match read_frame(reader).await {
                Ok(r) => r,
                Err(e) => return Err(e),
            };
            let plain = rx_channel.decrypt_frame(&raw)?;
            let off = OfflineFrame::decode(plain.as_slice())?;
            let Some(v1) = off.v1 else {
                continue;
            };
            match OfflineFrameType::try_from(v1.r#type.unwrap_or(0)) {
                Ok(OfflineFrameType::KeepAlive) => {
                    if let Some(ka) = v1.keep_alive {
                        if !ka.ack.unwrap_or(false) {
                            let _ = send_encrypted(build_keepalive_frame(true)).await;
                        }
                    }
                }
                Ok(OfflineFrameType::Disconnection) => {
                    if let Some(disc) = v1.disconnection {
                        if disc.request_safe_to_disconnect.unwrap_or(false) {
                            let _ = send_encrypted(build_ack_safe_disconnect()).await;
                        }
                    }
                    if files_map.is_empty() && received_text.is_some() {
                        break;
                    }
                    return Err(QspError::Protocol(
                        "Peer disconnected before transfer finished".into(),
                    ));
                }
                Ok(OfflineFrameType::PayloadTransfer) => {
                    let pt = v1
                        .payload_transfer
                        .ok_or(QspError::MissingField("payloadTransfer"))?;
                    if pt.packet_type == Some(PacketType::Control as i32) {
                        if let Some(cm) = &pt.control_message {
                            if cm.event == Some(ControlEvent::PayloadCanceled as i32) {
                                return Err(QspError::Canceled(CancellationReason::UserCanceled));
                            }
                        }
                        continue;
                    }
                    if pt.packet_type == Some(PacketType::PayloadAck as i32) {
                        continue;
                    }

                    let header = pt
                        .payload_header
                        .ok_or(QspError::MissingField("payloadHeader"))?;
                    let chunk = pt
                        .payload_chunk
                        .ok_or(QspError::MissingField("payloadChunk"))?;
                    let pid = header.id.ok_or(QspError::MissingField("payloadHeader.id"))?;
                    let flags = chunk.flags.unwrap_or(0);
                    let is_last = (flags & (ChunkFlags::LastChunk as i32)) != 0;
                    let offset = chunk.offset.unwrap_or(0);
                    let body = chunk.body.unwrap_or_default();

                    match PayloadType::try_from(header.r#type.unwrap_or(0)) {
                        Ok(PayloadType::Bytes) => {
                            let hdr_total = header.total_size.unwrap_or(0);
                            if hdr_total < 0 || (hdr_total as usize) > SANE_FRAME_LENGTH {
                                return Err(QspError::Protocol("Invalid byte payload size".into()));
                            }
                            let have = payload_bufs.get(&pid).map_or(0, |(_, b)| b.len());
                            if offset < 0 || offset as usize != have {
                                return Err(QspError::Protocol("Invalid byte chunk offset".into()));
                            }
                            buffer_byte_chunk(&mut payload_bufs, pid, hdr_total, &body)?;
                            if is_last {
                                let (_, buf) = payload_bufs.remove(&pid).unwrap();
                                if let Some((text_pid, tmeta)) = &text_meta_info {
                                    if *text_pid == pid {
                                        let text_str = String::from_utf8(buf).map_err(|_| {
                                            QspError::Protocol("Received non-UTF8 text".into())
                                        })?;
                                        total_received = text_str.len() as u64;
                                        received_text = Some((text_str, tmeta.kind));
                                        continue;
                                    }
                                }
                                // Otherwise check if it was a control SharingFrame (e.g. Cancel)
                                if let Ok(sf) = SharingFrame::decode(buf.as_slice()) {
                                    if sf.v1.as_ref().and_then(|v| v.r#type)
                                        == Some(SharingFrameType::Cancel as i32)
                                    {
                                        return Err(QspError::Canceled(
                                            CancellationReason::UserCanceled,
                                        ));
                                    }
                                }
                            }
                        }
                        Ok(PayloadType::File) => {
                            let f = files_map.get_mut(&pid).ok_or_else(|| {
                                QspError::Protocol(format!("Unknown file payload id {pid}"))
                            })?;
                            if offset < 0 || offset as u64 != f.bytes_received {
                                return Err(QspError::Protocol("Unexpected file chunk offset".into()));
                            }
                            let chunk_len = body.len() as u64;
                            if f.bytes_received + chunk_len > f.meta.size {
                                return Err(QspError::Protocol("File chunk exceeds total size".into()));
                            }
                            let current_file_name = f.meta.name.clone();
                            if !f.created {
                                f.created = true;
                                created_temps.push(f.temp_path.clone());
                                disk_tx
                                    .send(DiskCmd::Create {
                                        payload_id: f.payload_id,
                                        temp_path: f.temp_path.clone(),
                                        total_size: f.meta.size,
                                    })
                                    .await
                                    .map_err(|_| QspError::Protocol("Disk writer stopped".into()))?;
                            }
                            if !body.is_empty() {
                                disk_tx
                                    .send(DiskCmd::Write {
                                        payload_id: pid,
                                        bytes: body,
                                    })
                                    .await
                                    .map_err(|_| QspError::Protocol("Disk writer failure".into()))?;
                                f.bytes_received += chunk_len;
                                total_received += chunk_len;
                                bytes_since_tick += chunk_len;
                            }

                            let now = Instant::now();
                            if now.duration_since(last_tick) >= Duration::from_millis(100) || is_last {
                                let dt = now.duration_since(last_tick).as_secs_f64().max(0.001);
                                let total_dt = now.duration_since(start_time).as_secs_f64().max(0.001);
                                let instant_bps = (bytes_since_tick as f64 / dt) as u64;
                                let avg_bps = (total_received as f64 / total_dt) as u64;
                                let eta = if avg_bps > 0 && total_bytes > total_received {
                                    Some((total_bytes - total_received) / avg_bps)
                                } else {
                                    None
                                };
                                last_tick = now;
                                bytes_since_tick = 0;
                                let _ = event_tx.send(QspEvent::TransferProgress {
                                    progress: TransferProgress {
                                        transfer_id: transfer_id.to_string(),
                                        direction: TransferDirection::Inbound,
                                        bytes_transferred: total_received,
                                        total_bytes,
                                        instant_bps,
                                        average_bps: avg_bps,
                                        eta_seconds: eta,
                                        current_file: Some(current_file_name),
                                        completed_files,
                                        total_files,
                                    },
                                });
                            }

                            if is_last {
                                let finished = files_map.remove(&pid).unwrap();
                                if finished.bytes_received != finished.meta.size {
                                    return Err(QspError::Protocol(
                                        "File ended before expected byte count".into(),
                                    ));
                                }
                                let (ack_tx, ack_rx) = oneshot::channel();
                                disk_tx
                                    .send(DiskCmd::Commit {
                                        payload_id: pid,
                                        destination: finished.destination.clone(),
                                        temp_path: finished.temp_path.clone(),
                                        download_root: download_root.clone(),
                                        ack: ack_tx,
                                    })
                                    .await
                                    .map_err(|_| QspError::Protocol("Disk commit failure".into()))?;
                                let committed = ack_rx
                                    .await
                                    .map_err(|_| QspError::Protocol("Disk writer dropped".into()))
                                    .and_then(|r| r);
                                let final_path = match committed {
                                    Ok(path) => path,
                                    Err(e) => {
                                        // The sender has no bytes left to send, so hanging up
                                        // alone would look like a finished transfer to it.
                                        let _ = send_payload_error(send_encrypted, header).await;
                                        return Err(e);
                                    }
                                };

                                saved_paths.push(final_path);
                                completed_files += 1;
                                // Post-commit: the file is safely on disk, so an ack write failure must not fail the receive.
                                if let Err(e) = send_payload_ack(send_encrypted, header).await {
                                    warn!("Failed to send PayloadAck after commit (ignored): {e:?}");
                                }
                            }
                        }
                        _ => {}
                    }
                }
                _ => {
                    debug!("Ignoring offline frame during file transfer");
                }
            }
        }
        Ok(())
    }
    .await;

    if transfer_res.is_err() {
        let _ = disk_tx.send(DiskCmd::AbortAll).await;
        drop(disk_tx);
        let writer_res = writer_handle.await;
        for temp in &created_temps {
            let _ = std::fs::remove_file(temp);
        }
        // A disk error (full, unwritable…) stops the writer first and only then breaks the
        // session, so it is the real reason: report it instead of "disk writer stopped".
        if let Ok(Err(disk_err)) = writer_res {
            return Err(disk_err);
        }
        return transfer_res;
    }

    drop(disk_tx);
    writer_handle
        .await
        .map_err(|e| QspError::Protocol(format!("Disk writer panicked: {e}")))??;

    let elapsed_ms = start_time.elapsed().as_millis() as u64;
    let avg_bps = if elapsed_ms > 0 {
        (total_received as u128 * 1000 / elapsed_ms as u128) as u64
    } else {
        total_received
    };

    let (text_content, text_kind) = match received_text {
        Some((s, k)) => (Some(s), Some(k)),
        None => (None, None),
    };

    let text_is_sensitive = text_meta_info
        .as_ref()
        .map(|(_, t)| t.is_sensitive)
        .unwrap_or(false);

    let _ = event_tx.send(QspEvent::TransferCompleted {
        completed: CompletedTransfer {
            transfer_id: transfer_id.to_string(),
            direction: TransferDirection::Inbound,
            device_name: remote_device.name.clone(),
            device_type: remote_device.device_type,
            saved_paths,
            text_content,
            text_kind,
            text_is_sensitive,
            qr_verified,
            auto_copied: false,
            total_bytes: total_received,
            average_bps: avg_bps,
            duration_ms: elapsed_ms,
            peer_fingerprint: peer_fingerprint.clone(),
        },
    });

    // The sender stays on "Sending…" until the receiver ends the connection, so
    // ask for a safe disconnect ourselves (as Quick Share receivers do) instead of
    // waiting for the phone to hang up first. Wait briefly for its ack, then close.
    let _ = send_encrypted(build_disconnection_request()).await;
    let _ = timeout(Duration::from_secs(1), async {
        while let Ok(raw) = read_frame(reader).await {
            let Ok(plain) = rx_channel.decrypt_frame(&raw) else { break };
            let Ok(off) = OfflineFrame::decode(plain.as_slice()) else { continue };
            let Some(v1) = off.v1 else { continue };
            if v1.r#type != Some(OfflineFrameType::Disconnection as i32) {
                continue;
            }
            let d = v1.disconnection.unwrap_or_default();
            if d.request_safe_to_disconnect == Some(true) {
                let _ = send_encrypted(build_ack_safe_disconnect()).await;
            }
            break;
        }
    })
    .await;

    Ok(())
}

async fn read_frame_by(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>> {
    match tokio::time::timeout_at(deadline, read_frame(reader)).await {
        Ok(r) => r,
        Err(_) => Err(QspError::Timeout("handshake")),
    }
}

async fn read_non_keepalive(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    deadline: tokio::time::Instant,
) -> Result<Vec<u8>> {
    loop {
        let raw = read_frame_by(reader, deadline).await?;
        if let Ok(off) = OfflineFrame::decode(raw.as_slice()) {
            if off.v1.as_ref().and_then(|v| v.r#type) == Some(OfflineFrameType::KeepAlive as i32) {
                continue;
            }
        }
        return Ok(raw);
    }
}

async fn recv_next_sharing_frame<F, Fut>(
    reader: &mut tokio::net::tcp::OwnedReadHalf,
    rx_channel: &mut SecureChannel,
    send_encrypted: &F,
    payload_bufs: &mut PayloadBuffers,
    expected: SharingFrameType,
) -> Result<SharingFrame>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    loop {
        let raw = read_frame(reader).await?;
        let plain = rx_channel.decrypt_frame(&raw)?;
        let off = OfflineFrame::decode(plain.as_slice())?;
        let Some(v1) = off.v1 else {
            continue;
        };
        match OfflineFrameType::try_from(v1.r#type.unwrap_or(0)) {
            Ok(OfflineFrameType::KeepAlive) => {
                if let Some(ka) = v1.keep_alive {
                    if !ka.ack.unwrap_or(false) {
                        let _ = send_encrypted(build_keepalive_frame(true)).await;
                    }
                }
            }
            Ok(OfflineFrameType::Disconnection) => {
                return Err(QspError::Canceled(CancellationReason::UserCanceled));
            }
            Ok(OfflineFrameType::PayloadTransfer) => {
                let pt = v1
                    .payload_transfer
                    .ok_or(QspError::MissingField("payloadTransfer"))?;
                if pt.packet_type == Some(PacketType::PayloadAck as i32) {
                    continue;
                }
                if pt.packet_type == Some(PacketType::Control as i32) {
                    if let Some(cm) = &pt.control_message {
                        if cm.event == Some(ControlEvent::PayloadCanceled as i32) {
                            return Err(QspError::Canceled(CancellationReason::UserCanceled));
                        }
                    }
                    continue;
                }
                let header = pt
                    .payload_header
                    .ok_or(QspError::MissingField("payloadHeader"))?;
                let chunk = pt
                    .payload_chunk
                    .ok_or(QspError::MissingField("payloadChunk"))?;
                let pid = header.id.ok_or(QspError::MissingField("payloadHeader.id"))?;
                let is_last = (chunk.flags.unwrap_or(0) & (ChunkFlags::LastChunk as i32)) != 0;
                let hdr_total = header.total_size.unwrap_or(0);
                if hdr_total < 0 || (hdr_total as usize) > SANE_FRAME_LENGTH {
                    return Err(QspError::Protocol("Invalid byte payload size".into()));
                }
                let offset = chunk.offset.unwrap_or(0);
                let have = payload_bufs.get(&pid).map_or(0, |(_, b)| b.len());
                if offset < 0 || offset as usize != have {
                    return Err(QspError::Protocol("Invalid byte payload offset".into()));
                }
                buffer_byte_chunk(
                    payload_bufs,
                    pid,
                    hdr_total,
                    chunk.body.as_deref().unwrap_or_default(),
                )?;
                if is_last {
                    let (_, bytes) = payload_bufs.remove(&pid).unwrap();
                    let sf = match SharingFrame::decode(bytes.as_slice()) {
                        Ok(sf) => sf,
                        Err(e) => {
                            warn!("Skipping undecodable sharing frame while awaiting {expected:?}: {e}");
                            continue;
                        }
                    };
                    let ty = sf.v1.as_ref().and_then(|v| v.r#type);
                    if ty == Some(expected as i32) {
                        return Ok(sf);
                    }
                    if ty == Some(SharingFrameType::Cancel as i32) {
                        return Err(QspError::Canceled(CancellationReason::UserCanceled));
                    }
                    warn!("Skipping sharing frame {ty:?} while awaiting {expected:?}");
                }
            }
            other => {
                warn!("Unexpected frame while awaiting sharing setup: {:?}", other);
            }
        }
    }
}

pub async fn send_bytes_payload<F, Fut>(send_encrypted: &F, data: Vec<u8>, id: i64) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let total_size = data.len() as i64;
    let first = OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::PayloadTransfer as i32),
            payload_transfer: Some(PayloadTransferFrame {
                packet_type: Some(PacketType::Data as i32),
                payload_header: Some(PayloadHeader {
                    id: Some(id),
                    r#type: Some(PayloadType::Bytes as i32),
                    total_size: Some(total_size),
                    is_sensitive: Some(false),
                    ..Default::default()
                }),
                payload_chunk: Some(PayloadChunk {
                    flags: Some(0),
                    offset: Some(0),
                    body: Some(data),
                    index: None,
                }),
                control_message: None,
            }),
            ..Default::default()
        }),
    };
    send_encrypted(first).await?;

    let last = OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::PayloadTransfer as i32),
            payload_transfer: Some(PayloadTransferFrame {
                packet_type: Some(PacketType::Data as i32),
                payload_header: Some(PayloadHeader {
                    id: Some(id),
                    r#type: Some(PayloadType::Bytes as i32),
                    total_size: Some(total_size),
                    is_sensitive: Some(false),
                    ..Default::default()
                }),
                payload_chunk: Some(PayloadChunk {
                    flags: Some(ChunkFlags::LastChunk as i32),
                    offset: Some(total_size),
                    body: None,
                    index: None,
                }),
                control_message: None,
            }),
            ..Default::default()
        }),
    };
    send_encrypted(last).await
}

async fn send_response<F, Fut>(send_encrypted: &F, status: SharingStatus) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let resp = SharingFrame {
        version: Some(SharingVersion::V1 as i32),
        v1: Some(SharingV1Frame {
            r#type: Some(SharingFrameType::Response as i32),
            connection_response: Some(SharingConnResponse {
                status: Some(status as i32),
                ..Default::default()
            }),
            ..Default::default()
        }),
    };
    send_bytes_payload(send_encrypted, resp.encode_to_vec(), rand_id()).await
}

async fn send_payload_ack<F, Fut>(send_encrypted: &F, header: PayloadHeader) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    send_payload_reply(send_encrypted, header, PacketType::PayloadAck, None).await
}

async fn send_payload_error<F, Fut>(send_encrypted: &F, header: PayloadHeader) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let error = ControlMessage {
        event: Some(ControlEvent::PayloadError as i32),
        offset: None,
    };
    send_payload_reply(send_encrypted, header, PacketType::Control, Some(error)).await
}

async fn send_payload_reply<F, Fut>(
    send_encrypted: &F,
    header: PayloadHeader,
    packet_type: PacketType,
    control_message: Option<ControlMessage>,
) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let reply = OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::PayloadTransfer as i32),
            payload_transfer: Some(PayloadTransferFrame {
                packet_type: Some(packet_type as i32),
                payload_header: Some(header),
                payload_chunk: None,
                control_message,
            }),
            ..Default::default()
        }),
    };
    send_encrypted(reply).await
}

pub async fn send_disconnection<F, Fut>(send_encrypted: &F) -> Result<()>
where
    F: Fn(OfflineFrame) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    send_encrypted(build_disconnection_request()).await
}

pub fn build_disconnection_request() -> OfflineFrame {
    OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::Disconnection as i32),
            disconnection: Some(DisconnectionFrame {
                request_safe_to_disconnect: Some(true),
                ack_safe_to_disconnect: None,
            }),
            ..Default::default()
        }),
    }
}

pub fn build_keepalive_frame(ack: bool) -> OfflineFrame {
    OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::KeepAlive as i32),
            keep_alive: Some(KeepAliveFrame {
                ack: Some(ack),
                seq_num: None,
            }),
            ..Default::default()
        }),
    }
}

pub fn build_ack_safe_disconnect() -> OfflineFrame {
    OfflineFrame {
        version: Some(OfflineVersion::V1 as i32),
        v1: Some(V1Frame {
            r#type: Some(OfflineFrameType::Disconnection as i32),
            disconnection: Some(DisconnectionFrame {
                request_safe_to_disconnect: None,
                ack_safe_to_disconnect: Some(true),
            }),
            ..Default::default()
        }),
    }
}

pub fn rand_id() -> i64 {
    let mut b = [0u8; 8];
    OsRng.fill_bytes(&mut b);
    i64::from_le_bytes(b)
}

pub(crate) fn local_os_type() -> OsType {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        OsType::Apple
    }
    #[cfg(target_os = "windows")]
    {
        OsType::Windows
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "windows")))]
    {
        OsType::Linux
    }
}
