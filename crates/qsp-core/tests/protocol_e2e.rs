use std::collections::HashSet;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::time::timeout;

use qsp_core::crypto::{
    decode_coord_32, encode_signed_coord, pin_code_from_auth_key, SecureChannel,
    Ukey2ClientHandshake, Ukey2ServerHandshake,
};
use qsp_core::endpoint::{format_mdns_instance_name, parse_mdns_endpoint_id, EndpointInfo};
use qsp_core::qr::{QuickShareQrCode, QuickShareQrSender};
use qsp_core::safety::{
    cleanup_abandoned_partials, expand_selection, safe_destination_path, temporary_part_path,
};
use qsp_core::{
    DeviceType, ManagerConfig, QspEvent, QuickShareManager, RemoteDeviceInfo, TextKind,
    TransferDirection, VisibilityMode,
};

fn sha256_file(path: &std::path::Path) -> Vec<u8> {
    let bytes = std::fs::read(path).expect("read file for sha256");
    Sha256::digest(&bytes).to_vec()
}

fn temp_dir(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("qsp_test_{}_{}", name, uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn test_ukey2_pin_and_secure_channel_roundtrip() {
    let client = Ukey2ClientHandshake::start();
    let server = Ukey2ServerHandshake::handle_client_init(&client.client_init_raw)
        .expect("server handles client init");
    let client_keys = client
        .finish(server.server_init_bytes())
        .expect("client finishes");
    let server_keys = server
        .finish(&client.client_finish_raw)
        .expect("server finishes");

    assert_eq!(client_keys.auth_string, server_keys.auth_string);
    assert_eq!(client_keys.pin_code, server_keys.pin_code);
    assert_eq!(client_keys.pin_code.len(), 4);
    assert_eq!(client_keys.encrypt_key, server_keys.decrypt_key);
    assert_eq!(client_keys.decrypt_key, server_keys.encrypt_key);

    let mut c_ch = SecureChannel::new(&client_keys);
    let mut s_ch = SecureChannel::new(&server_keys);

    let msg = b"hello-quickshare-plus".to_vec();
    let mut enc = c_ch.encrypt_frame(msg.clone()).expect("encrypt");
    let dec = s_ch.decrypt_frame(&enc).expect("decrypt");
    assert_eq!(dec, msg);

    // Tamper last byte -> HMAC must fail
    let last = enc.len() - 1;
    enc[last] ^= 0xff;
    assert!(s_ch.decrypt_frame(&enc).is_err());

    // Coordinate signed encoding check (MSB=1 gets 0x00 prefix)
    let high_msb = [0x80u8; 32];
    let signed = encode_signed_coord(&high_msb);
    assert_eq!(signed.len(), 33);
    assert_eq!(signed[0], 0);
    assert_eq!(decode_coord_32(&signed).unwrap(), high_msb);

    // Known PIN test: all zero auth key -> 0000
    assert_eq!(pin_code_from_auth_key(&[0u8; 32]), "0000");
}

#[test]
fn test_endpoint_info_and_qr_codes() {
    let ep = *b"A7k2";
    let inst = format_mdns_instance_name(&ep);
    assert_eq!(parse_mdns_endpoint_id(&inst).as_deref(), Some("A7k2"));

    let info = EndpointInfo::new("Sakib's MacBook Pro", DeviceType::Laptop, Some(vec![1, 2, 3, 4]));
    let txt = info.encode_txt_n();
    let parsed = EndpointInfo::decode_txt_n(&txt).expect("decode txt");
    assert_eq!(parsed.name.as_deref(), Some("Sakib's MacBook Pro"));
    assert_eq!(parsed.device_type, DeviceType::Laptop);
    assert_eq!(parsed.qr_code_data.as_deref(), Some(&[1u8, 2, 3, 4][..]));

    let sender = QuickShareQrSender::generate();
    assert!(sender.qr_url.starts_with("https://quickshare.google/qrcode#key="));
    let parsed_qr = QuickShareQrCode::parse(&sender.qr_url).expect("parse generated QR");
    assert_eq!(parsed_qr.advertising_token, sender.advertising_token);

    let auth_token = [0x42u8; 32];
    let sig = sender.sign_auth_token(&auth_token);
    assert!(parsed_qr.verify_sender_proof(&auth_token, &sig));
    assert!(!parsed_qr.verify_sender_proof(&[0x43u8; 32], &sig));
}

#[test]
fn test_safety_path_traversal_and_over_128_files() {
    let root = temp_dir("safety");
    let mut reserved = HashSet::new();

    let evil = safe_destination_path("../../etc/passwd", &root, &reserved);
    assert!(evil.starts_with(&root));
    assert_eq!(evil, root.join("etc").join("passwd"));
    reserved.insert(evil.clone());

    let dup = safe_destination_path("etc/passwd", &root, &reserved);
    assert_eq!(dup, root.join("etc").join("passwd (1)"));

    // Create 150 files in nested folders to verify large batch handling
    let src = root.join("batch_150");
    std::fs::create_dir_all(src.join("nested")).unwrap();
    for i in 0..150 {
        let p = if i % 2 == 0 {
            src.join(format!("file_{i}.txt"))
        } else {
            src.join("nested").join(format!("file_{i}.txt"))
        };
        std::fs::write(p, format!("payload-{i}")).unwrap();
    }

    let summary = expand_selection(&[src]).expect("expand >128 files");
    assert_eq!(summary.files.len(), 150);

    // Partial file cleanup
    let part = temporary_part_path(&root.join("sample.bin"));
    std::fs::write(&part, b"partial").unwrap();
    assert!(part.exists());
    let part_dir = temporary_part_path(&root.join("Camera"));
    std::fs::create_dir_all(part_dir.join("sub")).unwrap();
    let not_ours = root.join(".qsp-mine.part");
    std::fs::create_dir_all(&not_ours).unwrap();
    cleanup_abandoned_partials(&root);
    assert!(!part.exists() && !part_dir.exists() && not_ours.exists());

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn test_e2e_loopback_multifile_and_25mb_throughput() {
    let recv_dir = temp_dir("recv_multi");
    let src_dir = temp_dir("src_multi");

    // Prepare nested folder + 25 MiB binary + small text file
    let nested_dir = src_dir.join("ProjectBundle");
    std::fs::create_dir_all(nested_dir.join("sub")).unwrap();
    let small_path = nested_dir.join("sub").join("notes.md");
    std::fs::write(&small_path, b"# QuickShare+ Notes\nFast Rust transfer!").unwrap();

    let big_path = src_dir.join("payload_25mb.bin");
    let mut big_data = vec![0u8; 25 * 1024 * 1024];
    rand::thread_rng().fill_bytes(&mut big_data);
    std::fs::write(&big_path, &big_data).unwrap();

    let expected_big_hash = sha256_file(&big_path);
    let expected_small_hash = sha256_file(&small_path);

    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "ReceiverMac".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::Everyone,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .expect("start receiver");

    let sender = QuickShareManager::start(ManagerConfig {
        device_name: "SenderMac".into(),
        download_dir: temp_dir("sender_dl"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .expect("start sender");

    let mut recv_events = receiver.subscribe();
    let mut send_events = sender.subscribe();

    let target = RemoteDeviceInfo {
        id: "loopback-rx".into(),
        name: "ReceiverMac".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()))],
        port: receiver.listen_port(),
        qr_paired: false,
        fingerprint: None,
    };

    let t0 = Instant::now();
    let send_tid = sender
        .send_files_to_device(target, vec![big_path.clone(), nested_dir.clone()])
        .await
        .expect("start send");

    // Wait for inbound consent request and verify PIN matches outbound PIN
    let mut inbound_tid = String::new();
    let mut inbound_pin = String::new();
    let mut outbound_pin = String::new();

    timeout(Duration::from_secs(10), async {
        while inbound_tid.is_empty() || outbound_pin.is_empty() {
            tokio::select! {
                Ok(ev) = recv_events.recv() => {
                    if let QspEvent::IncomingRequest { request } = ev {
                        assert_eq!(request.files.len(), 2);
                        inbound_pin = request.pin_code;
                        inbound_tid = request.transfer_id;
                    }
                }
                Ok(ev) = send_events.recv() => {
                    if let QspEvent::OutboundConnected { transfer_id, pin_code, .. } = ev {
                        if transfer_id == send_tid {
                            outbound_pin = pin_code;
                        }
                    }
                }
            }
        }
    })
    .await
    .expect("handshake timeout");

    assert_eq!(inbound_pin, outbound_pin);
    receiver
        .respond_consent(&inbound_tid, true)
        .await
        .expect("accept transfer");

    let mut rx_done = None;
    let mut tx_done = None;

    timeout(Duration::from_secs(30), async {
        while rx_done.is_none() || tx_done.is_none() {
            tokio::select! {
                Ok(ev) = recv_events.recv() => {
                    match ev {
                        QspEvent::TransferCompleted { completed } => rx_done = Some(completed),
                        QspEvent::TransferFailed { error, .. } => panic!("rx failed: {error}"),
                        _ => {}
                    }
                }
                Ok(ev) = send_events.recv() => {
                    match ev {
                        QspEvent::TransferCompleted { completed } if completed.transfer_id == send_tid => {
                            tx_done = Some(completed);
                        }
                        QspEvent::TransferFailed { error, .. } => panic!("tx failed: {error}"),
                        _ => {}
                    }
                }
            }
        }
    })
    .await
    .expect("transfer completion timeout");

    let elapsed = t0.elapsed();
    let rx_done = rx_done.unwrap();
    assert_eq!(rx_done.direction, TransferDirection::Inbound);
    assert_eq!(rx_done.saved_paths.len(), 2);
    for p in &rx_done.saved_paths {
        assert!(
            !p.to_string_lossy().starts_with(r"\\?\"),
            "saved_paths must not leak Windows verbatim prefix: {}",
            p.display()
        );
    }

    let rx_big = recv_dir.join("payload_25mb.bin");
    let rx_small = recv_dir.join("ProjectBundle").join("sub").join("notes.md");
    assert_eq!(sha256_file(&rx_big), expected_big_hash);
    assert_eq!(sha256_file(&rx_small), expected_small_hash);

    let mb_per_sec = 25.0 / elapsed.as_secs_f64();
    println!(
        "E2E 25 MiB loopback encrypted transfer completed in {:?} ({:.1} MB/s)",
        elapsed, mb_per_sec
    );

    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
    let _ = std::fs::remove_dir_all(&src_dir);
}

#[tokio::test]
async fn test_e2e_loopback_native_url_and_qr_auto_accept() {
    let recv_dir = temp_dir("recv_qr");
    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "QrRxMac".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::Everyone,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: true,
        auto_accept_qr: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let sender = QuickShareManager::start(ManagerConfig {
        device_name: "QrTxMac".into(),
        download_dir: temp_dir("tx_dl_qr"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let qr = sender.generate_send_qr();
    receiver.pair_receive_qr(&qr.qr_url).expect("pair qr");

    let mut recv_events = receiver.subscribe();
    let target = RemoteDeviceInfo {
        id: "loopback-qr".into(),
        name: "QrRxMac".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()))],
        port: receiver.listen_port(),
        qr_paired: true,
        fingerprint: None,
    };

    let url_str = "https://rust-lang.org/learn".to_string();
    sender
        .send_text_to_device(target, url_str.clone(), TextKind::Url)
        .await
        .expect("send url");

    // Because auto_accept_qr = true, no manual consent is needed!
    let completed = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(QspEvent::TransferCompleted { completed }) = recv_events.recv().await {
                return completed;
            }
        }
    })
    .await
    .expect("qr url transfer timeout");

    assert_eq!(completed.text_content.as_deref(), Some(url_str.as_str()));
    assert_eq!(completed.text_kind, Some(TextKind::Url));
    assert!(!completed.text_is_sensitive);
    assert!(completed.qr_verified);
    assert!(!completed.auto_copied);
    assert!(completed.peer_fingerprint.starts_with("qr:"));

    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
}

#[tokio::test]
async fn test_e2e_rejected_transfer_cleans_up_partials() {
    let recv_dir = temp_dir("recv_reject");
    let src_dir = temp_dir("src_reject");
    let file_path = src_dir.join("secret.bin");
    std::fs::write(&file_path, b"do-not-save-me").unwrap();

    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "RejectRx".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::Everyone,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let sender = QuickShareManager::start(ManagerConfig {
        device_name: "RejectTx".into(),
        download_dir: temp_dir("tx_dl_rej"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let mut recv_events = receiver.subscribe();
    let mut send_events = sender.subscribe();

    let target = RemoteDeviceInfo {
        id: "loopback-rej".into(),
        name: "RejectRx".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()))],
        port: receiver.listen_port(),
        qr_paired: false,
        fingerprint: None,
    };

    sender
        .send_files_to_device(target, vec![file_path])
        .await
        .unwrap();

    let tid = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(QspEvent::IncomingRequest { request }) = recv_events.recv().await {
                return request.transfer_id;
            }
        }
    })
    .await
    .unwrap();

    receiver.respond_consent(&tid, false).await.unwrap();

    let err_msg = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(QspEvent::TransferFailed { error, .. }) = send_events.recv().await {
                return error;
            }
        }
    })
    .await
    .unwrap();

    assert!(err_msg.to_lowercase().contains("declined"));
    assert!(!recv_dir.join("secret.bin").exists());
    // Ensure zero leftover files in recv_dir
    assert_eq!(std::fs::read_dir(&recv_dir).unwrap().count(), 0);

    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
    let _ = std::fs::remove_dir_all(&src_dir);
}

// ---------------------------------------------------------------------------
// Regression tests for the "protocol error" reports
// ---------------------------------------------------------------------------

#[test]
fn test_endpoint_info_hidden_name_17_bytes_parses() {
    // flag byte: visibility bit (0x10) set => hidden name, device type 1 (phone) in bits 1..3
    let mut raw = vec![0x10 | (1 << 1)];
    raw.extend_from_slice(&[0xAB; 16]);
    assert_eq!(raw.len(), 17);
    let ei = EndpointInfo::parse(&raw).expect("17-byte hidden endpoint_info must parse");
    assert!(ei.name.is_none());
    assert_eq!(ei.device_type, DeviceType::from_raw(1));

    // Visible flag but the name-length byte is missing: tolerated as "no name".
    let mut raw2 = vec![0x00];
    raw2.extend_from_slice(&[0x01; 16]);
    assert!(EndpointInfo::parse(&raw2).expect("parse").name.is_none());

    // Genuinely too short is still rejected.
    assert!(EndpointInfo::parse(&raw[..16]).is_none());
}

#[test]
fn test_user_facing_errors_are_human() {
    use qsp_core::QspError;
    for e in [
        QspError::Protocol("Expected PairedKeyResult".into()),
        QspError::MissingField("introduction"),
        QspError::PeerClosed,
        QspError::DeviceUnavailable,
        QspError::Timeout("handshake"),
        QspError::Io(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
    ] {
        let m = e.user_message();
        assert!(!m.contains("Protocol error"), "{m}");
        assert!(!m.contains("Missing required"), "{m}");
        assert!(!m.contains("Expected PairedKeyResult"), "{m}");
    }
    assert_eq!(QspError::PeerClosed.user_message(), "The other device closed the connection.");
}

#[tokio::test]
async fn test_secure_send_keeps_sequence_order_under_concurrency() {
    use qsp_core::framing::{read_frame, send_secure};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let client = Ukey2ClientHandshake::start();
    let server = Ukey2ServerHandshake::handle_client_init(&client.client_init_raw).unwrap();
    let ckeys = client.finish(server.server_init_bytes()).unwrap();
    let skeys = server.finish(&client.client_finish_raw).unwrap();

    let (a, b) = tokio::io::duplex(64 * 1024);
    let (_ar, aw) = tokio::io::split(a);
    let (mut br, _bw) = tokio::io::split(b);
    let writer = Arc::new(Mutex::new(aw));
    let tx = Arc::new(Mutex::new(SecureChannel::new(&ckeys)));

    const TASKS: usize = 16;
    const PER: usize = 40;
    let mut handles = Vec::new();
    for t in 0..TASKS {
        let (w, c) = (Arc::clone(&writer), Arc::clone(&tx));
        handles.push(tokio::spawn(async move {
            for i in 0..PER {
                send_secure(&w, &c, format!("t{t}-{i}").into_bytes()).await.unwrap();
                tokio::task::yield_now().await;
            }
        }));
    }
    let mut rx = SecureChannel::new(&skeys);
    for _ in 0..TASKS * PER {
        let raw = timeout(Duration::from_secs(10), read_frame(&mut br))
            .await
            .expect("read timeout")
            .unwrap();
        // decrypt_frame errors with "Sequence mismatch" if frames hit the wire out of order
        rx.decrypt_frame(&raw).expect("frames must arrive in sequence order");
    }
    for h in handles {
        h.await.unwrap();
    }
}

/// A minimal Android-like receiver: skips nothing, sends plaintext + encrypted keep-alives
/// before the real frames, acks the text payload, and then closes the socket immediately.
#[tokio::test]
async fn test_text_send_succeeds_when_peer_closes_right_after_ack() {
    use prost::Message;
    use qsp_core::framing::{read_frame, send_secure, write_frame};
    use qsp_core::inbound::{build_keepalive_frame, send_bytes_payload};
    use qsp_core::proto::offline::{
        offline_frame::Version as OV,
        payload_transfer_frame::{PacketType, PayloadHeader},
        v1_frame::FrameType as OT, ConnectionResponseFrame, OfflineFrame, PayloadTransferFrame,
        V1Frame,
    };
    use qsp_core::proto::offline::connection_response_frame::ResponseStatus;
    use qsp_core::proto::sharing_nearby::{
        connection_response_frame::Status as SStatus, frame::Version as SV,
        v1_frame::FrameType as ST, ConnectionResponseFrame as SResp, Frame as SFrame,
        PairedKeyEncryptionFrame, PairedKeyResultFrame, V1Frame as SV1,
    };
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut rd, wr) = stream.into_split();
        let wr = Arc::new(Mutex::new(wr));

        let _conn_req = read_frame(&mut rd).await.unwrap();
        let client_init = read_frame(&mut rd).await.unwrap();
        let hs = Ukey2ServerHandshake::handle_client_init(&client_init).unwrap();
        write_frame(&mut *wr.lock().await, hs.server_init_bytes()).await.unwrap();
        let finish = read_frame(&mut rd).await.unwrap();
        let keys = hs.finish(&finish).unwrap();
        let _client_resp = read_frame(&mut rd).await.unwrap();

        // Plaintext keep-alive first (must be skipped), then ConnectionResponse(Accept)
        let ka = build_keepalive_frame(false);
        write_frame(&mut *wr.lock().await, &ka.encode_to_vec()).await.unwrap();
        #[allow(deprecated)]
        let resp = OfflineFrame {
            version: Some(OV::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OT::ConnectionResponse as i32),
                connection_response: Some(ConnectionResponseFrame {
                    response: Some(ResponseStatus::Accept as i32),
                    status: Some(0),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        write_frame(&mut *wr.lock().await, &resp.encode_to_vec()).await.unwrap();

        let tx = Arc::new(Mutex::new(SecureChannel::new(&keys)));
        let mut rx = SecureChannel::new(&keys);
        let send = |f: OfflineFrame| {
            let (w, t) = (Arc::clone(&wr), Arc::clone(&tx));
            async move { send_secure(&w, &t, f.encode_to_vec()).await }
        };

        // Encrypted keep-alive before any sharing frame
        send(build_keepalive_frame(false)).await.unwrap();

        let sharing = |ty: ST, body: SV1| SFrame {
            version: Some(SV::V1 as i32),
            v1: Some(SV1 { r#type: Some(ty as i32), ..body }),
        };
        let pke = sharing(
            ST::PairedKeyEncryption,
            SV1 {
                paired_key_encryption: Some(PairedKeyEncryptionFrame {
                    signed_data: Some(vec![0; 72]),
                    secret_id_hash: Some(vec![0; 6]),
                    optional_signed_data: None,
                    qr_code_handshake_data: None,
                }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, pke.encode_to_vec(), 11).await.unwrap();
        let pkr = sharing(
            ST::PairedKeyResult,
            SV1 {
                paired_key_result: Some(PairedKeyResultFrame { status: Some(3), os_type: None }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, pkr.encode_to_vec(), 12).await.unwrap();

        let (_, _pke) = next_payload(&mut rd, &mut rx).await;
        let (_, _pkr) = next_payload(&mut rd, &mut rx).await;
        let (_, intro_bytes) = next_payload(&mut rd, &mut rx).await;
        let intro = SFrame::decode(intro_bytes.as_slice()).unwrap();
        let text_pid = intro.v1.unwrap().introduction.unwrap().text_metadata[0].payload_id.unwrap();

        let accept = sharing(
            ST::Response,
            SV1 {
                connection_response: Some(SResp {
                    status: Some(SStatus::Accept as i32),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, accept.encode_to_vec(), 13).await.unwrap();

        let (pid, text) = next_payload(&mut rd, &mut rx).await;
        assert_eq!(pid, text_pid);

        // Ack the text, then hang up immediately.
        send(OfflineFrame {
            version: Some(OV::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OT::PayloadTransfer as i32),
                payload_transfer: Some(PayloadTransferFrame {
                    packet_type: Some(PacketType::PayloadAck as i32),
                    payload_header: Some(PayloadHeader { id: Some(pid), ..Default::default() }),
                    payload_chunk: None,
                    control_message: None,
                }),
                ..Default::default()
            }),
        })
        .await
        .unwrap();
        String::from_utf8(text).unwrap()
        // sockets dropped here => immediate close
    });

    let sender = QuickShareManager::start(ManagerConfig {
        device_name: "TextTxMac".into(),
        download_dir: temp_dir("tx_text_close"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();
    let mut events = sender.subscribe();
    let target = RemoteDeviceInfo {
        id: "mock-android".into(),
        name: "Mock".into(),
        device_type: DeviceType::Phone,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], port))],
        port,
        qr_paired: false,
        fingerprint: None,
    };
    sender
        .send_text_to_device(target, "hello from mac".into(), TextKind::Plain)
        .await
        .unwrap();

    let outcome = timeout(Duration::from_secs(15), async {
        loop {
            match events.recv().await {
                Ok(QspEvent::TransferCompleted { .. }) => return Ok(()),
                Ok(QspEvent::TransferFailed { error, .. }) => return Err(error),
                _ => {}
            }
        }
    })
    .await
    .expect("text transfer outcome timeout");
    assert!(outcome.is_ok(), "send must succeed, got failure: {outcome:?}");
    assert_eq!(peer.await.unwrap(), "hello from mac");
    sender.shutdown();
}

/// Read one complete BYTES payload: (payload_id, bytes). Skips keep-alives, acks, etc.
async fn next_payload(
    rd: &mut tokio::net::tcp::OwnedReadHalf,
    rx: &mut SecureChannel,
) -> (i64, Vec<u8>) {
    use prost::Message;
    use qsp_core::framing::read_frame;
    use qsp_core::proto::offline::{
        payload_transfer_frame::{payload_chunk::Flags, PacketType},
        OfflineFrame,
    };
    let mut buf: Vec<u8> = Vec::new();
    loop {
        let raw = read_frame(rd).await.unwrap();
        let plain = rx.decrypt_frame(&raw).unwrap();
        let off = OfflineFrame::decode(plain.as_slice()).unwrap();
        let Some(pt) = off.v1.and_then(|v| v.payload_transfer) else { continue };
        if pt.packet_type != Some(PacketType::Data as i32) {
            continue;
        }
        let (h, c) = (pt.payload_header.unwrap(), pt.payload_chunk.unwrap());
        buf.extend_from_slice(&c.body.unwrap_or_default());
        if c.flags.unwrap_or(0) & (Flags::LastChunk as i32) != 0 {
            return (h.id.unwrap(), buf);
        }
    }
}

#[test]
fn test_device_fingerprint_normalization_and_guards() {
    use qsp_core::device_fingerprint;

    let a = device_fingerprint("  Pixel   9\tPro ", DeviceType::Phone).expect("valid phone");
    let b = device_fingerprint("pixel 9 pro", DeviceType::Phone).expect("normalized phone");
    assert!(a.starts_with("dev:"));
    assert_eq!(a, b);

    let tablet = device_fingerprint("Pixel 9 Pro", DeviceType::Tablet).expect("valid tablet");
    assert_ne!(a, tablet);

    for generic in [
        "",
        "   ",
        "Nearby Device",
        "  nearby   device ",
        "Phone",
        "Android",
        "Quick Share",
        "Mac",
        "PC",
        "Windows",
        "Computer",
        "Tablet",
        "Laptop",
        "Device",
    ] {
        assert!(
            device_fingerprint(generic, DeviceType::Phone).is_none(),
            "expected None for generic name '{generic}'"
        );
        assert!(
            device_fingerprint(generic, DeviceType::Unknown).is_none(),
            "expected None for generic name '{generic}'"
        );
    }
}

#[tokio::test]
async fn test_e2e_trusted_device_auto_accepts_across_sessions() {
    let recv_dir = temp_dir("recv_trust");
    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "TrustRxMac".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::Everyone,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: true,
        auto_accept_qr: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let sender = QuickShareManager::start(ManagerConfig {
        device_name: "Pixel 9 Pro".into(),
        download_dir: temp_dir("tx_dl_trust"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let mut recv_events = receiver.subscribe();
    let target = RemoteDeviceInfo {
        id: "loopback-trust".into(),
        name: "TrustRxMac".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()))],
        port: receiver.listen_port(),
        qr_paired: false,
        fingerprint: None,
    };

    // Session 1: untrusted peer triggers IncomingRequest with a stable dev: fingerprint
    sender
        .send_text_to_device(target.clone(), "first item".into(), TextKind::Plain)
        .await
        .expect("send first");

    let req = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(QspEvent::IncomingRequest { request }) = recv_events.recv().await {
                return request;
            }
        }
    })
    .await
    .expect("first incoming request timeout");

    assert!(req.peer_fingerprint.starts_with("dev:"));
    assert!(!req.trusted);

    receiver
        .respond_consent(&req.transfer_id, true)
        .await
        .expect("accept first");

    let first_done = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(QspEvent::TransferCompleted { completed }) = recv_events.recv().await {
                return completed;
            }
        }
    })
    .await
    .expect("first transfer completion timeout");
    assert_eq!(first_done.text_content.as_deref(), Some("first item"));

    // Trust the peer for subsequent sessions
    receiver.set_trust_policy(HashSet::from([req.peer_fingerprint.clone()]), true, true);

    // Session 2: brand new connection & ephemeral UKEY2 keys must auto-accept without IncomingRequest
    sender
        .send_text_to_device(target, "second item".into(), TextKind::Plain)
        .await
        .expect("send second");

    let second_done = timeout(Duration::from_secs(10), async {
        loop {
            match recv_events.recv().await {
                Ok(QspEvent::IncomingRequest { .. }) => {
                    panic!("trusted device should auto-accept without IncomingRequest");
                }
                Ok(QspEvent::TransferCompleted { completed }) => return completed,
                Ok(QspEvent::TransferFailed { error, .. }) => panic!("second failed: {error}"),
                _ => {}
            }
        }
    })
    .await
    .expect("second transfer completion timeout");

    assert_eq!(second_done.text_content.as_deref(), Some("second item"));
    assert_eq!(second_done.peer_fingerprint, req.peer_fingerprint);

    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
}

#[tokio::test]
async fn test_e2e_trusted_only_visibility_accepts_trusted_and_rejects_untrusted() {
    let recv_dir = temp_dir("recv_trusted_only");
    let trusted_fp =
        qsp_core::device_fingerprint("TrustedPhone", DeviceType::Laptop).expect("valid fp");
    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "TrustedOnlyMac".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::TrustedOnly,
        trusted_fingerprints: HashSet::from([trusted_fp.clone()]),
        auto_accept_trusted: true,
        auto_accept_qr: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let untrusted_sender = QuickShareManager::start(ManagerConfig {
        device_name: "StrangerPhone".into(),
        download_dir: temp_dir("tx_dl_stranger"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let trusted_sender = QuickShareManager::start(ManagerConfig {
        device_name: "TrustedPhone".into(),
        download_dir: temp_dir("tx_dl_trusted"),
        listen_port: 0,
        visibility: VisibilityMode::Paused,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .unwrap();

    let target = RemoteDeviceInfo {
        id: "loopback-trusted-only".into(),
        name: "TrustedOnlyMac".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()))],
        port: receiver.listen_port(),
        qr_paired: false,
        fingerprint: None,
    };

    let mut recv_events = receiver.subscribe();
    let mut untrusted_events = untrusted_sender.subscribe();

    untrusted_sender
        .send_text_to_device(target.clone(), "blocked".into(), TextKind::Plain)
        .await
        .expect("start untrusted send");

    let tx_err = timeout(Duration::from_secs(10), async {
        loop {
            match untrusted_events.recv().await {
                Ok(QspEvent::TransferFailed { error, .. }) => return error,
                Ok(QspEvent::TransferCompleted { .. }) => {
                    panic!("untrusted sender must be rejected in TrustedOnly mode");
                }
                _ => {}
            }
        }
    })
    .await
    .expect("untrusted rejection timeout");
    assert!(tx_err.to_lowercase().contains("declined"));

    // Verify receiver also failed/rejected without emitting IncomingRequest
    timeout(Duration::from_secs(5), async {
        loop {
            match recv_events.recv().await {
                Ok(QspEvent::IncomingRequest { .. }) => {
                    panic!("untrusted sender must not emit IncomingRequest in TrustedOnly mode");
                }
                Ok(QspEvent::TransferFailed { .. }) => break,
                _ => {}
            }
        }
    })
    .await
    .expect("receiver rejection event timeout");

    // Now trusted sender succeeds automatically without IncomingRequest
    trusted_sender
        .send_text_to_device(target, "welcome back".into(), TextKind::Plain)
        .await
        .expect("start trusted send");

    let done = timeout(Duration::from_secs(10), async {
        loop {
            match recv_events.recv().await {
                Ok(QspEvent::IncomingRequest { .. }) => {
                    panic!("trusted peer should auto-accept in TrustedOnly mode");
                }
                Ok(QspEvent::TransferCompleted { completed }) => return completed,
                Ok(QspEvent::TransferFailed { error, .. }) => {
                    panic!("trusted transfer failed: {error}");
                }
                _ => {}
            }
        }
    })
    .await
    .expect("trusted completion timeout");

    assert_eq!(done.text_content.as_deref(), Some("welcome back"));
    assert_eq!(done.peer_fingerprint, trusted_fp);

    untrusted_sender.shutdown();
    trusted_sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
}

#[tokio::test]
async fn test_e2e_anonymous_peer_stays_ecdh_and_untrusted() {
    use prost::Message;
    use qsp_core::framing::{read_frame, send_secure, write_frame};
    use qsp_core::inbound::send_bytes_payload;
    use qsp_core::proto::offline::{
        connection_request_frame::Medium,
        connection_response_frame::ResponseStatus,
        offline_frame::Version as OV,
        v1_frame::FrameType as OT,
        ConnectionRequestFrame, ConnectionResponseFrame, OfflineFrame, V1Frame,
    };
    use qsp_core::proto::sharing_nearby::{
        frame::Version as SV,
        text_metadata::Type as ProtoTextType,
        v1_frame::FrameType as ST,
        Frame as SFrame, IntroductionFrame, PairedKeyEncryptionFrame, PairedKeyResultFrame,
        TextMetadata as ProtoTextMetadata, V1Frame as SV1,
    };
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let recv_dir = temp_dir("recv_anon");
    let receiver = QuickShareManager::start(ManagerConfig {
        device_name: "AnonRxMac".into(),
        download_dir: recv_dir.clone(),
        listen_port: 0,
        visibility: VisibilityMode::Everyone,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: true,
        auto_accept_qr: true,
        ..Default::default()
    })
    .await
    .unwrap();

    let mut recv_events = receiver.subscribe();
    let addr = SocketAddr::from(([127, 0, 0, 1], receiver.listen_port()));

    let peer_task = tokio::spawn(async move {
        let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (mut rd, wr_raw) = stream.into_split();
        let wr = Arc::new(Mutex::new(wr_raw));

        // 17-byte hidden-name EndpointInfo (visibility bit 0x10 set => no name)
        let mut hidden_ep = vec![0x10 | (1 << 1)];
        hidden_ep.extend_from_slice(&[0xAB; 16]);
        let conn_req = OfflineFrame {
            version: Some(OV::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OT::ConnectionRequest as i32),
                connection_request: Some(ConnectionRequestFrame {
                    endpoint_id: Some("ANON".into()),
                    endpoint_name: None,
                    mediums: vec![Medium::WifiLan as i32],
                    endpoint_info: Some(hidden_ep),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        write_frame(&mut *wr.lock().await, &conn_req.encode_to_vec())
            .await
            .unwrap();

        let hs = Ukey2ClientHandshake::start();
        write_frame(&mut *wr.lock().await, &hs.client_init_raw)
            .await
            .unwrap();
        let server_init = read_frame(&mut rd).await.unwrap();
        let keys = hs.finish(&server_init).unwrap();

        write_frame(&mut *wr.lock().await, &hs.client_finish_raw)
            .await
            .unwrap();
        #[allow(deprecated)]
        let conn_resp = OfflineFrame {
            version: Some(OV::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OT::ConnectionResponse as i32),
                connection_response: Some(ConnectionResponseFrame {
                    status: Some(0),
                    response: Some(ResponseStatus::Accept as i32),
                    safe_to_disconnect_version: Some(6),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        write_frame(&mut *wr.lock().await, &conn_resp.encode_to_vec())
            .await
            .unwrap();
        let _peer_resp = read_frame(&mut rd).await.unwrap();

        let tx = Arc::new(Mutex::new(SecureChannel::new(&keys)));
        let mut rx = SecureChannel::new(&keys);
        let send = |f: OfflineFrame| {
            let (w, t) = (Arc::clone(&wr), Arc::clone(&tx));
            async move { send_secure(&w, &t, f.encode_to_vec()).await }
        };

        let (_, _rx_pke) = next_payload(&mut rd, &mut rx).await;
        let sharing = |ty: ST, body: SV1| SFrame {
            version: Some(SV::V1 as i32),
            v1: Some(SV1 { r#type: Some(ty as i32), ..body }),
        };
        let pke = sharing(
            ST::PairedKeyEncryption,
            SV1 {
                paired_key_encryption: Some(PairedKeyEncryptionFrame {
                    signed_data: Some(vec![0; 72]),
                    secret_id_hash: Some(vec![0; 6]),
                    optional_signed_data: None,
                    qr_code_handshake_data: None,
                }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, pke.encode_to_vec(), 21)
            .await
            .unwrap();

        let pkr = sharing(
            ST::PairedKeyResult,
            SV1 {
                paired_key_result: Some(PairedKeyResultFrame {
                    status: Some(3),
                    os_type: None,
                }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, pkr.encode_to_vec(), 22)
            .await
            .unwrap();
        let (_, _rx_pkr) = next_payload(&mut rd, &mut rx).await;

        let intro = sharing(
            ST::Introduction,
            SV1 {
                introduction: Some(IntroductionFrame {
                    text_metadata: vec![ProtoTextMetadata {
                        text_title: Some("Anon Note".into()),
                        r#type: Some(ProtoTextType::Text as i32),
                        payload_id: Some(99),
                        size: Some(5),
                        id: Some(1),
                        is_sensitive_text: Some(false),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        send_bytes_payload(&send, intro.encode_to_vec(), 23)
            .await
            .unwrap();

        // Wait until receiver sends consent Reject (or closes)
        let _ = next_payload(&mut rd, &mut rx).await;
    });

    let req = timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(QspEvent::IncomingRequest { request }) = recv_events.recv().await {
                return request;
            }
        }
    })
    .await
    .expect("anonymous incoming request timeout");

    assert_eq!(req.device.name, "Nearby Device");
    assert!(
        req.peer_fingerprint.starts_with("ecdh:"),
        "expected ecdh: fingerprint, got {}",
        req.peer_fingerprint
    );
    assert!(!req.trusted);

    receiver.respond_consent(&req.transfer_id, false).await.unwrap();
    let _ = timeout(Duration::from_secs(5), peer_task).await;
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
}

fn loopback_target(port: u16) -> RemoteDeviceInfo {
    RemoteDeviceInfo {
        id: "loopback".into(),
        name: "Loopback".into(),
        device_type: DeviceType::Laptop,
        addresses: vec![SocketAddr::from(([127, 0, 0, 1], port))],
        port,
        qr_paired: false,
        fingerprint: None,
    }
}

async fn start_test_manager(name: &str, dir: PathBuf, vis: VisibilityMode) -> QuickShareManager {
    QuickShareManager::start(ManagerConfig {
        device_name: name.into(),
        download_dir: dir,
        listen_port: 0,
        visibility: vis,
        trusted_fingerprints: HashSet::new(),
        auto_accept_trusted: false,
        auto_accept_qr: false,
        ..Default::default()
    })
    .await
    .expect("start manager")
}

/// A send that never gets past connecting (or is canceled there) must still tell the UI.
#[tokio::test]
async fn test_failed_or_canceled_connection_reports_exactly_one_failure() {
    let dir = temp_dir("connect_fail");
    let sender = start_test_manager("Tx", dir.clone(), VisibilityMode::Paused).await;

    // Nothing listens on this port.
    let closed = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    // Accepts connections (kernel backlog) but never answers the handshake.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let silent_port = silent.local_addr().unwrap().port();

    for (port, cancel) in [(closed, false), (silent_port, true)] {
        let mut events = sender.subscribe();
        let tid = sender
            .send_text_to_device(loopback_target(port), "hi".into(), TextKind::Plain)
            .await
            .unwrap();
        if cancel {
            tokio::time::sleep(Duration::from_millis(200)).await;
            sender.cancel_outbound(&tid).await.unwrap();
        }
        let mut failures = 0;
        let _ = timeout(Duration::from_secs(3), async {
            while let Ok(ev) = events.recv().await {
                if let QspEvent::TransferFailed { transfer_id, direction, .. } = ev {
                    assert_eq!(transfer_id, tid);
                    assert_eq!(direction, TransferDirection::Outbound);
                    failures += 1;
                }
            }
        })
        .await;
        assert_eq!(failures, 1, "cancel={cancel}");
    }
    sender.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}

/// macOS allows 256 open files per process by default; receiving must not hold one per file.
#[cfg(unix)]
#[tokio::test]
async fn test_receiving_many_files_keeps_few_files_open() {
    let recv_dir = temp_dir("many_rx");
    let src = temp_dir("many_tx").join("Trip");
    std::fs::create_dir_all(src.join("day1")).unwrap();
    const N: usize = 400;
    for i in 0..N {
        // Includes empty files, which only ever get a final chunk.
        let body = if i % 10 == 0 { String::new() } else { format!("payload-{i}") };
        std::fs::write(src.join("day1").join(format!("{i}.txt")), body).unwrap();
    }
    let receiver = start_test_manager("Rx", recv_dir.clone(), VisibilityMode::Everyone).await;
    let sender = start_test_manager("Tx", temp_dir("many_dl"), VisibilityMode::Paused).await;
    let mut events = receiver.subscribe();
    sender
        .send_files_to_device(loopback_target(receiver.listen_port()), vec![src.clone()])
        .await
        .unwrap();

    let mut most_partials = 0;
    let completed = timeout(Duration::from_secs(60), async {
        loop {
            match events.recv().await {
                Ok(QspEvent::IncomingRequest { request }) => {
                    receiver.respond_consent(&request.transfer_id, true).await.unwrap();
                }
                Ok(QspEvent::TransferProgress { .. }) => {
                    let partials = std::fs::read_dir(recv_dir.join("Trip/day1"))
                        .unwrap()
                        .flatten()
                        .filter(|e| e.file_name().to_string_lossy().starts_with(".qsp-"))
                        .count();
                    most_partials = most_partials.max(partials);
                }
                Ok(QspEvent::TransferCompleted { completed }) => break completed,
                Ok(QspEvent::TransferFailed { error, .. }) => panic!("rx failed: {error}"),
                _ => {}
            }
        }
    })
    .await
    .expect("transfer finishes");

    assert_eq!(completed.saved_paths.len(), N);
    assert!(most_partials < 10, "{most_partials} partial files at once");
    assert_eq!(std::fs::read(recv_dir.join("Trip/day1/7.txt")).unwrap(), b"payload-7");
    assert_eq!(std::fs::read(recv_dir.join("Trip/day1/10.txt")).unwrap(), b"");
    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&recv_dir);
    let _ = std::fs::remove_dir_all(src.parent().unwrap());
}

#[tokio::test]
async fn test_receive_rules_sort_files_and_contain_a_hostile_device_name() {
    let base = temp_dir("rules");
    let recv_dir = base.join("rx");
    let src = base.join("tx");
    std::fs::create_dir_all(src.join("Trip")).unwrap();
    std::fs::write(src.join("a.jpg"), b"jpg").unwrap();
    std::fs::write(src.join("b.zip"), b"zip").unwrap();
    std::fs::write(src.join("Trip/c.jpg"), b"trip").unwrap();

    let receiver = start_test_manager("Rx", recv_dir.clone(), VisibilityMode::Everyone).await;
    receiver.set_receive_rules(qsp_core::ReceiveRules {
        sort_by_type: true,
        trusted_device_folders: true,
    });
    let sender = start_test_manager("../../evil", base.join("dl"), VisibilityMode::Paused).await;
    let mut events = receiver.subscribe();
    let roots = vec![src.join("a.jpg"), src.join("b.zip"), src.join("Trip")];

    // First from an unknown device, then again once it is trusted.
    for folder in ["", ".._.._evil"] {
        sender
            .send_files_to_device(loopback_target(receiver.listen_port()), roots.clone())
            .await
            .unwrap();
        timeout(Duration::from_secs(20), async {
            loop {
                match events.recv().await.unwrap() {
                    QspEvent::IncomingRequest { request } => {
                        receiver.set_trust_policy(
                            HashSet::from([request.peer_fingerprint.clone()]),
                            true,
                            true,
                        );
                        receiver.respond_consent(&request.transfer_id, true).await.unwrap();
                    }
                    QspEvent::TransferCompleted { .. } => break,
                    QspEvent::TransferFailed { error, .. } => panic!("rx failed: {error}"),
                    _ => {}
                }
            }
        })
        .await
        .expect("transfer finishes");
        let dir = recv_dir.join(folder);
        assert_eq!(std::fs::read(dir.join("Photos/a.jpg")).unwrap(), b"jpg");
        assert_eq!(std::fs::read(dir.join("b.zip")).unwrap(), b"zip");
        assert_eq!(std::fs::read(dir.join("Trip/c.jpg")).unwrap(), b"trip");
    }
    sender.shutdown();
    receiver.shutdown();
    let _ = std::fs::remove_dir_all(&base);
}

/// What the scripted receiver does once it has read every byte of both files.
#[derive(Clone, Copy, Debug)]
enum AfterFiles {
    /// Ends the session with a Disconnection frame, never having acked a payload.
    Disconnect,
    /// Just closes the socket, never having acked a payload.
    Hangup,
    /// Acks only the first file, then disconnects: the second one was not saved.
    AckFirstThenDisconnect,
    /// Cancels, then disconnects.
    CancelThenDisconnect,
    /// Disconnects after the first file, before the second one has arrived.
    DisconnectAfterFirstFile,
}

/// Send two files to a scripted receiver and return the outcome the user would see.
async fn send_two_files_to(after: AfterFiles) -> Result<(), String> {
    use prost::Message;
    use qsp_core::framing::{read_frame, send_secure, write_frame};
    use qsp_core::inbound::{build_disconnection_request, send_bytes_payload};
    use qsp_core::proto::offline::{
        connection_response_frame::ResponseStatus,
        offline_frame::Version as OV,
        payload_transfer_frame::{PacketType, PayloadHeader},
        v1_frame::FrameType as OT,
        ConnectionResponseFrame, OfflineFrame, PayloadTransferFrame, V1Frame,
    };
    use qsp_core::proto::sharing_nearby::{
        connection_response_frame::Status as SStatus, frame::Version as SV,
        v1_frame::FrameType as ST, ConnectionResponseFrame as SResp, Frame as SFrame,
        PairedKeyEncryptionFrame, PairedKeyResultFrame, V1Frame as SV1,
    };
    use std::sync::Arc;
    use tokio::sync::Mutex;

    let dir = temp_dir(&format!("tx_unacked_{after:?}"));
    // When the receiver leaves after the first file, the second one must be far larger than the
    // socket buffers, so it cannot be fully sent before the hang-up.
    let second_len = match after {
        AfterFiles::DisconnectAfterFirstFile => 32 * 1024 * 1024,
        _ => 1024 * 1024,
    };
    let files = vec![dir.join("a.bin"), dir.join("b.bin")];
    std::fs::write(&files[0], vec![1u8; 10_000]).unwrap();
    std::fs::write(&files[1], vec![2u8; second_len]).unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let peer = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut rd, wr) = stream.into_split();
        let wr = Arc::new(Mutex::new(wr));
        let _conn_req = read_frame(&mut rd).await.unwrap();
        let client_init = read_frame(&mut rd).await.unwrap();
        let hs = Ukey2ServerHandshake::handle_client_init(&client_init).unwrap();
        write_frame(&mut *wr.lock().await, hs.server_init_bytes()).await.unwrap();
        let finish = read_frame(&mut rd).await.unwrap();
        let keys = hs.finish(&finish).unwrap();
        let _client_resp = read_frame(&mut rd).await.unwrap();
        #[allow(deprecated)]
        let resp = OfflineFrame {
            version: Some(OV::V1 as i32),
            v1: Some(V1Frame {
                r#type: Some(OT::ConnectionResponse as i32),
                connection_response: Some(ConnectionResponseFrame {
                    response: Some(ResponseStatus::Accept as i32),
                    status: Some(0),
                    ..Default::default()
                }),
                ..Default::default()
            }),
        };
        write_frame(&mut *wr.lock().await, &resp.encode_to_vec()).await.unwrap();

        let tx = Arc::new(Mutex::new(SecureChannel::new(&keys)));
        let mut rx = SecureChannel::new(&keys);
        let send = |f: OfflineFrame| {
            let (w, t) = (Arc::clone(&wr), Arc::clone(&tx));
            async move { send_secure(&w, &t, f.encode_to_vec()).await }
        };
        let sharing = |ty: ST, body: SV1| {
            SFrame {
                version: Some(SV::V1 as i32),
                v1: Some(SV1 { r#type: Some(ty as i32), ..body }),
            }
            .encode_to_vec()
        };
        let pke = PairedKeyEncryptionFrame {
            signed_data: Some(vec![0; 72]),
            secret_id_hash: Some(vec![0; 6]),
            ..Default::default()
        };
        let pke = SV1 { paired_key_encryption: Some(pke), ..Default::default() };
        send_bytes_payload(&send, sharing(ST::PairedKeyEncryption, pke), 11).await.unwrap();
        let pkr = PairedKeyResultFrame { status: Some(3), os_type: None };
        let pkr = SV1 { paired_key_result: Some(pkr), ..Default::default() };
        send_bytes_payload(&send, sharing(ST::PairedKeyResult, pkr), 12).await.unwrap();
        for _ in 0..3 {
            next_payload(&mut rd, &mut rx).await; // PKE, PKR, Introduction
        }
        let ok = SResp { status: Some(SStatus::Accept as i32), ..Default::default() };
        let ok = SV1 { connection_response: Some(ok), ..Default::default() };
        send_bytes_payload(&send, sharing(ST::Response, ok), 13).await.unwrap();

        let (first_pid, first) = next_payload(&mut rd, &mut rx).await;
        assert_eq!(first.len(), 10_000);
        if matches!(after, AfterFiles::DisconnectAfterFirstFile) {
            send(build_disconnection_request()).await.unwrap();
            return;
        }
        let (_, second) = next_payload(&mut rd, &mut rx).await;
        assert_eq!(second.len(), second_len);
        match after {
            AfterFiles::Hangup => return,
            AfterFiles::AckFirstThenDisconnect => {
                let ack = PayloadTransferFrame {
                    packet_type: Some(PacketType::PayloadAck as i32),
                    payload_header: Some(PayloadHeader {
                        id: Some(first_pid),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                send(OfflineFrame {
                    version: Some(OV::V1 as i32),
                    v1: Some(V1Frame {
                        r#type: Some(OT::PayloadTransfer as i32),
                        payload_transfer: Some(ack),
                        ..Default::default()
                    }),
                })
                .await
                .unwrap();
            }
            AfterFiles::CancelThenDisconnect => {
                let cancel = sharing(ST::Cancel, SV1::default());
                send_bytes_payload(&send, cancel, 14).await.unwrap();
            }
            _ => {}
        }
        send(build_disconnection_request()).await.unwrap();
        // Keep reading until the sender is done, so our close is never a reset.
        while read_frame(&mut rd).await.is_ok() {}
    });

    let sender = start_test_manager("FileTxMac", dir.clone(), VisibilityMode::Paused).await;
    let mut events = sender.subscribe();
    sender.send_files_to_device(loopback_target(port), files).await.unwrap();
    let outcome = timeout(Duration::from_secs(20), async {
        loop {
            match events.recv().await {
                Ok(QspEvent::TransferCompleted { .. }) => return Ok(()),
                Ok(QspEvent::TransferFailed { error, .. }) => return Err(error),
                _ => {}
            }
        }
    })
    .await
    .expect("file transfer outcome timeout");
    peer.await.unwrap();
    sender.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    outcome
}

/// Many phones never ack file payloads: they take every byte and end the session. That is a
/// finished send, not "The other device closed the connection."
#[tokio::test]
async fn test_file_send_succeeds_when_peer_never_acks_and_disconnects() {
    assert_eq!(send_two_files_to(AfterFiles::Disconnect).await, Ok(()));
    assert_eq!(send_two_files_to(AfterFiles::Hangup).await, Ok(()));
}

#[tokio::test]
async fn test_file_send_still_fails_when_peer_did_not_take_everything() {
    let closed = qsp_core::QspError::PeerClosed.user_message();
    assert_eq!(send_two_files_to(AfterFiles::AckFirstThenDisconnect).await, Err(closed));
    assert!(send_two_files_to(AfterFiles::DisconnectAfterFirstFile).await.is_err());
    let canceled = send_two_files_to(AfterFiles::CancelThenDisconnect).await.unwrap_err();
    assert!(canceled.to_lowercase().contains("cancel"), "got: {canceled}");
}
