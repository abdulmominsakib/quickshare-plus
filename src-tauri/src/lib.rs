mod commands;
mod state;
mod tray_icons;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::Duration;

use qsp_core::{ManagerConfig, QspEvent, QuickShareManager, TransferDirection, VisibilityMode};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, Position, Size, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_notification::NotificationExt;

use crate::state::{AppState, AutoCopyMode, HistoryEntry, TrayActivityState};

const POPOVER_LOGICAL_WIDTH: f64 = 392.0;

pub(crate) fn should_auto_copy_inbound(
    mode: AutoCopyMode,
    skip_sensitive: bool,
    is_trusted: bool,
    qr_verified: bool,
    is_sensitive: bool,
) -> bool {
    let allowed_by_trust = match mode {
        AutoCopyMode::Off => false,
        AutoCopyMode::TrustedOnly => is_trusted || qr_verified,
        AutoCopyMode::Always => true,
    };
    let allowed_by_sensitivity = !(skip_sensitive && is_sensitive);
    allowed_by_trust && allowed_by_sensitivity
}

pub(crate) fn flash_tray_briefly(handle: AppHandle, label: String) {
    let st = handle.state::<AppState>();
    let gen = st.tray_flash_gen.fetch_add(1, Ordering::SeqCst) + 1;
    st.set_tray_state(TrayActivityState::Flash { label });
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let st = handle.state::<AppState>();
        if st.tray_flash_gen.load(Ordering::SeqCst) != gen {
            return;
        }
        let paused = st.settings.read().unwrap().visibility == VisibilityMode::Paused;
        let mut guard = st.tray_state.write().unwrap();
        if matches!(*guard, TrayActivityState::Flash { .. }) {
            *guard = if paused {
                TrayActivityState::Paused
            } else {
                TrayActivityState::Idle
            };
        }
    });
}

pub(crate) fn position_popover_near_rect(
    pop: &tauri::WebviewWindow,
    rect_pos: Option<Position>,
    rect_size: Option<Size>,
) {
    let scale = pop.scale_factor().unwrap_or(2.0);
    let pop_w = (POPOVER_LOGICAL_WIDTH * scale) as i32;

    if let (Some(pos), Some(sz)) = (rect_pos, rect_size) {
        let px = pos.to_physical::<i32>(scale);
        let ps = sz.to_physical::<i32>(scale);
        let mut x = px.x + (ps.width / 2) - (pop_w / 2);
        let y = px.y + ps.height + (6.0 * scale) as i32;

        if let Ok(Some(mon)) = pop.current_monitor() {
            let mpos = mon.position();
            let msz = mon.size();
            let min_x = mpos.x + (8.0 * scale) as i32;
            let max_x = mpos.x + msz.width as i32 - pop_w - (8.0 * scale) as i32;
            x = x.clamp(min_x, max_x.max(min_x));
        }
        let _ = pop.set_position(Position::Physical(PhysicalPosition::new(x, y)));
        return;
    }

    // Fallback: top-right corner beneath macOS menu bar
    if let Ok(Some(mon)) = pop.primary_monitor() {
        let mpos = mon.position();
        let msz = mon.size();
        let x = mpos.x + msz.width as i32 - pop_w - (16.0 * scale) as i32;
        let y = mpos.y + (36.0 * scale) as i32;
        let _ = pop.set_position(Position::Physical(PhysicalPosition::new(x, y)));
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "qsp_core=info,quickshare_plus=info".into()),
        )
        .try_init();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .setup(|app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("QuickSharePlus"));
            let (settings, trusted, history) = AppState::load_persisted(&data_dir);
            let trusted_fps: HashSet<String> =
                trusted.iter().map(|t| t.fingerprint.clone()).collect();
            let initial_tray = if settings.visibility == VisibilityMode::Paused {
                TrayActivityState::Paused
            } else {
                TrayActivityState::Idle
            };
            let initial_shortcut_enabled = settings.clipboard_shortcut_enabled;

            let mgr_cfg = ManagerConfig {
                device_name: settings.device_name.clone(),
                download_dir: settings.download_dir.clone(),
                listen_port: 0,
                visibility: settings.visibility,
                trusted_fingerprints: trusted_fps,
                auto_accept_trusted: settings.auto_accept_trusted,
                auto_accept_qr: settings.auto_accept_qr,
            };

            let manager = tauri::async_runtime::block_on(QuickShareManager::start(mgr_cfg))
                .expect("failed to start QuickShare+ engine");

            let mut rx = manager.subscribe();
            let app_state = AppState {
                data_dir,
                manager,
                settings: RwLock::new(settings),
                trusted_devices: RwLock::new(trusted),
                history: RwLock::new(history),
                tray_state: RwLock::new(initial_tray),
                tray_flash_gen: AtomicU64::new(0),
                suppress_popover_blur: AtomicBool::new(false),
            };
            app.manage(app_state);

            #[cfg(desktop)]
            {
                use tauri_plugin_global_shortcut::{Builder, Shortcut, ShortcutState};
                let target_shortcut: Option<Shortcut> =
                    commands::CLIPBOARD_SHORTCUT_STR.parse().ok();
                app.handle().plugin(
                    Builder::new()
                        .with_handler(move |app, shortcut, event| {
                            if event.state() == ShortcutState::Pressed {
                                if let Some(ref expected) = target_shortcut {
                                    if shortcut == expected {
                                        let app_clone = app.clone();
                                        tauri::async_runtime::spawn(async move {
                                            let _ = commands::trigger_quick_send_clipboard(
                                                app_clone, None, true,
                                            )
                                            .await;
                                        });
                                    }
                                }
                            }
                        })
                        .build(),
                )?;
                commands::sync_clipboard_shortcut(app.handle(), initial_shortcut_enabled);
            }

            // Forward core events to frontend, record history & drive menu bar loading/progress state
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                while let Ok(mut ev) = rx.recv().await {
                    let st = handle.state::<AppState>();
                    match &mut ev {
                        QspEvent::IncomingRequest { request } => {
                            st.set_tray_state(TrayActivityState::PendingIncoming { count: 1 });
                            if let Some(pop) = handle.get_webview_window("popover") {
                                position_popover_near_rect(&pop, None, None);
                                let _ = pop.show();
                                let _ = pop.set_focus();
                            }
                            if st.settings.read().unwrap().notifications_enabled {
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
                        }
                        QspEvent::OutboundConnected { .. } => {
                            st.set_tray_state(TrayActivityState::Discovering {
                                label: "Waiting…".into(),
                            });
                        }
                        QspEvent::TransferAccepted { .. } => {
                            st.set_tray_state(TrayActivityState::Transferring {
                                percent: 0,
                                label: "0%".into(),
                            });
                        }
                        QspEvent::TransferProgress { progress } => {
                            let pct = if progress.total_bytes > 0 {
                                ((progress.bytes_transferred as f64 / progress.total_bytes as f64)
                                    * 100.0)
                                    .clamp(0.0, 100.0)
                                    .round() as u8
                            } else {
                                100
                            };
                            let bps = if progress.instant_bps > 0 {
                                progress.instant_bps
                            } else {
                                progress.average_bps
                            };
                            let mbps = bps as f64 / (1024.0 * 1024.0);
                            let label = if mbps >= 1.0 {
                                format!("{pct}% · {mbps:.1} MB/s")
                            } else {
                                format!("{pct}%")
                            };
                            st.set_tray_state(TrayActivityState::Transferring {
                                percent: pct,
                                label,
                            });
                        }
                        QspEvent::TransferCompleted { completed } => {
                            if completed.direction == TransferDirection::Inbound {
                                if let Some(ref text) = completed.text_content {
                                    if !text.is_empty() {
                                        let (auto_copy_mode, skip_sensitive) = {
                                            let s = st.settings.read().unwrap();
                                            (s.auto_copy_clipboard, s.skip_sensitive_clipboard)
                                        };
                                        let is_trusted = st
                                            .trusted_devices
                                            .read()
                                            .unwrap()
                                            .iter()
                                            .any(|d| d.fingerprint == completed.peer_fingerprint);
                                        if should_auto_copy_inbound(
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

                            st.push_history(HistoryEntry::from(&*completed));
                            if completed.auto_copied {
                                flash_tray_briefly(handle.clone(), "Copied".into());
                            } else if completed.direction == TransferDirection::Outbound
                                && completed.text_content.is_some()
                            {
                                flash_tray_briefly(handle.clone(), "Sent clip".into());
                            } else {
                                let paused =
                                    st.settings.read().unwrap().visibility == VisibilityMode::Paused;
                                st.set_tray_state(if paused {
                                    TrayActivityState::Paused
                                } else {
                                    TrayActivityState::Idle
                                });
                            }

                            if st.settings.read().unwrap().notifications_enabled {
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
                                    format!(
                                        "Received text: {}",
                                        txt.chars().take(80).collect::<String>()
                                    )
                                } else {
                                    format!("{} item(s) transferred", completed.saved_paths.len())
                                };
                                let _ = handle.notification().builder().title(title).body(body).show();
                            }
                        }
                        QspEvent::TransferFailed { .. } => {
                            let paused =
                                st.settings.read().unwrap().visibility == VisibilityMode::Paused;
                            st.set_tray_state(if paused {
                                TrayActivityState::Paused
                            } else {
                                TrayActivityState::Idle
                            });
                        }
                        QspEvent::StatusChanged { visibility, .. } => {
                            if *visibility == VisibilityMode::Paused {
                                st.set_tray_state(TrayActivityState::Paused);
                            } else {
                                st.set_tray_state(TrayActivityState::Idle);
                            }
                        }
                        _ => {}
                    }
                    let _ = handle.emit("qsp:event", &ev);
                }
            });

            // Build macOS Menu Bar Tray (Menu Bar Popover First)
            let pop_item =
                MenuItem::with_id(app, "open_popover", "Open QuickShare+ Popover", true, None::<&str>)?;
            let full_item =
                MenuItem::with_id(app, "open_full", "Open Full Window", true, None::<&str>)?;
            let send_clip_item = MenuItem::with_id(
                app,
                "send_clipboard",
                "Send Clipboard to Nearby (⌥⌘C)",
                true,
                None::<&str>,
            )?;
            let toggle_item =
                MenuItem::with_id(app, "toggle_pause", "Pause / Resume Receiving", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit QuickShare+", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(
                app,
                &[&pop_item, &full_item, &send_clip_item, &toggle_item, &sep, &quit_item],
            )?;

            let tray = TrayIconBuilder::with_id("main-tray")
                .icon_templated(tray_icons::idle_icon())
                .tooltip("QuickShare+ — Click to open menu bar popover")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open_popover" => {
                        if let Some(pop) = app.get_webview_window("popover") {
                            position_popover_near_rect(&pop, None, None);
                            let _ = pop.show();
                            let _ = pop.set_focus();
                        }
                    }
                    "open_full" => {
                        if let Some(pop) = app.get_webview_window("popover") {
                            let _ = pop.hide();
                        }
                        if let Some(win) = app.get_webview_window("main") {
                            let _ = win.show();
                            let _ = win.set_focus();
                        }
                    }
                    "send_clipboard" => {
                        let app_clone = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ =
                                commands::trigger_quick_send_clipboard(app_clone, None, true).await;
                        });
                    }
                    "toggle_pause" => {
                        let st = app.state::<AppState>();
                        let current = st.settings.read().unwrap().visibility;
                        let next = if current == VisibilityMode::Paused {
                            VisibilityMode::Everyone
                        } else {
                            VisibilityMode::Paused
                        };
                        if st.manager.set_visibility(next).is_ok() {
                            st.settings.write().unwrap().visibility = next;
                            st.save_settings();
                            st.set_tray_state(if next == VisibilityMode::Paused {
                                TrayActivityState::Paused
                            } else {
                                TrayActivityState::Idle
                            });
                        }
                    }
                    "quit" => {
                        app.state::<AppState>().manager.shutdown();
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        if let Some(pop) = app.get_webview_window("popover") {
                            if pop.is_visible().unwrap_or(false) {
                                let _ = pop.hide();
                            } else {
                                position_popover_near_rect(
                                    &pop,
                                    Some(rect.position),
                                    Some(rect.size),
                                );
                                let _ = pop.show();
                                let _ = pop.set_focus();
                            }
                        }
                    }
                })
                .build(app)?;

            // Pre-render the 12 spinner frames once for zero-allocation smooth menu bar animation
            let spinner_frames: Vec<_> = (0..12).map(tray_icons::loading_frame).collect();
            let idle_img = tray_icons::idle_icon();
            let paused_img = tray_icons::paused_icon();
            let pending_img = tray_icons::pending_icon();

            let tray_handle = app.handle().clone();
            let tray_id = tray.id().clone();
            tauri::async_runtime::spawn(async move {
                let mut frame_idx: u8 = 0;
                let mut last_rendered = String::new();
                let mut ticker = tokio::time::interval(Duration::from_millis(95));
                loop {
                    ticker.tick().await;
                    let state_snapshot = {
                        let st = tray_handle.state::<AppState>();
                        let guard = st.tray_state.read().unwrap();
                        guard.clone()
                    };
                    let Some(tray_icon) = tray_handle.tray_by_id(&tray_id) else {
                        continue;
                    };

                    match state_snapshot {
                        TrayActivityState::Idle => {
                            if last_rendered != "idle" {
                                let _ = tray_icon.set_icon_templated(Some(idle_img.clone()));
                                let _ = tray_icon.set_title(Some(""));
                                last_rendered = "idle".into();
                            }
                        }
                        TrayActivityState::Paused => {
                            if last_rendered != "paused" {
                                let _ = tray_icon.set_icon_templated(Some(paused_img.clone()));
                                let _ = tray_icon.set_title(Some(""));
                                last_rendered = "paused".into();
                            }
                        }
                        TrayActivityState::PendingIncoming { count } => {
                            let key = format!("pending:{count}");
                            if last_rendered != key {
                                let _ = tray_icon.set_icon_templated(Some(pending_img.clone()));
                                let _ = tray_icon.set_title(Some(" Incoming"));
                                last_rendered = key;
                            }
                        }
                        TrayActivityState::Discovering { label }
                        | TrayActivityState::UsbBusy { label } => {
                            let frame = &spinner_frames[(frame_idx % 12) as usize];
                            frame_idx = frame_idx.wrapping_add(1);
                            let _ = tray_icon.set_icon_templated(Some(frame.clone()));
                            let title_key = format!("spin:{label}");
                            if last_rendered != title_key {
                                let _ = tray_icon.set_title(Some(&format!(" {label}")));
                                last_rendered = title_key;
                            }
                        }
                        TrayActivityState::Transferring { percent, label } => {
                            let key = format!("xfer:{percent}:{label}");
                            if last_rendered != key {
                                let ring = tray_icons::progress_ring(percent);
                                let _ = tray_icon.set_icon_templated(Some(ring));
                                let _ = tray_icon.set_title(Some(&format!(" {label}")));
                                last_rendered = key;
                            }
                        }
                        TrayActivityState::Flash { label } => {
                            let key = format!("flash:{label}");
                            if last_rendered != key {
                                let _ = tray_icon.set_icon_templated(Some(idle_img.clone()));
                                let _ = tray_icon.set_title(Some(&format!(" {label}")));
                                last_rendered = key;
                            }
                        }
                    }
                }
            });

            // Show primary menu bar popover on startup in top-right menu bar zone
            if let Some(pop) = app.get_webview_window("popover") {
                position_popover_near_rect(&pop, None, None);
                let _ = pop.show();
                let _ = pop.set_focus();
            }

            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                let _ = window.hide();
                api.prevent_close();
            }
            ("popover", WindowEvent::Focused(false)) => {
                let st = window.app_handle().state::<AppState>();
                if !st.suppress_popover_blur.load(Ordering::SeqCst) {
                    let _ = window.hide();
                }
            }
            ("popover", WindowEvent::CloseRequested { api, .. }) => {
                let _ = window.hide();
                api.prevent_close();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_state,
            commands::set_tray_activity,
            commands::open_full_window,
            commands::hide_popover,
            commands::update_settings,
            commands::set_visibility,
            commands::list_discovered_devices,
            commands::refresh_discovery,
            commands::inspect_selection,
            commands::start_send_files,
            commands::start_send_text,
            commands::quick_send_clipboard,
            commands::cancel_transfer,
            commands::respond_incoming_transfer,
            commands::generate_send_qr,
            commands::clear_send_qr,
            commands::pair_receive_qr,
            commands::clear_receive_qr,
            commands::list_trusted_devices,
            commands::trust_device,
            commands::remove_trusted_device,
            commands::get_history,
            commands::clear_history,
            commands::reveal_in_finder,
            commands::open_external_url,
            commands::run_connection_doctor,
            commands::usb_scan_devices,
            commands::usb_list_dir,
            commands::usb_pull_files,
            commands::usb_push_files,
            commands::usb_mkdir,
            commands::usb_delete,
            commands::pick_files,
            commands::pick_folders,
            commands::pick_download_dir,
        ])
        .run(tauri::generate_context!())
        .expect("error while running QuickShare+");
}

#[cfg(test)]
mod tests {
    use super::should_auto_copy_inbound;
    use crate::state::AutoCopyMode;

    #[test]
    fn auto_copy_matrix_respects_trust_and_sensitivity() {
        // Off never copies
        assert!(!should_auto_copy_inbound(
            AutoCopyMode::Off,
            false,
            true,
            true,
            false
        ));
        // TrustedOnly requires trusted or qr_verified
        assert!(!should_auto_copy_inbound(
            AutoCopyMode::TrustedOnly,
            true,
            false,
            false,
            false
        ));
        assert!(should_auto_copy_inbound(
            AutoCopyMode::TrustedOnly,
            true,
            true,
            false,
            false
        ));
        assert!(should_auto_copy_inbound(
            AutoCopyMode::TrustedOnly,
            true,
            false,
            true,
            false
        ));
        // Always copies untrusted non-sensitive
        assert!(should_auto_copy_inbound(
            AutoCopyMode::Always,
            true,
            false,
            false,
            false
        ));
        // Sensitive text blocked when skip_sensitive = true, allowed when false
        assert!(!should_auto_copy_inbound(
            AutoCopyMode::Always,
            true,
            true,
            true,
            true
        ));
        assert!(should_auto_copy_inbound(
            AutoCopyMode::Always,
            false,
            true,
            true,
            true
        ));
    }
}
