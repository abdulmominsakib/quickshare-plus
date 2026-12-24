use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use chrono::Utc;
use tokio::net::TcpListener;
use tokio::sync::{broadcast, oneshot, Mutex, Semaphore};
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::endpoint::generate_endpoint_id;
use crate::error::{QspError, Result};
use crate::inbound::{run_inbound_session, InboundConfig, InboundConsentHandle};
use crate::mdns::{Advertisement, MdnsService};
use crate::outbound::{run_outbound_session, OutboundPayload};
use crate::qr::{QuickShareQrCode, QuickShareQrSender};
use crate::safety::{ReceiveRules, available_disk_bytes, cleanup_abandoned_partials, expand_selection};
use crate::types::{
    DeviceType, DoctorCheck, DoctorReport, QrPairingResult, QspEvent, RemoteDeviceInfo, SendQrSession,
    TextKind, VisibilityMode,
};
use crate::usb::find_adb_binary;

const MAX_ACTIVE_INBOUND: usize = 8;

#[derive(Debug, Clone)]
pub struct ManagerConfig {
    pub device_name: String,
    pub download_dir: PathBuf,
    pub listen_port: u16, // 0 for ephemeral
    pub visibility: VisibilityMode,
    pub trusted_fingerprints: HashSet<String>,
    pub auto_accept_trusted: bool,
    pub auto_accept_qr: bool,
    pub receive_rules: ReceiveRules,
    /// How this device introduces itself to others.
    pub device_type: DeviceType,
    /// The host app browses and advertises itself (see `MdnsService::external_found`).
    pub external_discovery: bool,
}

impl Default for ManagerConfig {
    fn default() -> Self {
        let fallback_name = if cfg!(target_os = "macos") {
            "Mac"
        } else if cfg!(target_os = "windows") {
            "PC"
        } else if cfg!(target_os = "ios") {
            "iPhone"
        } else {
            "Computer"
        };
        let host = hostname::get()
            .ok()
            .and_then(|h| h.into_string().ok())
            .unwrap_or_else(|| fallback_name.to_string());
        let short_name = host.split('.').next().unwrap_or(fallback_name).to_string();
        let download_dir = dirs::download_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join("Downloads")))
            .unwrap_or_else(std::env::temp_dir)
            .join("QuickShare+");
        Self {
            device_name: short_name,
            download_dir,
            listen_port: 0,
            visibility: VisibilityMode::Everyone,
            trusted_fingerprints: HashSet::new(),
            auto_accept_trusted: true,
            auto_accept_qr: true,
            receive_rules: ReceiveRules::default(),
            device_type: if cfg!(target_os = "ios") {
                DeviceType::Phone
            } else {
                DeviceType::Laptop
            },
            external_discovery: cfg!(target_os = "ios"),
        }
    }
}

struct MutableState {
    config: ManagerConfig,
    send_qr: Option<Arc<QuickShareQrSender>>,
    receive_qr: Option<QuickShareQrCode>,
}

pub struct QuickShareManager {
    endpoint_id: [u8; 4],
    listen_port: u16,
    mdns: Arc<MdnsService>,
    state: Arc<RwLock<MutableState>>,
    event_tx: broadcast::Sender<QspEvent>,
    consent_registry: Arc<Mutex<HashMap<String, InboundConsentHandle>>>,
    outbound_cancels: Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>,
    accept_task: tokio::task::JoinHandle<()>,
    /// Serializes read-state + advertise/stop so concurrent callers cannot interleave.
    adv_lock: std::sync::Mutex<()>,
}

impl QuickShareManager {
    pub async fn start(config: ManagerConfig) -> Result<Self> {
        let _ = std::fs::create_dir_all(&config.download_dir);
        cleanup_abandoned_partials(&config.download_dir);

        let bind_addr: SocketAddr = ([0, 0, 0, 0], config.listen_port).into();
        let listener = TcpListener::bind(bind_addr).await?;
        let listen_port = listener.local_addr()?.port();

        let endpoint_id = generate_endpoint_id();
        let (event_tx, _) = broadcast::channel(256);
        let mdns = Arc::new(MdnsService::start(
            endpoint_id,
            config.device_type,
            config.external_discovery,
            event_tx.clone(),
        )?);

        if config.visibility != VisibilityMode::Paused {
            mdns.advertise(&endpoint_id, &config.device_name, listen_port, None)?;
        }

        let state = Arc::new(RwLock::new(MutableState {
            config,
            send_qr: None,
            receive_qr: None,
        }));
        let consent_registry = Arc::new(Mutex::new(HashMap::new()));
        let outbound_cancels = Arc::new(Mutex::new(HashMap::new()));

        let state_clone = Arc::clone(&state);
        let event_clone = event_tx.clone();
        let consent_clone = Arc::clone(&consent_registry);
        let sem = Arc::new(Semaphore::new(MAX_ACTIVE_INBOUND));

        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, peer_addr)) => {
                        let Ok(permit) = sem.clone().try_acquire_owned() else {
                            warn!("Max concurrent inbound sessions reached; dropping {peer_addr}");
                            drop(stream);
                            continue;
                        };
                        let inbound_cfg = {
                            let g = state_clone.read().unwrap();
                            InboundConfig {
                                download_dir: g.config.download_dir.clone(),
                                visibility: g.config.visibility,
                                trusted_fingerprints: g.config.trusted_fingerprints.clone(),
                                auto_accept_trusted: g.config.auto_accept_trusted,
                                auto_accept_qr: g.config.auto_accept_qr,
                                active_qr: g.receive_qr.clone(),
                                receive_rules: g.config.receive_rules,
                            }
                        };
                        if inbound_cfg.visibility == VisibilityMode::Paused {
                            drop(stream);
                            drop(permit);
                            continue;
                        }
                        let ev = event_clone.clone();
                        let cr = Arc::clone(&consent_clone);
                        tokio::spawn(async move {
                            let _permit = permit;
                            if let Err(e) =
                                run_inbound_session(stream, peer_addr, inbound_cfg, ev, cr).await
                            {
                                info!("Inbound session from {peer_addr} ended: {e}");
                            }
                        });
                    }
                    Err(e) => {
                        error!("TCP accept error: {e}");
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                    }
                }
            }
        });

        Ok(Self {
            endpoint_id,
            listen_port,
            mdns,
            state,
            event_tx,
            consent_registry,
            outbound_cancels,
            accept_task,
            adv_lock: std::sync::Mutex::new(()),
        })
    }

    pub fn listen_port(&self) -> u16 {
        self.listen_port
    }

    pub fn endpoint_id_str(&self) -> String {
        String::from_utf8_lossy(&self.endpoint_id).into_owned()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<QspEvent> {
        self.event_tx.subscribe()
    }

    pub fn discovered_devices(&self) -> Vec<RemoteDeviceInfo> {
        self.mdns.peers()
    }

    /// With `external_discovery`: what the host app should publish right now.
    pub fn advertisement(&self) -> Option<Advertisement> {
        self.mdns.advertisement()
    }

    /// With `external_discovery`: a device the host app found.
    pub fn external_device_found(
        &self,
        instance_name: &str,
        txt_n: Option<&str>,
        addresses: Vec<SocketAddr>,
    ) {
        self.mdns.external_found(instance_name, txt_n, addresses);
    }

    /// With `external_discovery`: a device the host app no longer sees.
    pub fn external_device_lost(&self, instance_name: &str) {
        self.mdns.external_lost(instance_name);
    }

    /// A nearby device, or one that dropped out of discovery only moments ago.
    pub fn find_device(&self, id: &str) -> Option<RemoteDeviceInfo> {
        self.mdns.get_peer(id)
    }

    /// Ids of the outgoing transfers that are still running.
    pub async fn active_outbound(&self) -> HashSet<String> {
        self.outbound_cancels.lock().await.keys().cloned().collect()
    }

    pub fn config(&self) -> ManagerConfig {
        self.state.read().unwrap().config.clone()
    }

    pub fn set_device_name(&self, name: String) -> Result<()> {
        {
            let mut g = self.state.write().unwrap();
            g.config.device_name = name;
        }
        self.refresh_advertising()
    }

    pub fn set_download_dir(&self, dir: PathBuf) -> Result<()> {
        std::fs::create_dir_all(&dir)?;
        let changed = {
            let mut g = self.state.write().unwrap();
            let changed = g.config.download_dir != dir;
            g.config.download_dir = dir.clone();
            changed
        };
        // Only sweep a newly selected folder, and off the caller's thread. Re-selecting the
        // current folder must never delete in-flight .part files.
        if changed {
            std::thread::spawn(move || cleanup_abandoned_partials(&dir));
        }
        Ok(())
    }

    pub fn set_visibility(&self, visibility: VisibilityMode) -> Result<()> {
        {
            let mut g = self.state.write().unwrap();
            g.config.visibility = visibility;
        }
        self.refresh_advertising()
    }

    pub fn set_trust_policy(
        &self,
        trusted_fingerprints: HashSet<String>,
        auto_accept_trusted: bool,
        auto_accept_qr: bool,
    ) {
        let mut g = self.state.write().unwrap();
        g.config.trusted_fingerprints = trusted_fingerprints;
        g.config.auto_accept_trusted = auto_accept_trusted;
        g.config.auto_accept_qr = auto_accept_qr;
    }

    pub fn set_receive_rules(&self, rules: ReceiveRules) {
        self.state.write().unwrap().config.receive_rules = rules;
    }

    pub fn refresh_advertising(&self) -> Result<()> {
        let _adv_guard = self.adv_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (vis, name, qr_token) = {
            let g = self.state.read().unwrap();
            (
                g.config.visibility,
                g.config.device_name.clone(),
                g.receive_qr.as_ref().map(|q| q.advertising_token.clone()),
            )
        };
        if vis == VisibilityMode::Paused {
            self.mdns.stop_advertising();
        } else {
            self.mdns
                .advertise(&self.endpoint_id, &name, self.listen_port, qr_token)?;
        }
        let _ = self.event_tx.send(QspEvent::StatusChanged {
            visibility: vis,
            mdns_active: self.mdns.is_advertising(),
            listen_port: self.listen_port,
        });
        Ok(())
    }

    pub fn generate_send_qr(&self) -> SendQrSession {
        let sender = Arc::new(QuickShareQrSender::generate());
        let session = SendQrSession {
            qr_url: sender.qr_url.clone(),
            advertising_token_hex: sender.advertising_token_hex(),
        };
        self.mdns.set_qr_sender(Some(Arc::clone(&sender)));
        self.state.write().unwrap().send_qr = Some(sender);
        session
    }

    pub fn clear_send_qr(&self) {
        self.mdns.set_qr_sender(None);
        self.state.write().unwrap().send_qr = None;
    }

    pub fn pair_receive_qr(&self, url: &str) -> Result<QrPairingResult> {
        let code = QuickShareQrCode::parse(url)?;
        let res = QrPairingResult {
            url: code.raw_url.clone(),
            advertising_token_hex: crate::crypto::hex_encode(&code.advertising_token),
            peer_fingerprint: code.peer_fingerprint.clone(),
        };
        {
            let mut g = self.state.write().unwrap();
            g.receive_qr = Some(code);
        }
        self.refresh_advertising()?;
        Ok(res)
    }

    pub fn clear_receive_qr(&self) -> Result<()> {
        self.state.write().unwrap().receive_qr = None;
        self.refresh_advertising()
    }

    pub async fn respond_consent(&self, transfer_id: &str, accepted: bool) -> Result<()> {
        // The transfer may already have ended (sender canceled, consent timed out); that is
        // not an error for the user.
        match self.consent_registry.lock().await.remove(transfer_id) {
            Some(handle) => {
                let _ = handle.tx.send(accepted);
            }
            None => info!("respond_consent: transfer {transfer_id} is already gone"),
        }
        Ok(())
    }

    /// The caller picks `transfer_id`, so it can note what is being sent before the first event
    /// about this transfer (a send can fail right after it starts).
    pub async fn send_files(
        &self,
        transfer_id: String,
        device_id: &str,
        paths: Vec<PathBuf>,
    ) -> Result<()> {
        let target = self
            .mdns
            .get_peer(device_id)
            .ok_or_else(|| {
                warn!("send_files: peer {device_id} not in discovery cache (or grace period expired)");
                QspError::DeviceUnavailable
            })?;
        self.start_files(transfer_id, target, paths).await
    }

    pub async fn send_files_to_device(
        &self,
        target: RemoteDeviceInfo,
        paths: Vec<PathBuf>,
    ) -> Result<String> {
        let transfer_id = Uuid::new_v4().to_string();
        self.start_files(transfer_id.clone(), target, paths).await?;
        Ok(transfer_id)
    }

    async fn start_files(
        &self,
        transfer_id: String,
        target: RemoteDeviceInfo,
        paths: Vec<PathBuf>,
    ) -> Result<()> {
        let summary = tokio::task::spawn_blocking(move || expand_selection(&paths))
            .await
            .map_err(|e| QspError::Invalid(format!("Could not read the selected files: {e}")))??;
        self.spawn_outbound(transfer_id, target, OutboundPayload::Files(summary.files))
            .await;
        Ok(())
    }

    /// See `send_files` for `transfer_id`.
    pub async fn send_text(
        &self,
        transfer_id: String,
        device_id: &str,
        content: String,
        kind: TextKind,
    ) -> Result<()> {
        let target = self
            .mdns
            .get_peer(device_id)
            .ok_or_else(|| {
                warn!("send_text: peer {device_id} not in discovery cache (or grace period expired)");
                QspError::DeviceUnavailable
            })?;
        self.start_text(transfer_id, target, content, kind).await
    }

    pub async fn send_text_to_device(
        &self,
        target: RemoteDeviceInfo,
        content: String,
        kind: TextKind,
    ) -> Result<String> {
        let transfer_id = Uuid::new_v4().to_string();
        self.start_text(transfer_id.clone(), target, content, kind)
            .await?;
        Ok(transfer_id)
    }

    async fn start_text(
        &self,
        transfer_id: String,
        target: RemoteDeviceInfo,
        content: String,
        kind: TextKind,
    ) -> Result<()> {
        if content.is_empty() {
            return Err(QspError::Invalid("There is no text to send.".into()));
        }
        let title = if kind == TextKind::Url {
            url::Url::parse(&content)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_else(|| "Link".to_string())
        } else {
            "Shared text".to_string()
        };
        self.spawn_outbound(
            transfer_id,
            target,
            OutboundPayload::Text {
                content,
                kind,
                title,
            },
        )
        .await;
        Ok(())
    }

    async fn spawn_outbound(
        &self,
        transfer_id: String,
        target: RemoteDeviceInfo,
        payload: OutboundPayload,
    ) {
        let (device_name, device_type, qr_sender) = {
            let g = self.state.read().unwrap();
            (
                g.config.device_name.clone(),
                g.config.device_type,
                g.send_qr.clone(),
            )
        };
        let endpoint_id = self.endpoint_id_str();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.outbound_cancels
            .lock()
            .await
            .insert(transfer_id.clone(), cancel_tx);

        let cancels = Arc::clone(&self.outbound_cancels);
        let tid = transfer_id;
        let ev = self.event_tx.clone();
        tokio::spawn(async move {
            let res = run_outbound_session(
                tid.clone(),
                device_name,
                device_type,
                endpoint_id,
                target,
                payload,
                qr_sender,
                ev,
                cancel_rx,
            )
            .await;
            cancels.lock().await.remove(&tid);
            if let Err(e) = res {
                info!("Outbound session {tid} ended: {e}");
            }
        });
    }

    pub async fn cancel_outbound(&self, transfer_id: &str) -> Result<()> {
        if let Some(tx) = self.outbound_cancels.lock().await.remove(transfer_id) {
            let _ = tx.send(());
        }
        Ok(())
    }

    pub fn run_connection_doctor(&self) -> DoctorReport {
        let cfg = self.config();
        let mdns_active = self.mdns.is_advertising();
        let local_ips: Vec<String> = local_ip_address::list_afinet_netifas()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, ip)| !ip.is_loopback())
            .map(|(iface, ip)| format!("{iface}: {ip}"))
            .collect();
        let free_disk_bytes = available_disk_bytes(&cfg.download_dir);
        let dir_writable = std::fs::create_dir_all(&cfg.download_dir).is_ok();
        let adb_path = find_adb_binary().map(|p| p.display().to_string());

        let mut checks = Vec::new();
        checks.push(DoctorCheck {
            id: "network".into(),
            label: "Local Network Interfaces".into(),
            status: if local_ips.is_empty() { "error" } else { "ok" }.into(),
            detail: if local_ips.is_empty() {
                "No non-loopback network interface detected. Connect to Wi-Fi or Ethernet.".into()
            } else {
                format!("{} active interface(s) ready", local_ips.len())
            },
        });
        checks.push(DoctorCheck {
            id: "tcp".into(),
            label: "Quick Share TCP Listener".into(),
            status: if self.listen_port > 0 { "ok" } else { "error" }.into(),
            detail: format!("Listening on 0.0.0.0:{}", self.listen_port),
        });
        checks.push(DoctorCheck {
            id: "mdns".into(),
            label: "mDNS Service Discovery".into(),
            status: match cfg.visibility {
                VisibilityMode::Paused => "warn",
                _ if mdns_active => "ok",
                _ => "error",
            }
            .into(),
            detail: if cfg.visibility == VisibilityMode::Paused {
                "Receiving is paused; mDNS advertisement is off.".into()
            } else if mdns_active {
                format!("Advertising _FC9F5ED42C8A._tcp.local. as '{}'", cfg.device_name)
            } else {
                "mDNS advertisement inactive.".into()
            },
        });
        checks.push(DoctorCheck {
            id: "storage".into(),
            label: "Download Folder & Disk Space".into(),
            status: if dir_writable { "ok" } else { "error" }.into(),
            detail: match free_disk_bytes {
                Some(b) => format!(
                    "{} ({:.2} GB free)",
                    cfg.download_dir.display(),
                    b as f64 / 1_073_741_824.0
                ),
                None => cfg.download_dir.display().to_string(),
            },
        });
        checks.push(DoctorCheck {
            id: "usb".into(),
            label: "Android USB / ADB Bridge".into(),
            status: if adb_path.is_some() { "ok" } else { "warn" }.into(),
            detail: adb_path
                .clone()
                .map(|p| format!("ADB ready at {p}"))
                .unwrap_or_else(|| {
                    #[cfg(target_os = "windows")]
                    {
                        "ADB not installed (MTP USB hardware detection still active; run `winget install Google.PlatformTools` for full high-speed USB browsing).".into()
                    }
                    #[cfg(not(target_os = "windows"))]
                    {
                        "ADB not installed (MTP USB hardware detection still active; install android-platform-tools for full high-speed USB browsing).".into()
                    }
                }),
        });

        DoctorReport {
            checked_at: Utc::now().to_rfc3339(),
            device_name: cfg.device_name,
            endpoint_id: self.endpoint_id_str(),
            listen_port: self.listen_port,
            visibility: cfg.visibility,
            mdns_active,
            local_ips,
            download_dir: cfg.download_dir,
            free_disk_bytes,
            adb_available: adb_path.is_some(),
            adb_path,
            checks,
        }
    }

    /// Tell nearby devices we are gone, without stopping anything: `refresh_advertising` undoes it.
    pub fn stop_advertising(&self) {
        let _adv_guard = self.adv_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.mdns.stop_advertising();
    }

    pub fn shutdown(&self) {
        self.accept_task.abort();
        self.mdns.shutdown();
    }
}
