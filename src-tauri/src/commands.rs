use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

use chrono::Utc;
use qsp_core::safety::{expand_selection, media_kind, safe_folder_name};
use qsp_core::usb::{self, UsbEntry, UsbMediaItem, UsbScanResult, UsbTransferResult};
use qsp_core::{
    DeviceType, DoctorReport, QrPairingResult, QspError, RemoteDeviceInfo, SendQrSession, TextKind,
    TrustedDevice, VisibilityMode,
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use crate::state::{
    find_resend_target, usb_import_key, AppSettings, AppState, AppStateSnapshot, HistoryEntry,
    MutexExt, OutboundRecord, RwLockExt, TrayActivityState, UsbTransferGuard,
};

/// Windows reports AltGr as Ctrl+Alt, so a Ctrl+Alt shortcut would fire while typing
/// characters such as "ć" (AltGr+C) and send the clipboard. Use Win+Alt+C there.
#[cfg(target_os = "windows")]
pub const CLIPBOARD_SHORTCUT_STR: &str = "Super+Alt+C";
#[cfg(not(target_os = "windows"))]
pub const CLIPBOARD_SHORTCUT_STR: &str = "CommandOrControl+Alt+C";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickClipboardResult {
    pub status: String, // "sent" | "needs_target" | "no_devices" | "empty"
    pub transfer_id: Option<String>,
    pub device_name: Option<String>,
    pub text: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PrefillTextPayload {
    text: String,
    reason: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutboundStartedPayload {
    transfer_id: String,
    device_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ToastPayload {
    message: String,
    is_error: bool,
}

/// Register or release the global shortcut. The error is a message for the user.
pub fn sync_clipboard_shortcut(app: &AppHandle, enabled: bool) -> Result<(), String> {
    let shortcut = CLIPBOARD_SHORTCUT_STR
        .parse::<Shortcut>()
        .map_err(|e| format!("Invalid clipboard shortcut: {e}"))?;
    let gs = app.global_shortcut();
    if !enabled {
        let _ = gs.unregister(shortcut);
    } else if !gs.is_registered(shortcut) {
        if let Err(e) = gs.register(shortcut) {
            tracing::warn!("Could not register global shortcut {CLIPBOARD_SHORTCUT_STR}: {e}");
            return Err("The clipboard shortcut couldn't be turned on. Another app may be using it.".into());
        }
    }
    Ok(())
}

pub fn detect_text_kind(text: &str) -> TextKind {
    let trimmed = text.trim();
    if (trimmed.starts_with("https://") || trimmed.starts_with("http://"))
        && !trimmed.chars().any(char::is_whitespace)
    {
        TextKind::Url
    } else {
        TextKind::Plain
    }
}

pub async fn trigger_quick_send_clipboard(
    app: AppHandle,
    explicit_device_id: Option<String>,
    from_shortcut: bool,
) -> Result<QuickClipboardResult, String> {
    let state = app.state::<AppState>();
    let raw_text = app.clipboard().read_text().unwrap_or_default();
    if raw_text.trim().is_empty() {
        if from_shortcut {
            let notifications_enabled = state.settings.read_safe().notifications_enabled;
            if notifications_enabled {
                let _ = app
                    .notification()
                    .builder()
                    .title("QuickShare+ Clipboard")
                    .body("No text in clipboard to send.")
                    .show();
            }
            let _ = app.emit(
                "qsp:toast",
                ToastPayload {
                    message: "Clipboard has no text to send".into(),
                    is_error: true,
                },
            );
        }
        return Ok(QuickClipboardResult {
            status: "empty".into(),
            transfer_id: None,
            device_name: None,
            text: None,
            message: "Clipboard has no text to send".into(),
        });
    }

    let peers = state.manager.discovered_devices();
    let (last_target, favorites, notifications_enabled) = {
        let s = state.settings.read_safe();
        (
            s.last_text_target_id.clone(),
            s.favorite_device_ids.clone(),
            s.notifications_enabled,
        )
    };

    let selected_peer = if let Some(ref id) = explicit_device_id {
        peers.iter().find(|d| &d.id == id).cloned()
    } else {
        last_target
            .as_deref()
            .and_then(|id| peers.iter().find(|d| d.id == id))
            .or_else(|| peers.iter().find(|d| favorites.contains(&d.id)))
            .or_else(|| peers.iter().find(|d| d.qr_paired))
            .or_else(|| if peers.len() == 1 { Some(&peers[0]) } else { None })
            .cloned()
    };

    let Some(target) = selected_peer else {
        let no_devices = peers.is_empty();
        if no_devices {
            let _ = state.manager.refresh_advertising();
        }
        let reason = if no_devices {
            "no_devices"
        } else {
            "choose_device"
        };
        if from_shortcut {
            let _ = app.emit(
                "qsp:prefill-text",
                PrefillTextPayload {
                    text: raw_text.clone(),
                    reason: reason.into(),
                },
            );
            crate::popover::show_popover(&app);
            if no_devices && notifications_enabled {
                let _ = app
                    .notification()
                    .builder()
                    .title("No nearby Android device")
                    .body("Open Quick Share on your phone and try again.")
                    .show();
            }
        }
        let msg = if no_devices {
            "No nearby Quick Share devices found".to_string()
        } else {
            "Choose a nearby device to send clipboard".to_string()
        };
        return Ok(QuickClipboardResult {
            status: if no_devices {
                "no_devices".into()
            } else {
                "needs_target".into()
            },
            transfer_id: None,
            device_name: None,
            text: Some(raw_text),
            message: msg,
        });
    };

    let kind = detect_text_kind(&raw_text);
    let payload_text = if kind == TextKind::Url {
        raw_text.trim().to_string()
    } else {
        raw_text.clone()
    };
    state.set_tray_state(TrayActivityState::Discovering {
        label: "Sending clip…".into(),
    });

    match send_text_recorded(&state, target.clone(), payload_text.clone(), kind, None).await {
        Ok(tid) => {
            state.quick_clip_ids.lock_safe().insert(tid.clone());
            let updated_settings = {
                let mut s = state.settings.write_safe();
                s.last_text_target_id = Some(target.id.clone());
                s.clone()
            };
            state.save_settings();
            let _ = app.emit("qsp:settings-updated", &updated_settings);
            let _ = app.emit(
                "qsp:outbound-started",
                OutboundStartedPayload {
                    transfer_id: tid.clone(),
                    device_name: target.name.clone(),
                },
            );
            Ok(QuickClipboardResult {
                status: "sent".into(),
                transfer_id: Some(tid),
                device_name: Some(target.name.clone()),
                text: Some(payload_text),
                message: format!("Sending clipboard to {}", target.name),
            })
        }
        Err(e) => {
            let paused = state.settings.read_safe().visibility == VisibilityMode::Paused;
            state.set_tray_state(if paused {
                TrayActivityState::Paused
            } else {
                TrayActivityState::Idle
            });
            let err_msg = e.user_message();
            if from_shortcut {
                let _ = app.emit(
                    "qsp:toast",
                    ToastPayload {
                        message: err_msg.clone(),
                        is_error: true,
                    },
                );
            }
            Err(err_msg)
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedSelectionInfo {
    /// The files and folders the user picked. Send these, so folders keep their structure.
    pub roots: Vec<PathBuf>,
    /// Every file inside `roots`, for display.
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
pub fn preview_sound(app: AppHandle, name: String) -> Result<(), String> {
    crate::sounds::preview(&app, &name)
}

#[tauri::command]
pub fn play_sound(app: AppHandle, name: String) {
    crate::sounds::play(&app, &name);
}

#[tauri::command]
pub fn set_tray_activity(state: State<'_, AppState>, activity: TrayActivityState) {
    state.set_tray_state(activity);
}

pub fn show_full_window(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let app = &handle;
        let suppress_blur = app
            .state::<AppState>()
            .suppress_popover_blur
            .load(Ordering::SeqCst);
        if !suppress_blur {
            if let Some(pop) = app.get_webview_window("popover") {
                crate::popover::hide_window(&pop.as_ref().window());
            }
        }
        #[cfg(target_os = "macos")]
        {
            let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
            let _ = app.show();
        }
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.unminimize();
            let _ = win.show();
            let _ = win.set_focus();
        }
    });
}

#[cfg(target_os = "macos")]
pub fn sync_dock_policy(app: &AppHandle, show_in_dock: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let main_active = handle
            .get_webview_window("main")
            .map(|w| w.is_visible().unwrap_or(false) || w.is_minimized().unwrap_or(false))
            .unwrap_or(false);
        let policy = if show_in_dock || main_active {
            tauri::ActivationPolicy::Regular
        } else {
            tauri::ActivationPolicy::Accessory
        };
        let pop_visible = handle
            .get_webview_window("popover")
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        let guarded = pop_visible
            && matches!(policy, tauri::ActivationPolicy::Accessory)
            && handle
                .state::<AppState>()
                .suppress_popover_blur
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
        let _ = handle.set_activation_policy(policy);
        if guarded {
            if let Some(pop) = handle.get_webview_window("popover") {
                let _ = pop.set_focus();
            }
            let reset_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                reset_handle
                    .state::<AppState>()
                    .suppress_popover_blur
                    .store(false, Ordering::SeqCst);
            });
        }
    });
}

#[tauri::command]
pub fn open_full_window(app: AppHandle) {
    show_full_window(&app);
}

#[tauri::command]
pub fn hide_popover(app: AppHandle) {
    if let Some(pop) = app.get_webview_window("popover") {
        crate::popover::hide_window(&pop.as_ref().window());
    }
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, String> {
    let old = state.settings.read_safe().clone();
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
    if settings.clipboard_shortcut_enabled != old.clipboard_shortcut_enabled {
        if let Err(message) = sync_clipboard_shortcut(&app, settings.clipboard_shortcut_enabled) {
            let _ = app.emit("qsp:toast", ToastPayload { message, is_error: true });
        }
    }
    #[cfg(target_os = "macos")]
    if settings.show_in_dock != old.show_in_dock {
        sync_dock_policy(&app, settings.show_in_dock);
    }
    let settings = {
        let mut current = state.settings.write_safe();
        *current = current.merge_from_ui(settings);
        current.clone()
    };
    state.save_settings();
    state.sync_trust_to_manager();
    state.manager.set_receive_rules(settings.receive_rules());
    state.recompute_tray();
    let _ = app.emit("qsp:settings-updated", &settings);
    Ok(settings)
}

#[tauri::command]
pub fn set_visibility(app: AppHandle, visibility: VisibilityMode) -> Result<(), String> {
    apply_visibility(&app, visibility)
}

/// The one place visibility changes (UI and tray): engine, settings, tray icon and every
/// window's copy of the settings stay in step.
pub fn apply_visibility(app: &AppHandle, visibility: VisibilityMode) -> Result<(), String> {
    let state = app.state::<AppState>();
    state
        .manager
        .set_visibility(visibility)
        .map_err(|e| e.to_string())?;
    let updated = {
        let mut s = state.settings.write_safe();
        s.set_visibility(visibility);
        s.clone()
    };
    state.save_settings();
    let _ = app.emit("qsp:settings-updated", &updated);
    state.recompute_tray();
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
    // Instant call: no tray "Scanning" state (it could never be seen and used to clobber
    // an in-flight transfer's tray state).
    let res = state
        .manager
        .refresh_advertising()
        .map_err(|e| e.to_string());
    let devices = state.manager.discovered_devices();
    res?;
    Ok(devices)
}

#[tauri::command]
pub async fn inspect_selection(paths: Vec<PathBuf>) -> Result<StagedSelectionInfo, String> {
    let roots = paths.clone();
    let summary = tokio::task::spawn_blocking(move || expand_selection(&paths))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.user_message())?;

    Ok(StagedSelectionInfo {
        roots,
        paths: summary.files.iter().map(|f| f.path.clone()).collect(),
        file_count: summary.files.len(),
        total_bytes: summary.total_bytes,
        skipped_symlinks: summary.skipped_symlinks,
        skipped_unreadable: summary.skipped_unreadable,
    })
}

fn find_peer(state: &AppState, device_id: &str) -> qsp_core::Result<RemoteDeviceInfo> {
    state
        .manager
        .find_device(device_id)
        .ok_or(QspError::DeviceUnavailable)
}

/// Start sending files, and remember what is sent so it can be retried from the history.
async fn send_files_recorded(
    state: &AppState,
    device: RemoteDeviceInfo,
    paths: Vec<PathBuf>,
    resend_of: Option<String>,
) -> qsp_core::Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let device_id = device.id.clone();
    let record = OutboundRecord {
        device,
        source_paths: paths.clone(),
        text: None,
        resend_of,
    };
    state.outbound.lock_safe().insert(id.clone(), record);
    let res = state.manager.send_files(id.clone(), &device_id, paths).await;
    if res.is_err() {
        state.outbound.lock_safe().remove(&id);
    }
    res.map(|()| id)
}

/// Like `send_files_recorded`, for text and links.
async fn send_text_recorded(
    state: &AppState,
    device: RemoteDeviceInfo,
    content: String,
    kind: TextKind,
    resend_of: Option<String>,
) -> qsp_core::Result<String> {
    let id = uuid::Uuid::new_v4().to_string();
    let device_id = device.id.clone();
    let record = OutboundRecord {
        device,
        source_paths: Vec::new(),
        text: Some((content.clone(), kind)),
        resend_of,
    };
    state.outbound.lock_safe().insert(id.clone(), record);
    let res = state.manager.send_text(id.clone(), &device_id, content, kind).await;
    if res.is_err() {
        state.outbound.lock_safe().remove(&id);
    }
    res.map(|()| id)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResendResult {
    /// "sent", or "review" when the user has to finish it on the Send screen.
    pub status: String,
    pub transfer_id: Option<String>,
    pub device_name: String,
    /// For "review": what is left to send.
    pub paths: Vec<PathBuf>,
    pub text: Option<String>,
    pub message: String,
}

/// Send a history entry again: a failed send, or one that worked and is wanted once more.
#[tauri::command]
pub async fn resend_transfer(
    state: State<'_, AppState>,
    history_id: String,
) -> Result<ResendResult, String> {
    let entry = state
        .history
        .read_safe()
        .iter()
        .find(|h| h.id == history_id && h.direction == "outbound")
        .cloned()
        .ok_or("This transfer is no longer in your history.")?;
    if state
        .outbound
        .lock_safe()
        .values()
        .any(|r| r.resend_of.as_ref() == Some(&history_id))
    {
        return Err("This is already being sent.".into());
    }

    let wanted = entry.resend_paths().to_vec();
    let wanted_count = wanted.len();
    let paths: Vec<PathBuf> = tokio::task::spawn_blocking(move || {
        wanted.into_iter().filter(|p| p.exists()).collect()
    })
    .await
    .map_err(|e| e.to_string())?;
    let missing = wanted_count - paths.len();
    if entry.text_content.is_none() && paths.is_empty() {
        return Err("The files have been moved or deleted, so they can't be sent again.".into());
    }

    let peers = state.manager.discovered_devices();
    let review = |message: String| ResendResult {
        status: "review".into(),
        transfer_id: None,
        device_name: entry.device_name.clone(),
        paths: paths.clone(),
        text: entry.text_content.clone(),
        message,
    };
    if missing > 0 {
        // Never quietly send less than last time.
        return Ok(review(format!(
            "{missing} of {wanted_count} items have been moved or deleted. Check the rest before sending."
        )));
    }
    let target = entry
        .device_id
        .as_deref()
        .and_then(|id| state.manager.find_device(id))
        .or_else(|| find_resend_target(&entry, &peers).cloned());
    let Some(target) = target else {
        let _ = state.manager.refresh_advertising();
        return Ok(review(format!(
            "{} isn't nearby. Open Quick Share on it, or choose another device.",
            entry.device_name
        )));
    };

    state.set_tray_state(TrayActivityState::Discovering {
        label: "Connecting…".into(),
    });
    let device_name = target.name.clone();
    let res = match entry.text_content.clone() {
        Some(text) => {
            let kind = entry.text_kind.unwrap_or(TextKind::Plain);
            send_text_recorded(&state, target, text, kind, Some(history_id)).await
        }
        None => send_files_recorded(&state, target, paths.clone(), Some(history_id)).await,
    };
    match res {
        Ok(id) => Ok(ResendResult {
            status: "sent".into(),
            transfer_id: Some(id),
            message: format!("Sending to {device_name}"),
            device_name,
            paths: Vec::new(),
            text: None,
        }),
        Err(e) => {
            state.set_tray_state(TrayActivityState::Idle);
            Err(e.user_message())
        }
    }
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
    let res = match find_peer(&state, &device_id) {
        Ok(peer) => send_files_recorded(&state, peer, paths, None).await,
        Err(e) => Err(e),
    }
    .map_err(|e| e.user_message());
    if res.is_err() {
        let paused = state.settings.read_safe().visibility == VisibilityMode::Paused;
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
    app: AppHandle,
    state: State<'_, AppState>,
    device_id: String,
    content: String,
    kind: TextKind,
) -> Result<String, String> {
    state.set_tray_state(TrayActivityState::Discovering {
        label: "Sending…".into(),
    });
    let res = match find_peer(&state, &device_id) {
        Ok(peer) => send_text_recorded(&state, peer, content, kind, None).await,
        Err(e) => Err(e),
    }
    .map_err(|e| e.user_message());
    if res.is_ok() {
        let updated_settings = {
            let mut s = state.settings.write_safe();
            s.last_text_target_id = Some(device_id);
            s.clone()
        };
        state.save_settings();
        let _ = app.emit("qsp:settings-updated", &updated_settings);
    } else {
        let paused = state.settings.read_safe().visibility == VisibilityMode::Paused;
        state.set_tray_state(if paused {
            TrayActivityState::Paused
        } else {
            TrayActivityState::Idle
        });
    }
    res
}

#[tauri::command]
pub async fn quick_send_clipboard(
    app: AppHandle,
    device_id: Option<String>,
) -> Result<QuickClipboardResult, String> {
    trigger_quick_send_clipboard(app, device_id, false).await
}

#[tauri::command]
pub async fn cancel_transfer(state: State<'_, AppState>, transfer_id: String) -> Result<(), String> {
    let res = state
        .manager
        .cancel_outbound(&transfer_id)
        .await
        .map_err(|e| e.user_message());
    let paused = state.settings.read_safe().visibility == VisibilityMode::Paused;
    state.set_tray_state(if paused {
        TrayActivityState::Paused
    } else {
        TrayActivityState::Idle
    });
    res
}

#[tauri::command]
pub async fn respond_incoming_transfer(
    app: AppHandle,
    state: State<'_, AppState>,
    transfer_id: String,
    accepted: bool,
    trust_peer: Option<TrustDeviceArgs>,
) -> Result<(), String> {
    if accepted {
        if let Some(peer) = trust_peer {
            add_trusted_inner(&app, &state, peer);
        }
    }
    let res = state
        .manager
        .respond_consent(&transfer_id, accepted)
        .await
        .map_err(|e| e.user_message());
    // The request is resolved either way (accepted, declined, or no longer active).
    // Tray state is derived: pending clears here; progress events take over on success.
    state.update_activity(|a| {
        // Only show "Starting…" if no accept/progress/complete event has already been seen
        // for this transfer (otherwise the label could stay stuck after a fast transfer).
        let still_pending = a.pending.remove(&transfer_id);
        if res.is_ok() && accepted && still_pending {
            a.busy = Some(TrayActivityState::Discovering {
                label: "Starting…".into(),
            });
        }
    });
    res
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

pub(crate) fn is_persistable_trust_fingerprint(fp: &str) -> bool {
    fp.starts_with("dev:") && fp.len() > 4
}

fn add_trusted_inner(app: &AppHandle, state: &AppState, args: TrustDeviceArgs) {
    if !is_persistable_trust_fingerprint(&args.fingerprint) {
        return;
    }
    let snapshot = {
        let mut list = state.trusted_devices.write_safe();
        if let Some(existing) = list.iter_mut().find(|d| d.fingerprint == args.fingerprint) {
            existing.name = args.name;
            existing.device_type = args.device_type;
        } else {
            list.push(TrustedDevice {
                fingerprint: args.fingerprint,
                name: args.name,
                device_type: args.device_type,
                added_at: Utc::now().to_rfc3339(),
            });
        }
        list.clone()
    };
    state.save_trusted();
    state.sync_trust_to_manager();
    let _ = app.emit("qsp:trusted-updated", &snapshot);
}

#[tauri::command]
pub fn list_trusted_devices(state: State<'_, AppState>) -> Vec<TrustedDevice> {
    state.trusted_devices.read_safe().clone()
}

#[tauri::command]
pub fn remove_trusted_device(
    app: AppHandle,
    state: State<'_, AppState>,
    fingerprint: String,
) -> Vec<TrustedDevice> {
    let snapshot = {
        let mut list = state.trusted_devices.write_safe();
        list.retain(|d| d.fingerprint != fingerprint);
        list.clone()
    };
    state.save_trusted();
    state.sync_trust_to_manager();
    let _ = app.emit("qsp:trusted-updated", &snapshot);
    snapshot
}

#[tauri::command]
pub fn get_history(state: State<'_, AppState>) -> Vec<HistoryEntry> {
    state.history.read_safe().clone()
}

#[tauri::command]
pub fn clear_history(state: State<'_, AppState>) {
    state.history.write_safe().clear();
    state.save_history();
}

#[tauri::command]
pub fn reveal_in_finder(app: AppHandle, path: PathBuf) -> Result<(), String> {
    let path = qsp_core::safety::normalize_for_prefix(&path);
    if !path.exists() {
        return Err("File or folder no longer exists on disk.".into());
    }
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reveal_items_in_finder(app: AppHandle, paths: Vec<PathBuf>) -> Result<(), String> {
    let existing: Vec<PathBuf> = paths
        .into_iter()
        .map(|p| qsp_core::safety::normalize_for_prefix(&p))
        .filter(|p| p.exists())
        .collect();
    if existing.is_empty() {
        return Err("File or folder no longer exists on disk.".into());
    }
    app.opener()
        .reveal_items_in_dir(&existing)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_download_dir(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dir = qsp_core::safety::normalize_for_prefix(&state.settings.read_safe().download_dir);
    let _ = std::fs::create_dir_all(&dir);
    app.opener()
        .open_path(dir.to_string_lossy().into_owned(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_paths(app: AppHandle, paths: Vec<PathBuf>) -> Result<(), String> {
    let existing: Vec<PathBuf> = paths
        .into_iter()
        .map(|p| qsp_core::safety::normalize_for_prefix(&p))
        .filter(|p| p.exists())
        .collect();
    if existing.is_empty() {
        return Err("File or folder no longer exists on disk.".into());
    }
    if existing.len() > 5 {
        return app
            .opener()
            .reveal_items_in_dir(&existing)
            .map_err(|e| e.to_string());
    }
    for p in existing {
        app.opener()
            .open_path(p.to_string_lossy().into_owned(), None::<&str>)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn load_image_png_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::process::{Command, Stdio};

    const MAX_DIRECT_PNG_BYTES: u64 = 30 * 1024 * 1024;
    const MAX_CONVERTED_PNG_BYTES: usize = 40 * 1024 * 1024;

    let is_png = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("png"));
    if is_png {
        let len = std::fs::metadata(path).ok()?.len();
        if len > 0 && len <= MAX_DIRECT_PNG_BYTES {
            return std::fs::read(path).ok();
        }
        return None;
    }

    let tmp_png = std::env::temp_dir().join(format!("qsp-copy-{}.png", uuid::Uuid::new_v4()));
    let status = Command::new("/usr/bin/sips")
        .args(["-s", "format", "png"])
        .arg(path)
        .arg("--out")
        .arg(&tmp_png)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let result = if status.is_ok_and(|s| s.success()) {
        std::fs::read(&tmp_png).ok().and_then(|bytes| {
            if !bytes.is_empty() && bytes.len() <= MAX_CONVERTED_PNG_BYTES {
                Some(bytes)
            } else {
                None
            }
        })
    } else {
        None
    };
    let _ = std::fs::remove_file(&tmp_png);
    result
}

#[tauri::command]
pub async fn copy_files_to_clipboard(app: AppHandle, paths: Vec<PathBuf>) -> Result<(), String> {
    let existing: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists()).collect();
    if existing.is_empty() {
        return Err("File no longer exists on disk.".into());
    }

    #[cfg(target_os = "macos")]
    {
        let single_image_png = if existing.len() == 1 && crate::banner::is_image_path(&existing[0]) {
            let img_path = existing[0].clone();
            tokio::task::spawn_blocking(move || load_image_png_bytes(&img_path))
                .await
                .ok()
                .flatten()
        } else {
            None
        };

        let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
        let paths_for_main = existing;
        let dispatch_res = app.run_on_main_thread(move || {
            use objc2::runtime::ProtocolObject;
            use objc2_app_kit::{
                NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypePNG,
                NSPasteboardWriting,
            };
            use objc2_foundation::{NSArray, NSData, NSString, NSURL};

            let pasteboard = NSPasteboard::generalPasteboard();
            pasteboard.clearContents();

            let ok = if paths_for_main.len() == 1 && single_image_png.is_some() {
                let path_str = paths_for_main[0].to_string_lossy();
                let ns_path = NSString::from_str(&path_str);
                let file_url = NSURL::fileURLWithPath(&ns_path);
                let item = NSPasteboardItem::new();
                if let Some(url_str) = file_url.absoluteString() {
                    let _ = unsafe { item.setString_forType(&url_str, NSPasteboardTypeFileURL) };
                }
                if let Some(bytes) = single_image_png {
                    let data = NSData::with_bytes(&bytes);
                    let _ = unsafe { item.setData_forType(&data, NSPasteboardTypePNG) };
                }
                let writer = ProtocolObject::<dyn NSPasteboardWriting>::from_retained(item);
                let array = NSArray::from_retained_slice(&[writer]);
                pasteboard.writeObjects(&array)
            } else {
                let writers: Vec<objc2::rc::Retained<ProtocolObject<dyn NSPasteboardWriting>>> =
                    paths_for_main
                        .iter()
                        .map(|p| {
                            let ns_path = NSString::from_str(&p.to_string_lossy());
                            let url = NSURL::fileURLWithPath(&ns_path);
                            ProtocolObject::<dyn NSPasteboardWriting>::from_retained(url)
                        })
                        .collect();
                let array = NSArray::from_retained_slice(&writers);
                pasteboard.writeObjects(&array)
            };

            let _ = tx.send(if ok {
                Ok(())
            } else {
                Err("Failed to copy files to clipboard.".into())
            });
        });
        if let Err(e) = dispatch_res {
            return Err(format!("Failed to access clipboard: {e}"));
        }
        rx.await
            .map_err(|_| "Clipboard operation was interrupted.".to_string())??;
    }

    #[cfg(target_os = "windows")]
    {
        const MAX_DIRECT_IMAGE_BYTES: u64 = 30 * 1024 * 1024;
        let paths_for_win = existing.clone();
        let copy_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
            let (png_bytes, dib_bytes) = if paths_for_win.len() == 1
                && crate::banner::is_image_path(&paths_for_win[0])
            {
                let img_path = &paths_for_win[0];
                let ok_size = std::fs::metadata(img_path)
                    .map(|m| m.len() > 0 && m.len() <= MAX_DIRECT_IMAGE_BYTES)
                    .unwrap_or(false);
                if ok_size {
                    if let Some(img) = crate::win_platform::open_image_upright(img_path) {
                        let mut png = Vec::new();
                        let mut dib_file = Vec::new();
                        let png_ok = img
                            .write_to(
                                &mut std::io::Cursor::new(&mut png),
                                image::ImageFormat::Png,
                            )
                            .is_ok();
                        let bmp_ok = img
                            .write_to(
                                &mut std::io::Cursor::new(&mut dib_file),
                                image::ImageFormat::Bmp,
                            )
                            .is_ok();
                        // Strip 14-byte BITMAPFILEHEADER to get raw CF_DIB payload.
                        let dib = (bmp_ok && dib_file.len() > 14).then(|| dib_file[14..].to_vec());
                        (png_ok.then_some(png), dib)
                    } else {
                        (None, None)
                    }
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            };

            crate::win_platform::copy_files_to_clipboard(
                &paths_for_win,
                png_bytes.as_deref(),
                dib_bytes.as_deref(),
            )
        })
        .await
        .map_err(|_| "Clipboard operation was interrupted.".to_string())?;
        copy_res?;
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let joined = existing
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        app.clipboard()
            .write_text(joined)
            .map_err(|e| e.to_string())?;
    }

    crate::sounds::play(&app, "copied");
    Ok(())
}

#[tauri::command]
pub fn get_active_banner(state: State<'_, AppState>) -> Option<crate::banner::CompletionBanner> {
    state.active_banner.lock_safe().clone()
}

#[tauri::command]
pub fn dismiss_banner(app: AppHandle) {
    crate::banner::hide_banner(&app);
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
    if state.usb_transfers.load(Ordering::SeqCst) > 0 {
        // The tray already shows the copy; leave it alone.
        return Ok(usb::scan_usb_devices().await);
    }
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Scan".into(),
    });
    let res = usb::scan_usb_devices().await;
    state.end_usb_activity();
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
    let running = UsbTransferGuard::start(&state.usb_transfers);
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Pull…".into(),
    });
    let dl_dir = state.settings.read_safe().download_dir.clone();
    let res = usb::usb_pull_files(&serial, remote_paths, &dl_dir)
        .await
        .map_err(|e| e.user_message());
    drop(running);
    state.end_usb_activity();

    let res = res?;
    let entry = HistoryEntry::usb(&serial, device_name, res.saved_paths.clone(), &res);
    state.push_history(entry);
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
    let running = UsbTransferGuard::start(&state.usb_transfers);
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "USB Push…".into(),
    });
    let res = usb::usb_push_files(&serial, local_paths.clone(), &remote_dir)
        .await
        .map_err(|e| e.user_message());
    drop(running);
    state.end_usb_activity();

    let res = res?;
    let entry = HistoryEntry::usb(&serial, device_name, local_paths, &res);
    state.push_history(entry);
    Ok(res)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbMediaEntry {
    #[serde(flatten)]
    pub item: UsbMediaItem,
    pub imported: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbImportResult {
    pub imported: usize,
    pub failed: usize,
    pub canceled: bool,
    pub total_bytes: u64,
    pub folder: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct UsbImportProgress {
    done: usize,
    total: usize,
}

/// Photos and videos on the phone, and which of them were imported before.
#[tauri::command]
pub async fn usb_list_media(
    state: State<'_, AppState>,
    serial: String,
) -> Result<Vec<UsbMediaEntry>, String> {
    let items = usb::usb_list_media(&serial).await.map_err(|e| e.user_message())?;
    let device_key = usb::usb_device_key(&serial).await;
    let imports = state.usb_imports.lock_safe();
    let done = imports.get(&device_key);
    Ok(items
        .into_iter()
        .map(|item| UsbMediaEntry {
            imported: done.is_some_and(|d| d.contains(&usb_import_key(&item))),
            item,
        })
        .collect())
}

/// Import photos into "<device> Photos" in the download folder and remember them.
#[tauri::command]
pub async fn usb_import_media(
    app: AppHandle,
    state: State<'_, AppState>,
    serial: String,
    device_name: String,
    items: Vec<UsbMediaItem>,
) -> Result<UsbImportResult, String> {
    if state.usb_importing.swap(true, Ordering::SeqCst) {
        return Err("Another import is still running.".into());
    }
    let running = UsbTransferGuard::start(&state.usb_transfers);
    state.usb_import_cancel.store(false, Ordering::SeqCst);
    state.set_tray_state(TrayActivityState::UsbBusy {
        label: "Importing…".into(),
    });
    let folder_name = safe_folder_name(&device_name).unwrap_or_else(|| "Phone".into());
    let folder = state
        .settings
        .read_safe()
        .download_dir
        .join(format!("{folder_name} Photos"));

    let device_key = usb::usb_device_key(&serial).await;
    let total = items.len();
    let mut done = 0;
    let res = usb::usb_import_media(&serial, &items, &folder, |item, ok| {
        done += 1;
        if ok {
            state
                .usb_imports
                .lock_safe()
                .entry(device_key.clone())
                .or_default()
                .insert(usb_import_key(item));
            // Now and then, so a crash does not make a long import start over.
            if done % 25 == 0 {
                state.save_usb_imports();
            }
        }
        let _ = app.emit("qsp:usb-import-progress", Some(UsbImportProgress { done, total }));
        !state.usb_import_cancel.load(Ordering::SeqCst)
    })
    .await;
    state.save_usb_imports();
    drop(running);
    state.end_usb_activity();
    state.usb_importing.store(false, Ordering::SeqCst);
    // Always the last event, so a view opened halfway through knows the import is over.
    let _ = app.emit("qsp:usb-import-progress", None::<UsbImportProgress>);

    let (res, failed) = res.map_err(|e| e.user_message())?;
    if !res.saved_paths.is_empty() {
        let entry = HistoryEntry::usb(&serial, device_name, res.saved_paths.clone(), &res);
        state.push_history(entry);
    }
    let canceled = done < total && state.usb_import_cancel.load(Ordering::SeqCst);
    Ok(UsbImportResult {
        imported: res.files_transferred,
        // When the phone went away, also count the photos that were never tried.
        failed: if canceled { failed } else { total - res.files_transferred },
        canceled,
        total_bytes: res.total_bytes,
        folder,
    })
}

#[tauri::command]
pub fn usb_cancel_import(state: State<'_, AppState>) {
    state.usb_import_cancel.store(true, Ordering::SeqCst);
}

/// Previews copy the whole file from the phone, so skip the big ones and take turns.
const MAX_PREVIEW_BYTES: u64 = 40 * 1024 * 1024;
static PREVIEW_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(3);

#[tauri::command]
pub async fn usb_media_thumbnail(
    serial: String,
    item: UsbMediaItem,
) -> Result<Option<String>, String> {
    let known_type = matches!(media_kind(Path::new(&item.path)), "photo" | "video");
    if item.size > MAX_PREVIEW_BYTES || !known_type {
        return Ok(None);
    }
    let _slot = PREVIEW_SLOTS.acquire().await.map_err(|e| e.to_string())?;
    let ext = Path::new(&item.path)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let temp = std::env::temp_dir().join(format!("qsp-preview-{}.{ext}", uuid::Uuid::new_v4()));
    let fetched = usb::usb_fetch_file(&serial, &item.path, &temp).await;
    tokio::task::spawn_blocking(move || {
        let thumb = match fetched {
            Ok(()) => Ok(crate::banner::generate_thumbnail_data_url(&temp)),
            Err(e) => Err(e.user_message()),
        };
        let _ = std::fs::remove_file(&temp);
        thumb
    })
    .await
    .map_err(|e| e.to_string())?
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

#[cfg(test)]
mod tests {
    use super::{detect_text_kind, is_persistable_trust_fingerprint};
    use qsp_core::TextKind;

    #[test]
    fn detect_text_kind_handles_urls_and_plain_text() {
        assert_eq!(detect_text_kind("https://example.com/a?b=1"), TextKind::Url);
        assert_eq!(detect_text_kind("  http://localhost:3000/test \n"), TextKind::Url);
        assert_eq!(
            detect_text_kind("Check out https://example.com today"),
            TextKind::Plain
        );
        assert_eq!(
            detect_text_kind("https://example.com\nhttps://other.com"),
            TextKind::Plain
        );
        assert_eq!(detect_text_kind("hello world"), TextKind::Plain);
    }

    #[test]
    fn clipboard_shortcuts_parse_and_windows_avoids_altgr() {
        use tauri_plugin_global_shortcut::{Modifiers, Shortcut};
        let win: Shortcut = "Super+Alt+C".parse().unwrap();
        assert!(!win.mods.contains(Modifiers::CONTROL), "Ctrl+Alt is AltGr");
        assert!(super::CLIPBOARD_SHORTCUT_STR.parse::<Shortcut>().is_ok());
    }

    #[test]
    fn persistable_trust_fingerprint_only_allows_stable_dev_ids() {
        assert!(is_persistable_trust_fingerprint("dev:0123456789abcdef"));
        assert!(!is_persistable_trust_fingerprint(""));
        assert!(!is_persistable_trust_fingerprint("dev:"));
        assert!(!is_persistable_trust_fingerprint("ecdh:0123456789abcdef"));
        assert!(!is_persistable_trust_fingerprint("qr:0123456789abcdef"));
    }
}

#[tauri::command]
pub fn take_pending_share(state: State<'_, AppState>) -> Option<crate::state::ShareHandoff> {
    state.pending_share.lock_safe().take()
}

/// Run a Windows startup task call on a worker thread: it blocks, which the main thread must not.
#[cfg(target_os = "windows")]
async fn startup_task(
    call: impl FnOnce() -> Result<bool, String> + Send + 'static,
) -> Result<bool, String> {
    tokio::task::spawn_blocking(call).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_launch_at_login(app: AppHandle) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    #[cfg(target_os = "windows")]
    if crate::win_platform::is_packaged() {
        return startup_task(crate::win_platform::startup_task_enabled).await;
    }
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn set_launch_at_login(app: AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    #[cfg(target_os = "windows")]
    if crate::win_platform::is_packaged() {
        return startup_task(move || crate::win_platform::set_startup_task(enabled)).await;
    }
    let al = app.autolaunch();
    let res = if enabled { al.enable() } else { al.disable() };
    res.map_err(|e| format!("Couldn't change Start at Login: {e}"))?;
    al.is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    // RunEvent::Exit also shuts the manager down (mDNS goodbye etc.).
    app.exit(0);
}
