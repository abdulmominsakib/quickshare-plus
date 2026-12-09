use std::path::PathBuf;
use std::sync::atomic::Ordering;

use chrono::Utc;
use qsp_core::safety::expand_selection;
use qsp_core::usb::{self, UsbEntry, UsbScanResult, UsbTransferResult};
use qsp_core::{
    DeviceType, DoctorReport, QrPairingResult, RemoteDeviceInfo, SendQrSession, TextKind,
    TrustedDevice, VisibilityMode,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::state::{AppSettings, AppState, AppStateSnapshot, HistoryEntry, TrayActivityState};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedSelectionInfo {
    pub paths: Vec<PathBuf>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub skipped_symlinks: usize,
    pub skipped_unreadable: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustDeviceArgs {
    pub fingerprint: String,
    pub name: String,
    pub device_type: DeviceType,
}

#[tauri::command]
pub fn get_app_state(state: State<'_, AppState>) -> AppStateSnapshot {
    state.snapshot()
}

#[tauri::command]
pub fn set_tray_activity(state: State<'_, AppState>, activity: TrayActivityState) {
    state.set_tray_state(activity);
}

#[tauri::command]
pub fn open_full_window(app: AppHandle) {
    if let Some(pop) = app.get_webview_window("popover") {
        let _ = pop.hide();
    }
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn hide_popover(app: AppHandle) {
    if let Some(pop) = app.get_webview_window("popover") {
        let _ = pop.hide();
    }
}

#[tauri::command]
pub fn update_settings(state: State<'_, AppState>, settings: AppSettings) -> Result<AppSettings, String> {
    let old = state.settings.read().unwrap().clone();
    if settings.device_name != old.device_name {
        state
            .manager
            .set_device_name(settings.device_name.clone())
            .map_err(|e| e.to_string())?;
    }
    if settings.download_dir != old.download_dir {
        state
            .manager
            .set_download_dir(settings.download_dir.clone())
            .map_err(|e| e.to_string())?;
    }
    if settings.visibility != old.visibility {
        state
            .manager
            .set_visibility(settings.visibility)
            .map_err(|e| e.to_string())?;
        state.set_tray_state(if settings.visibility == VisibilityMode::Paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        });
    }
    *state.settings.write().unwrap() = settings.clone();
    state.save_settings();
    state.sync_trust_to_manager();
    Ok(settings)
}

#[tauri::command]
pub fn set_visibility(state: State<'_, AppState>, visibility: VisibilityMode) -> Result<(), String> {
    state
        .manager
        .set_visibility(visibility)
        .map_err(|e| e.to_string())?;
    state.settings.write().unwrap().visibility = visibility;
    state.save_settings();
    state.set_tray_state(if visibility == VisibilityMode::Paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });
    Ok(())
}

#[tauri::command]
pub fn list_discovered_devices(state: State<'_, AppState>) -> Vec<RemoteDeviceInfo> {
    state.manager.discovered_devices()
}

#[tauri::command]
pub fn refresh_discovery(state: State<'_, AppState>) -> Result<Vec<RemoteDeviceInfo>, String> {
    state.set_tray_state(TrayActivityState::Discovering {
        label: "Scanning…".into(),
    });
    let res = state
        .manager
        .refresh_advertising()
        .map_err(|e| e.to_string());
    let devices = state.manager.discovered_devices();
    let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });
    res?;
    Ok(devices)
}

#[tauri::command]
pub async fn inspect_selection(paths: Vec<PathBuf>) -> Result<StagedSelectionInfo, String> {
    let summary = tokio::task::spawn_blocking(move || expand_selection(&paths))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.user_message())?;

    Ok(StagedSelectionInfo {
        paths: summary.files.iter().map(|f| f.path.clone()).collect(),
        file_count: summary.files.len(),
        total_bytes: summary.total_bytes,
        skipped_symlinks: summary.skipped_symlinks,
        skipped_unreadable: summary.skipped_unreadable,
    })
}

#[tauri::command]
pub async fn start_send_files(
    state: State<'_, AppState>,
    device_id: String,
    paths: Vec<PathBuf>,
) -> Result<String, String> {
    state.set_tray_state(TrayActivityState::Discovering {
        label: "Connecting…".into(),
    });
    let res = state
        .manager
        .send_files(&device_id, paths)
        .await
        .map_err(|e| e.user_message());
    if res.is_err() {
        let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
        state.set_tray_state(if paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        });
    }
    res
}

#[tauri::command]
pub async fn start_send_text(
    state: State<'_, AppState>,
    device_id: String,
    content: String,
    kind: TextKind,
) -> Result<String, String> {
    state.set_tray_state(TrayActivityState::Discovering {
        label: "Sending…".into(),
    });
    let res = state
        .manager
        .send_text(&device_id, content, kind)
        .await
        .map_err(|e| e.user_message());
    if res.is_err() {
        let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
        state.set_tray_state(if paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        });
    }
    res
}

#[tauri::command]
pub async fn cancel_transfer(state: State<'_, AppState>, transfer_id: String) -> Result<(), String> {
    let res = state
        .manager
        .cancel_outbound(&transfer_id)
        .await
        .map_err(|e| e.user_message());
    let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });
    res
}

#[tauri::command]
pub async fn respond_incoming_transfer(
    state: State<'_, AppState>,
    transfer_id: String,
    accepted: bool,
    trust_peer: Option<TrustDeviceArgs>,
) -> Result<(), String> {
    if accepted {
        if let Some(peer) = trust_peer {
            add_trusted_inner(&state, peer);
        }
        state.set_tray_state(TrayActivityState::Discovering {
            label: "Starting…".into(),
        });
    } else {
        let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
        state.set_tray_state(if paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        });
    }
    state
        .manager
        .respond_consent(&transfer_id, accepted)
        .await
        .map_err(|e| e.user_message())
}

#[tauri::command]
pub fn generate_send_qr(state: State<'_, AppState>) -> SendQrSession {
    state.manager.generate_send_qr()
}

#[tauri::command]
pub fn clear_send_qr(state: State<'_, AppState>) {
    state.manager.clear_send_qr();
}

#[tauri::command]
pub fn pair_receive_qr(state: State<'_, AppState>, url: String) -> Result<QrPairingResult, String> {
    state
        .manager
        .pair_receive_qr(&url)
        .map_err(|e| e.user_message())
}

#[tauri::command]
pub fn clear_receive_qr(state: State<'_, AppState>) -> Result<(), String> {
    state
        .manager
        .clear_receive_qr()
        .map_err(|e| e.user_message())
}

fn add_trusted_inner(state: &AppState, args: TrustDeviceArgs) {
    {
        let mut list = state.trusted_devices.write().unwrap();
        if !list.iter().any(|d| d.fingerprint == args.fingerprint) {
            list.push(TrustedDevice {
                fingerprint: args.fingerprint,
                name: args.name,
                device_type: args.device_type,
                added_at: Utc::now().to_rfc3339(),
            });
        }
    }
    state.save_trusted();
    state.sync_trust_to_manager();
}

#[tauri::command]
pub fn list_trusted_devices(state: State<'_, AppState>) -> Vec<TrustedDevice> {
    state.trusted_devices.read().unwrap().clone()
}

#[tauri::command]
pub fn trust_device(state: State<'_, AppState>, args: TrustDeviceArgs) -> Vec<TrustedDevice> {
    add_trusted_inner(&state, args);
    state.trusted_devices.read().unwrap().clone()
}

#[tauri::command]
pub fn remove_trusted_device(state: State<'_, AppState>, fingerprint: String) -> Vec<TrustedDevice> {
    {
        let mut list = state.trusted_devices.write().unwrap();
        list.retain(|d| d.fingerprint != fingerprint);
    }
    state.save_trusted();
    state.sync_trust_to_manager();
    state.trusted_devices.read().unwrap().clone()
}

#[tauri::command]
pub fn get_history(state: State<'_, AppState>) -> Vec<HistoryEntry> {
    state.history.read().unwrap().clone()
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) {
    state.history.write().unwrap().clear();
    state.save_history();
}

#[tauri::command]
pub fn reveal_in_finder(app: AppHandle, path: PathBuf) -> Result<(), String> {
    if !path.exists() {
        return Err("File or folder no longer exists on disk.".into());
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let parsed = url.trim();
    if !(parsed.starts_with("https://") || parsed.starts_with("http://")) {
        return Err("Only http:// and https:// URLs can be opened.".into());
    }
    app.opener()
        .open_url(parsed, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn run_connection_doctor(state: State<'_, AppState>) -> DoctorReport {
    state.manager.run_connection_doctor()
}

#[tauri::command]
pub async fn usb_scan_devices(state: State<'_, AppState>) -> Result<UsbScanResult, String> {
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Scan".into(),
    });
    let res = usb::scan_usb_devices().await;
    let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });
    Ok(res)
}

#[tauri::command]
pub async fn usb_list_dir(serial: String, path: String) -> Result<Vec<UsbEntry>, String> {
    usb::usb_list_dir(&serial, &path)
        .await
        .map_err(|e| e.user_message())
}

#[tauri::command]
pub async fn usb_pull_files(
    state: State<'_, AppState>,
    serial: String,
    device_name: String,
    remote_paths: Vec<String>,
) -> Result<UsbTransferResult, String> {
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Pull…".into(),
    });
    let dl_dir = state.settings.read().unwrap().download_dir.clone();
    let res = usb::usb_pull_files(&serial, remote_paths.clone(), &dl_dir)
        .await
        .map_err(|e| e.user_message());

    let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });

    let res = res?;
    let names: Vec<String> = remote_paths
        .iter()
        .filter_map(|p| std::path::Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let saved_paths: Vec<PathBuf> = names.iter().map(|n| dl_dir.join(n)).collect();
    state.push_history(HistoryEntry {
        id: uuid::Uuid::new_v4().to_string(),
        direction: "usb".into(),
        device_name,
        device_type: DeviceType::Phone,
        file_names: names,
        saved_paths,
        text_content: None,
        text_kind: None,
        total_bytes: res.total_bytes,
        average_bps: res.average_bps,
        duration_ms: res.duration_ms,
        peer_fingerprint: Some(format!("usb:{serial}")),
        timestamp: Utc::now().to_rfc3339(),
    });
    Ok(res)
}

#[tauri::command]
pub async fn usb_push_files(
    state: State<'_, AppState>,
    serial: String,
    device_name: String,
    local_paths: Vec<PathBuf>,
    remote_dir: String,
) -> Result<UsbTransferResult, String> {
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Push…".into(),
    });
    let res = usb::usb_push_files(&serial, local_paths.clone(), &remote_dir)
        .await
        .map_err(|e| e.user_message());

    let paused = state.settings.read().unwrap().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });

    let res = res?;
    let names: Vec<String> = local_paths
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    state.push_history(HistoryEntry {
        id: uuid::Uuid::new_v4().to_string(),
        direction: "usb".into(),
        device_name,
        device_type: DeviceType::Phone,
        file_names: names,
        saved_paths: local_paths,
        text_content: None,
        text_kind: None,
        total_bytes: res.total_bytes,
        average_bps: res.average_bps,
        duration_ms: res.duration_ms,
        peer_fingerprint: Some(format!("usb:{serial}")),
        timestamp: Utc::now().to_rfc3339(),
    });
    Ok(res)
}

#[tauri::command]
pub async fn usb_mkdir(serial: String, path: String) -> Result<(), String> {
    usb::usb_mkdir(&serial, &path).await.map_err(|e| e.user_message())
}

#[tauri::command]
pub async fn usb_delete(serial: String, paths: Vec<String>) -> Result<(), String> {
    usb::usb_delete(&serial, paths).await.map_err(|e| e.user_message())
}

#[tauri::command]
pub async fn pick_files(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<PathBuf>, String> {
    state.suppress_popover_blur.store(true, Ordering::SeqCst);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_files(move |files| {
        let paths = files
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .collect();
        let _ = tx.send(paths);
    });
    let res = rx.await.map_err(|e| e.to_string());
    state.suppress_popover_blur.store(false, Ordering::SeqCst);
    res
}

#[tauri::command]
pub async fn pick_folders(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<PathBuf>, String> {
    state.suppress_popover_blur.store(true, Ordering::SeqCst);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folders(move |folders| {
        let paths = folders
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .collect();
        let _ = tx.send(paths);
    });
    let res = rx.await.map_err(|e| e.to_string());
    state.suppress_popover_blur.store(false, Ordering::SeqCst);
    res
}

#[tauri::command]
pub async fn pick_download_dir(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<PathBuf>, String> {
    state.suppress_popover_blur.store(true, Ordering::SeqCst);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let path = folder.and_then(|f| f.into_path().ok());
        let _ = tx.send(path);
    });
    let res = rx.await.map_err(|e| e.to_string());
    state.suppress_popover_blur.store(false, Ordering::SeqCst);
    res
}
