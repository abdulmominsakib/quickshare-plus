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
    let ep = [b'A', b'7', b'k', b'2'];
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
    cleanup_abandoned_partials(&root);
    assert!(!part.exists());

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
