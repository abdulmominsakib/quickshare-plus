use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

use chrono::Utc;
use qsp_core::usb::{UsbMediaItem, UsbTransferResult};
use qsp_core::{
    CompletedTransfer, DeviceType, ManagerConfig, QuickShareManager, ReceiveRules, RemoteDeviceInfo, TextKind,
    TransferDirection, TrustedDevice, VisibilityMode,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoCopyMode {
    TrustedOnly,
    Always,
    Off,
}

fn default_auto_copy_mode() -> AutoCopyMode {
    AutoCopyMode::TrustedOnly
}

fn default_resume_visibility() -> VisibilityMode {
    VisibilityMode::Everyone
}

fn default_true() -> bool {
    true
}

/// Poison-tolerant lock helpers: a panic elsewhere must not take down every later command.
pub trait RwLockExt<T> {
    fn read_safe(&self) -> RwLockReadGuard<'_, T>;
    fn write_safe(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T> RwLockExt<T> for RwLock<T> {
    fn read_safe(&self) -> RwLockReadGuard<'_, T> {
        self.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write_safe(&self) -> RwLockWriteGuard<'_, T> {
        self.write().unwrap_or_else(|e| e.into_inner())
    }
}

pub trait MutexExt<T> {
    fn lock_safe(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    fn lock_safe(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum TransferFlow {
    #[default]
    Sending,
    Receiving,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrayActivityState {
    Idle,
    Paused,
    Discovering {
        label: String,
    },
    PendingIncoming {
        count: usize,
    },
    Transferring {
        percent: u8,
        label: String,
        #[serde(default)]
        direction: TransferFlow,
    },
    UsbBusy {
        label: String,
    },
    Flash {
        label: String,
        #[serde(default = "default_true")]
        ok: bool,
    },
}

#[derive(Debug, Clone)]
pub struct FlashInfo {
    pub gen: u64,
    pub ok: bool,
    pub label: String,
}

/// Source of truth for everything that drives the menu bar icon. The visible
/// `TrayActivityState` is always derived from this (see `AppState::recompute_tray`).
#[derive(Debug, Default)]
pub struct Activity {
    pub pending: HashSet<String>,
    pub active: HashMap<String, (TransferFlow, u8)>,
    pub last_active: Option<String>,
    pub busy: Option<TrayActivityState>,
    pub flash: Option<FlashInfo>,
    pub flash_gen: u64,
}

/// Counts a running USB copy for as long as it lives, however the copy ends.
pub struct UsbTransferGuard<'a>(&'a AtomicUsize);

impl<'a> UsbTransferGuard<'a> {
    pub fn start(running: &'a AtomicUsize) -> Self {
        running.fetch_add(1, Ordering::SeqCst);
        Self(running)
    }
}

impl Drop for UsbTransferGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Physical-pixel rectangle of the tray icon, remembered from the last tray event.
#[derive(Debug, Clone, Copy)]
pub struct TrayRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub device_name: String,
    pub download_dir: PathBuf,
    pub visibility: VisibilityMode,
    /// Mode that "Resume" returns to after a pause (never `Paused`).
    #[serde(default = "default_resume_visibility")]
    pub resume_visibility: VisibilityMode,
    pub auto_accept_trusted: bool,
    pub auto_accept_qr: bool,
    pub notifications_enabled: bool,
    pub appearance: AppearanceMode,
    pub favorite_device_ids: Vec<String>,
    #[serde(default = "default_auto_copy_mode")]
    pub auto_copy_clipboard: AutoCopyMode,
    #[serde(default = "default_true")]
    pub skip_sensitive_clipboard: bool,
    #[serde(default = "default_true")]
    pub clipboard_shortcut_enabled: bool,
    #[serde(default)]
    pub last_text_target_id: Option<String>,
    #[serde(default = "default_true")]
    pub sound_enabled: bool,
    #[serde(default)]
    pub show_in_dock: bool,
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
    /// Sort received files into Photos, Videos, Audio and Documents.
    #[serde(default)]
    pub sort_by_type: bool,
    /// Save files from each trusted device in a folder with its name.
    #[serde(default)]
    pub trusted_device_folders: bool,
}

impl AppSettings {
    pub fn receive_rules(&self) -> ReceiveRules {
        ReceiveRules {
            sort_by_type: self.sort_by_type,
            trusted_device_folders: self.trusted_device_folders,
        }
    }

    /// Change visibility, remembering the mode to return to when resuming from a pause.
    pub fn set_visibility(&mut self, next: VisibilityMode) {
        if next != VisibilityMode::Paused {
            self.resume_visibility = next;
        } else if self.visibility != VisibilityMode::Paused {
            self.resume_visibility = self.visibility;
        }
        self.visibility = next;
    }

    /// Apply a full settings object sent by a window. Visibility and the last text target are
    /// owned by the backend and change outside that window, so its copy may be stale.
    pub fn merge_from_ui(&self, mut incoming: AppSettings) -> AppSettings {
        incoming.visibility = self.visibility;
        incoming.resume_visibility = self.resume_visibility;
        incoming.last_text_target_id = self.last_text_target_id.clone();
        incoming
    }
}

impl Default for AppSettings {
    fn default() -> Self {
        let def = ManagerConfig::default();
        Self {
            device_name: def.device_name,
            download_dir: def.download_dir,
            visibility: def.visibility,
            resume_visibility: default_resume_visibility(),
            auto_accept_trusted: true,
            auto_accept_qr: true,
            notifications_enabled: true,
            appearance: AppearanceMode::System,
            favorite_device_ids: Vec::new(),
            auto_copy_clipboard: AutoCopyMode::TrustedOnly,
            skip_sensitive_clipboard: true,
            clipboard_shortcut_enabled: true,
            last_text_target_id: None,
            sound_enabled: true,
            show_in_dock: false,
            auto_check_updates: true,
            sort_by_type: false,
            trusted_device_folders: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub direction: String, // "inbound" | "outbound" | "usb"
    pub device_name: String,
    pub device_type: DeviceType,
    pub file_names: Vec<String>,
    pub saved_paths: Vec<PathBuf>,
    pub text_content: Option<String>,
    pub text_kind: Option<TextKind>,
    #[serde(default)]
    pub auto_copied: bool,
    pub total_bytes: u64,
    pub average_bps: u64,
    pub duration_ms: u64,
    pub peer_fingerprint: Option<String>,
    pub timestamp: String,
    /// Why a send failed. `None` means it completed.
    #[serde(default)]
    pub error: Option<String>,
    /// What the user picked to send (files and folders), so it can be sent again as it was.
    #[serde(default)]
    pub source_paths: Vec<PathBuf>,
    /// The device's id at the time. Android changes it now and then, see `find_resend_target`.
    #[serde(default)]
    pub device_id: Option<String>,
}

/// Which photos were imported from each phone, by serial number.
pub type UsbImports = HashMap<String, HashSet<String>>;

/// Identifies one version of a photo: an edited photo has another size or date, so it counts
/// as new again.
pub fn usb_import_key(item: &UsbMediaItem) -> String {
    format!("{}|{}|{}", item.path, item.size, item.modified)
}

/// What an outgoing transfer is sending and to whom, kept until it ends.
#[derive(Debug, Clone)]
pub struct OutboundRecord {
    pub device: RemoteDeviceInfo,
    pub source_paths: Vec<PathBuf>,
    pub text: Option<(String, TextKind)>,
    /// The history entry this transfer sends again.
    pub resend_of: Option<String>,
}

impl HistoryEntry {
    pub fn usb(
        serial: &str,
        device_name: String,
        saved_paths: Vec<PathBuf>,
        res: &UsbTransferResult,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            direction: "usb".into(),
            device_name,
            device_type: DeviceType::Phone,
            file_names: saved_paths
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect(),
            saved_paths,
            text_content: None,
            text_kind: None,
            auto_copied: false,
            total_bytes: res.total_bytes,
            average_bps: res.average_bps,
            duration_ms: res.duration_ms,
            peer_fingerprint: Some(format!("usb:{serial}")),
            timestamp: Utc::now().to_rfc3339(),
            error: None,
            source_paths: Vec::new(),
            device_id: None,
        }
    }

    pub fn failed_send(id: String, record: OutboundRecord, error: String) -> Self {
        let (text_content, text_kind) = record.text.unzip();
        Self {
            id,
            direction: "outbound".into(),
            device_name: record.device.name,
            device_type: record.device.device_type,
            file_names: record
                .source_paths
                .iter()
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect(),
            saved_paths: Vec::new(),
            text_content,
            text_kind,
            auto_copied: false,
            total_bytes: 0,
            average_bps: 0,
            duration_ms: 0,
            peer_fingerprint: record.device.fingerprint,
            timestamp: Utc::now().to_rfc3339(),
            error: Some(error),
            source_paths: record.source_paths,
            device_id: Some(record.device.id),
        }
    }

    /// Entries from before `source_paths` existed only know the individual files.
    pub fn resend_paths(&self) -> &[PathBuf] {
        if self.source_paths.is_empty() {
            &self.saved_paths
        } else {
            &self.source_paths
        }
    }
}

/// The nearby device a history entry was sent to. Device ids change when the phone restarts
/// Quick Share, so fall back to the name, but only if exactly one device goes by it.
pub fn find_resend_target<'a>(
    entry: &HistoryEntry,
    peers: &'a [RemoteDeviceInfo],
) -> Option<&'a RemoteDeviceInfo> {
    if let Some(peer) = peers.iter().find(|p| Some(&p.id) == entry.device_id.as_ref()) {
        return Some(peer);
    }
    let mut same = peers
        .iter()
        .filter(|p| p.name == entry.device_name && p.device_type == entry.device_type);
    match (same.next(), same.next()) {
        (Some(peer), None) => Some(peer),
        _ => None,
    }
}

impl From<&CompletedTransfer> for HistoryEntry {
    fn from(c: &CompletedTransfer) -> Self {
        let file_names = c
            .saved_paths
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        Self {
            id: c.transfer_id.clone(),
            direction: match c.direction {
                TransferDirection::Inbound => "inbound".into(),
                TransferDirection::Outbound => "outbound".into(),
            },
            device_name: c.device_name.clone(),
            device_type: c.device_type,
            file_names,
            saved_paths: c.saved_paths.clone(),
            text_content: c.text_content.clone(),
            text_kind: c.text_kind,
            auto_copied: c.auto_copied,
            total_bytes: c.total_bytes,
            average_bps: c.average_bps,
            duration_ms: c.duration_ms,
            peer_fingerprint: Some(c.peer_fingerprint.clone()),
            timestamp: Utc::now().to_rfc3339(),
            error: None,
            source_paths: Vec::new(),
            device_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ShareHandoff {
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateSnapshot {
    pub settings: AppSettings,
    pub listen_port: u16,
    pub endpoint_id: String,
    pub trusted_devices: Vec<TrustedDevice>,
    pub history: Vec<HistoryEntry>,
    #[serde(default)]
    pub platform: String,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub manager: QuickShareManager,
    pub settings: RwLock<AppSettings>,
    pub trusted_devices: RwLock<Vec<TrustedDevice>>,
    pub history: RwLock<Vec<HistoryEntry>>,
    /// Derived, published tray state (read by the tray animation task).
    pub tray_state: RwLock<TrayActivityState>,
    pub activity: Mutex<Activity>,
    pub tray_notify: tokio::sync::Notify,
    pub suppress_popover_blur: AtomicBool,
    /// The popover was popped open by an incoming request and the user has not touched it yet.
    pub popover_passive: AtomicBool,
    /// Epoch millis of the last time the popover was hidden because it lost focus.
    pub last_blur_hide_ms: AtomicU64,
    pub tray_rect: Mutex<Option<TrayRect>>,
    /// Outbound transfers started via the quick-clipboard flow (for the "copied" sound).
    pub quick_clip_ids: Mutex<HashSet<String>>,
    /// Running outgoing transfers by id.
    pub outbound: Mutex<HashMap<String, OutboundRecord>>,
    /// Photos already imported over USB. Kept apart from the history, which can be cleared.
    pub usb_imports: Mutex<UsbImports>,
    pub usb_importing: AtomicBool,
    /// Running USB copies in either direction, see `UsbTransferGuard`.
    pub usb_transfers: AtomicUsize,
    pub usb_import_cancel: AtomicBool,
    /// Pending payload from the macOS Share Extension (drained on cold start or event).
    pub pending_share: Mutex<Option<ShareHandoff>>,
    /// Currently displayed AirDrop-style completion banner.
    pub active_banner: Mutex<Option<crate::banner::CompletionBanner>>,
    /// Monotonic generation counter to guard fade-out hide timers against re-show races.
    pub banner_gen: AtomicU64,
    persist_lock: Mutex<()>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        data_dir: PathBuf,
        manager: QuickShareManager,
        settings: AppSettings,
        trusted: Vec<TrustedDevice>,
        history: Vec<HistoryEntry>,
    ) -> Self {
        let initial = if settings.visibility == VisibilityMode::Paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        };
        let usb_imports = read_json(&data_dir.join("usb_imports.json")).unwrap_or_default();
        Self {
            data_dir,
            manager,
            settings: RwLock::new(settings),
            trusted_devices: RwLock::new(trusted),
            history: RwLock::new(history),
            tray_state: RwLock::new(initial),
            activity: Mutex::new(Activity::default()),
            tray_notify: tokio::sync::Notify::new(),
            suppress_popover_blur: AtomicBool::new(false),
            popover_passive: AtomicBool::new(false),
            last_blur_hide_ms: AtomicU64::new(0),
            tray_rect: Mutex::new(None),
            quick_clip_ids: Mutex::new(HashSet::new()),
            outbound: Mutex::new(HashMap::new()),
            usb_imports: Mutex::new(usb_imports),
            usb_importing: AtomicBool::new(false),
            usb_transfers: AtomicUsize::new(0),
            usb_import_cancel: AtomicBool::new(false),
            pending_share: Mutex::new(None),
            active_banner: Mutex::new(None),
            banner_gen: AtomicU64::new(0),
            persist_lock: Mutex::new(()),
        }
    }

    pub fn load_persisted(data_dir: &std::path::Path) -> (AppSettings, Vec<TrustedDevice>, Vec<HistoryEntry>) {
        let _ = std::fs::create_dir_all(data_dir);
        let settings = read_json::<AppSettings>(&data_dir.join("settings.json")).unwrap_or_default();
        let raw_trusted =
            read_json::<Vec<TrustedDevice>>(&data_dir.join("trusted_devices.json")).unwrap_or_default();
        let (trusted, changed) = migrate_legacy_trusted(raw_trusted);
        if changed {
            if let Err(e) = write_json(&data_dir.join("trusted_devices.json"), &trusted) {
                tracing::warn!("Failed to persist migrated trusted devices: {e}");
            }
        }
        let history = read_json::<Vec<HistoryEntry>>(&data_dir.join("history.json")).unwrap_or_default();
        (settings, trusted, history)
    }

    pub fn save_usb_imports(&self) {
        let _g = self.persist_lock.lock_safe();
        let imports = self.usb_imports.lock_safe().clone();
        if let Err(e) = write_json(&self.data_dir.join("usb_imports.json"), &imports) {
            tracing::warn!("Failed to save the list of imported photos: {e}");
        }
    }

    pub fn save_settings(&self) {
        // Snapshot inside the persist lock, or a slower save could write back older settings.
        let _g = self.persist_lock.lock_safe();
        let s = self.settings.read_safe().clone();
        if let Err(e) = write_json(&self.data_dir.join("settings.json"), &s) {
            tracing::warn!("Failed to save settings: {e}");
        }
    }

    pub fn save_trusted(&self) {
        let _g = self.persist_lock.lock_safe();
        let t = self.trusted_devices.read_safe().clone();
        if let Err(e) = write_json(&self.data_dir.join("trusted_devices.json"), &t) {
            tracing::warn!("Failed to save trusted devices: {e}");
        }
    }

    pub fn save_history(&self) {
        // Snapshot inside the persist lock so concurrent saves always end with the newest data.
        let _g = self.persist_lock.lock_safe();
        let h = self.history.read_safe().clone();
        if let Err(e) = write_json(&self.data_dir.join("history.json"), &h) {
            tracing::warn!("Failed to save history: {e}");
        }
    }

    /// Insert into the in-memory history only (caller persists, e.g. off the event task).
    pub fn push_history_mem(&self, entry: HistoryEntry) {
        let mut h = self.history.write_safe();
        h.insert(0, entry);
        if h.len() > 500 {
            h.truncate(500);
        }
    }

    /// Record how a send ended. Sending a failed entry again replaces it, so one file that took
    /// three attempts does not leave three rows behind.
    pub fn push_send_history_mem(&self, entry: HistoryEntry, resend_of: Option<&str>) {
        if let Some(old) = resend_of {
            self.history
                .write_safe()
                .retain(|h| h.id != old || h.error.is_none());
        }
        self.push_history_mem(entry);
    }

    pub fn push_history(&self, entry: HistoryEntry) {
        self.push_history_mem(entry);
        self.save_history();
    }

    pub fn is_paused(&self) -> bool {
        self.settings.read_safe().visibility == VisibilityMode::Paused
    }

    pub fn sound_enabled(&self) -> bool {
        self.settings.read_safe().sound_enabled
    }

    pub fn has_pending_incoming(&self) -> bool {
        !self.activity.lock_safe().pending.is_empty()
    }

    /// Mutate the activity model and republish the derived tray state.
    pub fn update_activity<R>(&self, f: impl FnOnce(&mut Activity) -> R) -> R {
        let paused = self.is_paused();
        let mut a = self.activity.lock_safe();
        let r = f(&mut a);
        let next = derive_tray_state(&a, paused);
        drop(a);
        let changed = {
            let mut cur = self.tray_state.write_safe();
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        };
        if changed {
            self.tray_notify.notify_one();
        }
        r
    }

    pub fn recompute_tray(&self) {
        self.update_activity(|_| ());
    }

    /// Legacy "set the tray state" entry point used by commands. `Idle`/`Paused` clear any
    /// transient busy label (they never clobber pending or active transfers); `Discovering`
    /// and `UsbBusy` set a transient busy label. Other variants are derived, so ignored.
    pub fn set_tray_state(&self, next: TrayActivityState) {
        self.update_activity(|a| match next {
            TrayActivityState::Idle | TrayActivityState::Paused => a.busy = None,
            TrayActivityState::Discovering { .. } | TrayActivityState::UsbBusy { .. } => {
                a.busy = Some(next)
            }
            _ => {}
        });
    }

    /// Clear the USB label in the tray once no USB copy is running any more.
    pub fn end_usb_activity(&self) {
        if self.usb_transfers.load(Ordering::SeqCst) == 0 {
            self.set_tray_state(TrayActivityState::Idle);
        }
    }

    /// Whether closing the app now would cut off a transfer. An outgoing one counts from the
    /// start, also while it is connecting or waiting for the other device to accept.
    pub fn transfer_running(&self) -> bool {
        let incoming_or_active = {
            let a = self.activity.lock_safe();
            !a.active.is_empty() || !a.pending.is_empty()
        };
        incoming_or_active
            || !self.outbound.lock_safe().is_empty()
            || self.usb_transfers.load(Ordering::SeqCst) > 0
    }

    pub fn sync_trust_to_manager(&self) {
        let fps: HashSet<String> = self
            .trusted_devices
            .read_safe()
            .iter()
            .map(|d| d.fingerprint.clone())
            .collect();
        let s = self.settings.read_safe();
        self.manager
            .set_trust_policy(fps, s.auto_accept_trusted, s.auto_accept_qr);
    }

    pub fn snapshot(&self) -> AppStateSnapshot {
        AppStateSnapshot {
            settings: self.settings.read_safe().clone(),
            listen_port: self.manager.listen_port(),
            endpoint_id: self.manager.endpoint_id_str(),
            trusted_devices: self.trusted_devices.read_safe().clone(),
            history: self.history.read_safe().clone(),
            platform: std::env::consts::OS.to_string(),
        }
    }
}

pub fn derive_tray_state(a: &Activity, paused: bool) -> TrayActivityState {
    if !a.pending.is_empty() {
        return TrayActivityState::PendingIncoming { count: a.pending.len() };
    }
    let current = a
        .last_active
        .as_ref()
        .and_then(|id| a.active.get(id))
        .or_else(|| a.active.values().next());
    if let Some(&(direction, percent)) = current {
        return TrayActivityState::Transferring {
            percent,
            label: format!("{percent}%"),
            direction,
        };
    }
    if let Some(busy) = &a.busy {
        return busy.clone();
    }
    if let Some(f) = &a.flash {
        return TrayActivityState::Flash {
            label: f.label.clone(),
            ok: f.ok,
        };
    }
    if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    }
}

/// Migrate legacy ephemeral `ecdh:` trusted entries to stable `dev:` fingerprints and deduplicate.
pub(crate) fn migrate_legacy_trusted(trusted: Vec<TrustedDevice>) -> (Vec<TrustedDevice>, bool) {
    let mut changed = false;
    let mut seen: HashSet<String> = HashSet::new();
    let mut migrated = Vec::with_capacity(trusted.len());

    for mut td in trusted {
        if td.fingerprint.starts_with("ecdh:") {
            changed = true;
            if let Some(stable_fp) = qsp_core::device_fingerprint(&td.name, td.device_type) {
                td.fingerprint = stable_fp;
            } else {
                continue;
            }
        }
        if seen.insert(td.fingerprint.clone()) {
            migrated.push(td);
        } else {
            changed = true;
        }
    }

    (migrated, changed)
}

fn read_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(v) => Some(v),
        Err(e) => {
            // Keep the unreadable file around instead of silently overwriting it later.
            tracing::warn!("{} is corrupt ({e}); backing it up", path.display());
            let _ = std::fs::rename(path, path.with_extension("json.corrupt"));
            None
        }
    }
}

/// Atomic write: temp file in the same directory, fsync, then rename over the target.
fn write_json<T: Serialize>(path: &std::path::Path, val: &T) -> std::io::Result<()> {
    use std::io::Write;
    let json = serde_json::to_vec_pretty(val)?;
    let tmp = path.with_extension("json.tmp");
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(&json)?;
        f.sync_all()?;
    }
    #[cfg(windows)]
    {
        for attempt in 0..4 {
            match std::fs::rename(&tmp, path) {
                Ok(()) => return Ok(()),
                Err(e)
                    if attempt < 3
                        && e.kind() == std::io::ErrorKind::PermissionDenied =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(e) => return Err(e),
            }
        }
        unreachable!()
    }
    #[cfg(not(windows))]
    {
        std::fs::rename(&tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_json_deserializes_with_clipboard_defaults() {
        let legacy = r#"{
            "deviceName": "My Mac",
            "downloadDir": "/tmp/qsp",
            "visibility": "everyone",
            "autoAcceptTrusted": true,
            "autoAcceptQr": true,
            "notificationsEnabled": true,
            "appearance": "system",
            "favoriteDeviceIds": ["dev1"]
        }"#;
        let parsed: AppSettings = serde_json::from_str(legacy).expect("legacy settings deserialize");
        assert_eq!(parsed.auto_copy_clipboard, AutoCopyMode::TrustedOnly);
        assert!(parsed.skip_sensitive_clipboard);
        assert!(parsed.clipboard_shortcut_enabled);
        assert_eq!(parsed.last_text_target_id, None);
        assert!(parsed.sound_enabled);
        assert!(!parsed.show_in_dock);
    }

    fn peer(id: &str, name: &str) -> RemoteDeviceInfo {
        RemoteDeviceInfo {
            id: id.into(),
            name: name.into(),
            device_type: DeviceType::Phone,
            addresses: Vec::new(),
            port: 0,
            qr_paired: false,
            fingerprint: None,
        }
    }

    #[test]
    fn history_from_1_7_loads_and_resends_its_files() {
        let old = r#"[{"id":"h1","direction":"outbound","deviceName":"Pixel","deviceType":"phone",
            "fileNames":["a.jpg"],"savedPaths":["/tmp/a.jpg"],"textContent":null,"textKind":null,
            "autoCopied":false,"totalBytes":5,"averageBps":5,"durationMs":1,
            "peerFingerprint":"dev:1","timestamp":"2026-12-22T10:00:00Z"}]"#;
        let entries: Vec<HistoryEntry> = serde_json::from_str(old).expect("1.7 history loads");
        assert_eq!(entries[0].error, None);
        assert_eq!(entries[0].resend_paths(), [PathBuf::from("/tmp/a.jpg")]);
    }

    #[test]
    fn resend_finds_the_same_phone_but_never_guesses() {
        let record = OutboundRecord {
            device: peer("OLD1", "Pixel"),
            source_paths: vec!["/tmp/Trip".into()],
            text: None,
            resend_of: None,
        };
        let entry = HistoryEntry::failed_send("t1".into(), record, "boom".into());
        assert_eq!(entry.file_names, ["Trip"]);
        let found = |peers: &[RemoteDeviceInfo]| {
            find_resend_target(&entry, peers).map(|p| p.id.clone())
        };

        assert_eq!(found(&[peer("X", "Pixel"), peer("OLD1", "Renamed")]).as_deref(), Some("OLD1"));
        assert_eq!(found(&[peer("NEW1", "Pixel"), peer("Y", "Tab")]).as_deref(), Some("NEW1"));
        assert_eq!(found(&[peer("A", "Pixel"), peer("B", "Pixel")]), None);
        assert_eq!(found(&[peer("Y", "Tab")]), None);
    }

    #[test]
    fn waiting_sends_and_usb_copies_count_as_running() {
        let dir = std::env::temp_dir().join(format!("qsp-state-{}", uuid::Uuid::new_v4()));
        let config = ManagerConfig {
            download_dir: dir.clone(),
            visibility: VisibilityMode::Paused,
            ..Default::default()
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _in_runtime = rt.enter();
        let manager = rt.block_on(QuickShareManager::start(config)).unwrap();
        let state =
            AppState::new(dir.clone(), manager, AppSettings::default(), Vec::new(), Vec::new());
        assert!(!state.transfer_running());

        // Sent, but the phone has not accepted yet: no progress event so far.
        let record = OutboundRecord {
            device: peer("A", "Pixel"),
            source_paths: Vec::new(),
            text: None,
            resend_of: None,
        };
        state.outbound.lock_safe().insert("t1".into(), record);
        assert!(state.transfer_running());
        state.outbound.lock_safe().clear();

        let label = TrayActivityState::UsbBusy { label: "USB Pull…".into() };
        let first = UsbTransferGuard::start(&state.usb_transfers);
        let second = UsbTransferGuard::start(&state.usb_transfers);
        state.set_tray_state(label.clone());
        drop(first);
        state.end_usb_activity();
        assert_eq!(*state.tray_state.read_safe(), label);
        // Whatever else resets the tray, the copy still counts.
        state.set_tray_state(TrayActivityState::Idle);
        assert!(state.transfer_running());
        drop(second);
        state.end_usb_activity();
        assert!(!state.transfer_running());

        state.manager.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stale_ui_settings_cannot_undo_a_pause() {
        let mut current = AppSettings::default();
        current.set_visibility(VisibilityMode::TrustedOnly);
        let stale_ui_copy = current.clone();
        current.set_visibility(VisibilityMode::Paused);
        assert_eq!(current.resume_visibility, VisibilityMode::TrustedOnly);

        // A window that still thinks we're in Trusted Only toggles an unrelated preference.
        let mut edited = stale_ui_copy;
        edited.sound_enabled = false;
        let merged = current.merge_from_ui(edited);
        assert_eq!(merged.visibility, VisibilityMode::Paused);
        assert!(!merged.sound_enabled);

        // Pausing twice keeps the mode to resume to.
        current.set_visibility(VisibilityMode::Paused);
        assert_eq!(current.resume_visibility, VisibilityMode::TrustedOnly);
    }

    #[test]
    fn legacy_ecdh_trusted_devices_migrate_and_deduplicate() {
        let input = vec![
            TrustedDevice {
                fingerprint: "ecdh:1111222233334444".into(),
                name: "Pixel 9 Pro".into(),
                device_type: DeviceType::Phone,
                added_at: "2026-01-01T00:00:00Z".into(),
            },
            TrustedDevice {
                fingerprint: "ecdh:5555666677778888".into(),
                name: "pixel 9 pro".into(),
                device_type: DeviceType::Phone,
                added_at: "2026-01-02T00:00:00Z".into(),
            },
            TrustedDevice {
                fingerprint: "qr:abcdef0123456789".into(),
                name: "Galaxy Tab S9".into(),
                device_type: DeviceType::Tablet,
                added_at: "2026-01-03T00:00:00Z".into(),
            },
            TrustedDevice {
                fingerprint: "ecdh:9999aaaabbbbcccc".into(),
                name: "Nearby Device".into(),
                device_type: DeviceType::Unknown,
                added_at: "2026-01-04T00:00:00Z".into(),
            },
        ];

        let (out, changed) = migrate_legacy_trusted(input);
        assert!(changed);
        assert_eq!(out.len(), 2);
        let expected_dev = qsp_core::device_fingerprint("Pixel 9 Pro", DeviceType::Phone).unwrap();
        assert_eq!(out[0].fingerprint, expected_dev);
        assert_eq!(out[1].fingerprint, "qr:abcdef0123456789");

        let (out2, changed2) = migrate_legacy_trusted(out.clone());
        assert!(!changed2);
        assert_eq!(out2.len(), 2);
    }
}
