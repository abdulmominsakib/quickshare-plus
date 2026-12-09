use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::RwLock;

use chrono::Utc;
use qsp_core::{
    CompletedTransfer, DeviceType, ManagerConfig, QuickShareManager, TextKind, TransferDirection,
    TrustedDevice, VisibilityMode,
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

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TrayActivityState {
    Idle,
    Paused,
    Discovering { label: String },
    PendingIncoming { count: usize },
    Transferring { percent: u8, label: String },
    UsbBusy { label: String },
    Flash { label: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub device_name: String,
    pub download_dir: PathBuf,
    pub visibility: VisibilityMode,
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
}

impl Default for AppSettings {
    fn default() -> Self {
        let def = ManagerConfig::default();
        Self {
            device_name: def.device_name,
            download_dir: def.download_dir,
            visibility: def.visibility,
            auto_accept_trusted: true,
            auto_accept_qr: true,
            notifications_enabled: true,
            appearance: AppearanceMode::System,
            favorite_device_ids: Vec::new(),
            auto_copy_clipboard: AutoCopyMode::TrustedOnly,
            skip_sensitive_clipboard: true,
            clipboard_shortcut_enabled: true,
            last_text_target_id: None,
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
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppStateSnapshot {
    pub settings: AppSettings,
    pub listen_port: u16,
    pub endpoint_id: String,
    pub trusted_devices: Vec<TrustedDevice>,
    pub history: Vec<HistoryEntry>,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub manager: QuickShareManager,
    pub settings: RwLock<AppSettings>,
    pub trusted_devices: RwLock<Vec<TrustedDevice>>,
    pub history: RwLock<Vec<HistoryEntry>>,
    pub tray_state: RwLock<TrayActivityState>,
    pub tray_flash_gen: AtomicU64,
    pub suppress_popover_blur: AtomicBool,
}

impl AppState {
    pub fn load_persisted(data_dir: &std::path::Path) -> (AppSettings, Vec<TrustedDevice>, Vec<HistoryEntry>) {
        let _ = std::fs::create_dir_all(data_dir);
        let settings = read_json::<AppSettings>(&data_dir.join("settings.json")).unwrap_or_default();
        let trusted = read_json::<Vec<TrustedDevice>>(&data_dir.join("trusted_devices.json")).unwrap_or_default();
        let history = read_json::<Vec<HistoryEntry>>(&data_dir.join("history.json")).unwrap_or_default();
        (settings, trusted, history)
    }

    pub fn save_settings(&self) {
        let s = self.settings.read().unwrap().clone();
        let _ = write_json(&self.data_dir.join("settings.json"), &s);
    }

    pub fn save_trusted(&self) {
        let t = self.trusted_devices.read().unwrap().clone();
        let _ = write_json(&self.data_dir.join("trusted_devices.json"), &t);
    }

    pub fn save_history(&self) {
        let h = self.history.read().unwrap().clone();
        let _ = write_json(&self.data_dir.join("history.json"), &h);
    }

    pub fn push_history(&self, entry: HistoryEntry) {
        {
            let mut h = self.history.write().unwrap();
            h.insert(0, entry);
            if h.len() > 500 {
                h.truncate(500);
            }
        }
        self.save_history();
    }

    pub fn set_tray_state(&self, next: TrayActivityState) {
        *self.tray_state.write().unwrap() = next;
    }

    pub fn sync_trust_to_manager(&self) {
        let fps: HashSet<String> = self
            .trusted_devices
            .read()
            .unwrap()
            .iter()
            .map(|d| d.fingerprint.clone())
            .collect();
        let s = self.settings.read().unwrap();
        self.manager
            .set_trust_policy(fps, s.auto_accept_trusted, s.auto_accept_qr);
    }

    pub fn snapshot(&self) -> AppStateSnapshot {
        AppStateSnapshot {
            settings: self.settings.read().unwrap().clone(),
            listen_port: self.manager.listen_port(),
            endpoint_id: self.manager.endpoint_id_str(),
            trusted_devices: self.trusted_devices.read().unwrap().clone(),
            history: self.history.read().unwrap().clone(),
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write_json<T: Serialize>(path: &std::path::Path, val: &T) -> std::io::Result<()> {
    let json = serde_json::to_vec_pretty(val)?;
    std::fs::write(path, json)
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
    }
}
