use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Unknown = 0,
    Phone = 1,
    Tablet = 2,
    Laptop = 3,
}

impl DeviceType {
    pub fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Phone,
            2 => Self::Tablet,
            3 => Self::Laptop,
            _ => Self::Unknown,
        }
    }

    pub fn to_raw(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityMode {
    Everyone,
    TrustedOnly,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDeviceInfo {
    pub id: String,
    pub name: String,
    pub device_type: DeviceType,
    pub addresses: Vec<SocketAddr>,
    pub port: u16,
    pub qr_paired: bool,
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingFileMeta {
    pub name: String,
    pub size: u64,
    pub mime_type: String,
    pub destination_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    Plain,
    Url,
    Address,
    PhoneNumber,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncomingTextMeta {
    pub kind: TextKind,
    pub title: String,
    pub size: u64,
    #[serde(default)]
    pub is_sensitive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferRequest {
    pub transfer_id: String,
    pub device: RemoteDeviceInfo,
    pub pin_code: String,
    pub files: Vec<IncomingFileMeta>,
    pub text: Option<IncomingTextMeta>,
    pub total_bytes: u64,
    pub peer_fingerprint: String,
    pub qr_verified: bool,
    pub trusted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransferDirection {
    Inbound,
    Outbound,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferProgress {
    pub transfer_id: String,
    pub direction: TransferDirection,
    pub bytes_transferred: u64,
    pub total_bytes: u64,
    pub instant_bps: u64,
    pub average_bps: u64,
    pub eta_seconds: Option<u64>,
    pub current_file: Option<String>,
    pub completed_files: usize,
    pub total_files: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedTransfer {
    pub transfer_id: String,
    pub direction: TransferDirection,
    pub device_name: String,
    pub device_type: DeviceType,
    pub saved_paths: Vec<PathBuf>,
    pub text_content: Option<String>,
    pub text_kind: Option<TextKind>,
    #[serde(default)]
    pub text_is_sensitive: bool,
    #[serde(default)]
    pub qr_verified: bool,
    #[serde(default)]
    pub auto_copied: bool,
    pub total_bytes: u64,
    pub average_bps: u64,
    pub duration_ms: u64,
    pub peer_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedDevice {
    pub fingerprint: String,
    pub name: String,
    pub device_type: DeviceType,
    pub added_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendQrSession {
    pub qr_url: String,
    pub advertising_token_hex: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrPairingResult {
    pub url: String,
    pub advertising_token_hex: String,
    pub peer_fingerprint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    pub id: String,
    pub label: String,
    pub status: String, // "ok" | "warn" | "error"
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub checked_at: String,
    pub device_name: String,
    pub endpoint_id: String,
    pub listen_port: u16,
    pub visibility: VisibilityMode,
    pub mdns_active: bool,
    pub local_ips: Vec<String>,
    pub download_dir: PathBuf,
    pub free_disk_bytes: Option<u64>,
    pub adb_available: bool,
    pub adb_path: Option<String>,
    pub checks: Vec<DoctorCheck>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QspEvent {
    DeviceFound {
        device: RemoteDeviceInfo,
    },
    DeviceLost {
        id: String,
    },
    IncomingRequest {
        request: TransferRequest,
    },
    OutboundConnected {
        transfer_id: String,
        pin_code: String,
        peer_fingerprint: String,
    },
    TransferAccepted {
        transfer_id: String,
        direction: TransferDirection,
    },
    TransferProgress {
        progress: TransferProgress,
    },
    TransferCompleted {
        completed: CompletedTransfer,
    },
    TransferFailed {
        transfer_id: String,
        direction: TransferDirection,
        error: String,
    },
    StatusChanged {
        visibility: VisibilityMode,
        mdns_active: bool,
        listen_port: u16,
    },
}
