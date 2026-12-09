//! Engine event pump: forwards core events to the UI, records history, drives the tray
//! activity model, plays sounds and pulls the popover forward for incoming requests.

use std::time::Duration;

use qsp_core::{QspEvent, TransferDirection};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_notification::NotificationExt;
use tokio::sync::broadcast::{error::RecvError, Receiver};

use crate::state::{AppState, FlashInfo, HistoryEntry, MutexExt, RwLockExt, TransferFlow};

const FLASH_MS: u64 = 1200;

fn flow_of(direction: TransferDirection) -> TransferFlow {
    match direction {
        TransferDirection::Outbound => TransferFlow::Sending,
        TransferDirection::Inbound => TransferFlow::Receiving,
    }
}

/// Errors that come from the user (cancel / decline) are not "failures" for sound/flash purposes.
fn is_user_initiated(error: &str) -> bool {
    let e = error.to_lowercase();
    e.contains("cancel") || e.contains("declin") || e.contains("reject")
}

pub fn flash_tray(handle: &AppHandle, ok: bool, label: &str) {
    let st = handle.state::<AppState>();
    let gen = st.update_activity(|a| {
        a.flash_gen += 1;
        let gen = a.flash_gen;
        a.flash = Some(FlashInfo {
            gen,
            ok,
            label: label.to_string(),
        });
        gen
    });
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(FLASH_MS)).await;
        handle.state::<AppState>().update_activity(|a| {
            if a.flash.as_ref().map(|f| f.gen) == Some(gen) {
                a.flash = None;
            }
        });
    });
}

pub async fn run(handle: AppHandle, mut rx: Receiver<QspEvent>) {
    loop {
        match rx.recv().await {
            Ok(mut ev) => handle_event(&handle, &mut ev),
            Err(RecvError::Lagged(n)) => {
                tracing::warn!("event stream lagged by {n} events; resyncing tray state");
                // We may have missed completions/failures: drop derived activity and carry on.
                handle.state::<AppState>().update_activity(|a| {
                    a.pending.clear();
                    a.active.clear();
                    a.last_active = None;
                    a.busy = None;
                });
            }
            Err(RecvError::Closed) => break,
        }
    }
}

fn handle_event(handle: &AppHandle, ev: &mut QspEvent) {
    let st = handle.state::<AppState>();
    let mut attention_for: Option<String> = None;

    match ev {
        QspEvent::IncomingRequest { request } => {
            let id = request.transfer_id.clone();
            st.update_activity(|a| {
                a.pending.insert(id.clone());
            });
            crate::sounds::play(handle, "incoming");
            if st.settings.read_safe().notifications_enabled {
                let _ = handle
                    .notification()
                    .builder()
                    .title(format!("Incoming from {}", request.device.name))
                    .body(format!(
                        "PIN {} • {} item(s)",
                        request.pin_code,
                        request.files.len().max(1)
                    ))
                    .show();
            }
            attention_for = Some(id);
        }
        QspEvent::OutboundConnected { .. } => {
            st.set_tray_state(crate::state::TrayActivityState::Discovering {
                label: "Waiting…".into(),
            });
        }
        QspEvent::TransferAccepted {
            transfer_id,
            direction,
        } => {
            let flow = flow_of(*direction);
            st.update_activity(|a| {
                a.pending.remove(transfer_id);
                a.busy = None;
                a.active.insert(transfer_id.clone(), (flow, 0));
                a.last_active = Some(transfer_id.clone());
            });
        }
        QspEvent::TransferProgress { progress } => {
            let pct = if progress.total_bytes > 0 {
                ((progress.bytes_transferred as f64 / progress.total_bytes as f64) * 100.0)
                    .clamp(0.0, 100.0)
                    .round() as u8
            } else {
                100
            };
            let flow = flow_of(progress.direction);
            st.update_activity(|a| {
                a.pending.remove(&progress.transfer_id);
                a.busy = None;
                a.active.insert(progress.transfer_id.clone(), (flow, pct));
                a.last_active = Some(progress.transfer_id.clone());
            });
        }
        QspEvent::TransferCompleted { completed } => {
            if completed.direction == TransferDirection::Inbound {
                if let Some(ref text) = completed.text_content {
                    if !text.is_empty() {
                        let (auto_copy_mode, skip_sensitive) = {
                            let s = st.settings.read_safe();
                            (s.auto_copy_clipboard, s.skip_sensitive_clipboard)
                        };
                        let is_trusted = st
                            .trusted_devices
                            .read_safe()
                            .iter()
                            .any(|d| d.fingerprint == completed.peer_fingerprint);
                        if crate::should_auto_copy_inbound(
                            auto_copy_mode,
                            skip_sensitive,
                            is_trusted,
                            completed.qr_verified,
                            completed.text_is_sensitive,
                        ) {
                            match handle.clipboard().write_text(text.clone()) {
                                Ok(()) => completed.auto_copied = true,
                                Err(e) => {
                                    tracing::warn!(
                                        "Failed to auto-copy inbound text to clipboard: {e}"
                                    );
                                }
                            }
                        }
                    }
                }
            }

            let id = completed.transfer_id.clone();
            st.update_activity(|a| {
                a.pending.remove(&id);
                a.active.remove(&id);
                if a.last_active.as_deref() == Some(id.as_str()) {
                    a.last_active = None;
                }
                a.busy = None;
            });
            // Persist off the event task: history can hold hundreds of entries.
            st.push_history_mem(HistoryEntry::from(&*completed));
            let persist = handle.clone();
            tauri::async_runtime::spawn_blocking(move || {
                persist.state::<AppState>().save_history();
            });

            let quick_clip = st.quick_clip_ids.lock_safe().remove(&id);
            let sound = if completed.auto_copied || quick_clip {
                "copied"
            } else if completed.direction == TransferDirection::Inbound {
                "received"
            } else {
                "sent"
            };
            crate::sounds::play(handle, sound);

            if completed.auto_copied {
                flash_tray(handle, true, "Copied");
            } else if completed.direction == TransferDirection::Outbound
                && completed.text_content.is_some()
            {
                flash_tray(handle, true, "Sent clip");
            } else {
                flash_tray(handle, true, "Done");
            }

            if st.settings.read_safe().notifications_enabled {
                let title = format!("QuickShare+ • {}", completed.device_name);
                let body = if completed.auto_copied {
                    let preview: String = completed
                        .text_content
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .take(80)
                        .collect();
                    format!("Copied to clipboard: {preview}")
                } else if completed.direction == TransferDirection::Inbound
                    && completed.text_content.is_some()
                    && completed.text_is_sensitive
                {
                    "Received sensitive text (not auto-copied)".to_string()
                } else if completed.direction == TransferDirection::Outbound
                    && completed.text_content.is_some()
                {
                    format!("Sent clipboard text to {}", completed.device_name)
                } else if let Some(txt) = &completed.text_content {
                    format!("Received text: {}", txt.chars().take(80).collect::<String>())
                } else {
                    format!("{} item(s) transferred", completed.saved_paths.len())
                };
                let _ = handle.notification().builder().title(title).body(body).show();
            }
        }
        QspEvent::TransferFailed {
            transfer_id, error, ..
        } => {
            let id = transfer_id.clone();
            st.update_activity(|a| {
                a.pending.remove(&id);
                a.active.remove(&id);
                if a.last_active.as_deref() == Some(id.as_str()) {
                    a.last_active = None;
                }
                a.busy = None;
            });
            st.quick_clip_ids.lock_safe().remove(&id);
            // A request that popped the popover open passively and then went away
            // (sender canceled / timed out) shouldn't leave the popover stranded on screen.
            if !st.has_pending_incoming() {
                if let Some(pop) = handle.get_webview_window("popover") {
                    if pop.is_visible().unwrap_or(false) && !pop.is_focused().unwrap_or(true) {
                        let _ = pop.hide();
                    }
                }
            }
            if !is_user_initiated(error) {
                crate::sounds::play(handle, "failed");
                flash_tray(handle, false, "Failed");
            }
        }
        QspEvent::StatusChanged { .. } => {
            st.update_activity(|a| a.busy = None);
        }
        _ => {}
    }

    let _ = handle.emit("qsp:event", &*ev);

    if let Some(transfer_id) = attention_for {
        // Pop the popover open under the tray icon without stealing keyboard focus
        // from whatever app the user is typing in (AirDrop-style), and no Dock bounce.
        crate::popover::show_popover_passive(handle);
        let _ = handle.emit_to(
            "popover",
            "qsp:attention",
            json!({ "kind": "incoming", "transferId": transfer_id }),
        );
    }
}
