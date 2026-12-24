mod banner;
mod commands;
mod events;
mod popover;
mod sounds;
mod state;
mod tray;
mod tray_icons;
mod updater;
#[cfg(target_os = "windows")]
mod win_platform;
#[cfg(target_os = "windows")]
mod win_share;

use std::collections::HashSet;
use std::sync::atomic::Ordering;

use qsp_core::{ManagerConfig, QuickShareManager, VisibilityMode};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

use crate::state::{AppSettings, AppState, AutoCopyMode, MutexExt, RwLockExt, ShareHandoff};

/// Read and consume a handoff file written by the macOS Share Extension or `win_share`.
///
/// Any web page can open a `quickshareplus://` link, so the path is untrusted: only the exact
/// files the extension creates (`…/QuickSharePlusHandoff/handoff-<uuid>.json`) are touched, and
/// a file is deleted only once it has parsed as a real handoff payload.
#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn consume_handoff_file(raw: &str) -> Option<ShareHandoff> {
    const MAX_HANDOFF_BYTES: u64 = 32 * 1024 * 1024;
    // Resolve symlinks and `..` first so the checks below apply to the real file.
    let path = std::fs::canonicalize(raw).ok()?;
    let in_handoff_dir = path
        .parent()
        .and_then(|p| p.file_name())
        .is_some_and(|d| d == "QuickSharePlusHandoff");
    let is_handoff_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("handoff-"))
        .and_then(|n| n.strip_suffix(".json"))
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok());
    let meta = std::fs::metadata(&path).ok()?;
    if !in_handoff_dir || !is_handoff_name || !meta.is_file() || meta.len() > MAX_HANDOFF_BYTES {
        tracing::warn!("ignoring share link that does not point at a handoff file");
        return None;
    }
    let payload = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(payload)
}

fn parse_opened_urls(urls: &[tauri::Url]) -> Option<ShareHandoff> {
    let mut files: Vec<String> = Vec::new();
    let mut text_parts: Vec<String> = Vec::new();

    for url in urls {
        match url.scheme() {
            "quickshareplus" if url.host_str() == Some("share") => {
                for (k, v) in url.query_pairs() {
                    match k.as_ref() {
                        // Links never name files directly: only the Share Extension's own
                        // handoff files are honored, and only macOS has that extension.
                        #[cfg(any(target_os = "macos", test))]
                        "handoff" => {
                            if let Some(payload) = consume_handoff_file(&v) {
                                files.extend(payload.files);
                                if let Some(t) = payload.text {
                                    if !t.trim().is_empty() {
                                        text_parts.push(t);
                                    }
                                }
                            }
                        }
                        "text" if !v.trim().is_empty() => text_parts.push(v.into_owned()),
                        _ => {}
                    }
                }
            }
            "file" => {
                if let Ok(path) = url.to_file_path() {
                    if let Some(s) = path.to_str() {
                        files.push(s.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    if files.is_empty() && text_parts.is_empty() {
        return None;
    }

    Some(ShareHandoff {
        files,
        text: if text_parts.is_empty() {
            None
        } else {
            Some(text_parts.join("\n"))
        },
    })
}

#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn parse_cli_share_args(args: &[String]) -> Option<ShareHandoff> {
    let mut files: Vec<String> = Vec::new();
    let mut text_parts: Vec<String> = Vec::new();

    for arg in args.iter().skip(1) {
        #[cfg(target_os = "windows")]
        if let Some(shared) = win_share::take_handoff_arg(arg) {
            files.extend(shared.files);
            text_parts.extend(shared.text);
            continue;
        }
        if arg.is_empty() || arg.starts_with('-') {
            continue;
        }
        if (arg.starts_with("quickshareplus://") || arg.starts_with("file://"))
            && tauri::Url::parse(arg).is_ok()
        {
            if let Ok(url) = tauri::Url::parse(arg) {
                if let Some(parsed) = parse_opened_urls(&[url]) {
                    files.extend(parsed.files);
                    if let Some(t) = parsed.text {
                        text_parts.push(t);
                    }
                }
                continue;
            }
        }
        if std::path::Path::new(arg).exists() {
            files.push(arg.clone());
        }
    }

    if files.is_empty() && text_parts.is_empty() {
        return None;
    }

    Some(ShareHandoff {
        files,
        text: if text_parts.is_empty() {
            None
        } else {
            Some(text_parts.join("\n"))
        },
    })
}

/// Launches forwarded by a second instance before `AppState` exists. WebView2 pumps window
/// messages while the first instance is still creating its windows, so the single-instance
/// callback can run before `setup`; touching the state then would abort the app.
#[cfg(not(target_os = "macos"))]
static EARLY_LAUNCHES: std::sync::Mutex<Vec<Option<ShareHandoff>>> = std::sync::Mutex::new(Vec::new());

#[cfg(not(target_os = "macos"))]
fn handle_second_launch(app: &tauri::AppHandle, argv: &[String]) {
    let handoff = parse_cli_share_args(argv);
    if handoff.is_none() && argv.iter().any(|a| a == "--background") {
        return;
    }
    if app.try_state::<AppState>().is_none() {
        EARLY_LAUNCHES.lock_safe().push(handoff);
    } else {
        open_from_launch(app, handoff);
    }
}

/// A launch by the user: stage what it shares, or just open the window (`None`).
#[cfg(not(target_os = "macos"))]
fn open_from_launch(app: &tauri::AppHandle, handoff: Option<ShareHandoff>) {
    match handoff {
        Some(h) => enqueue_share_handoff(app, h),
        None => commands::show_full_window(app),
    }
}

fn enqueue_share_handoff(app: &tauri::AppHandle, handoff: ShareHandoff) {
    {
        let st = app.state::<AppState>();
        let mut slot = st.pending_share.lock_safe();
        match slot.as_mut() {
            Some(existing) => {
                existing.files.extend(handoff.files.clone());
                if let Some(ref t) = handoff.text {
                    existing.text = Some(match existing.text.take() {
                        Some(prev) => format!("{prev}\n{t}"),
                        None => t.clone(),
                    });
                }
            }
            None => *slot = Some(handoff.clone()),
        }
    }
    popover::show_popover(app);
    let _ = app.emit_to("popover", "qsp:share-handoff", &handoff);
}

#[cfg(target_os = "macos")]
fn handle_opened_urls(app: &tauri::AppHandle, urls: Vec<tauri::Url>) {
    let Some(handoff) = parse_opened_urls(&urls) else {
        return;
    };
    if app.try_state::<AppState>().is_none() {
        EARLY_SHARES.lock_safe().push(handoff);
        return;
    }
    enqueue_share_handoff(app, handoff);
}

/// Shares that launched the app: macOS delivers them before `setup` has created `AppState`,
/// and touching the state then would abort the app.
#[cfg(target_os = "macos")]
static EARLY_SHARES: std::sync::Mutex<Vec<ShareHandoff>> = std::sync::Mutex::new(Vec::new());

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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "qsp_core=info,quickshare_plus=info".into()),
        )
        .try_init();

    #[cfg(target_os = "windows")]
    if win_share::relay_share_activation() {
        return;
    }

    let launched_in_background = std::env::args().any(|a| a == "--background");
    // The Store version is started at sign-in without arguments.
    #[cfg(target_os = "windows")]
    let launched_in_background =
        launched_in_background || win_platform::launched_by_startup_task();
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.activate_ignoring_other_apps(!launched_in_background);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
        handle_second_launch(app, &argv);
    }));

    let result = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updater::UpdateManager::new())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--background"]),
        ))
        .setup(move |app| {
            let data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("QuickSharePlus"));
            let (settings, trusted, history): (AppSettings, _, _) =
                AppState::load_persisted(&data_dir);
            let trusted_fps: HashSet<String> =
                trusted.iter().map(|t| t.fingerprint.clone()).collect();
            let initial_shortcut_enabled = settings.clipboard_shortcut_enabled;
            #[cfg(target_os = "macos")]
            let initial_show_in_dock = settings.show_in_dock;

            let mgr_cfg = ManagerConfig {
                device_name: settings.device_name.clone(),
                download_dir: settings.download_dir.clone(),
                listen_port: 0,
                visibility: settings.visibility,
                trusted_fingerprints: trusted_fps,
                auto_accept_trusted: settings.auto_accept_trusted,
                auto_accept_qr: settings.auto_accept_qr,
                receive_rules: settings.receive_rules(),
                ..Default::default()
            };

            let manager = match tauri::async_runtime::block_on(QuickShareManager::start(mgr_cfg)) {
                Ok(m) => m,
                Err(e) => {
                    tracing::error!("failed to start QuickShare+ engine: {e}");
                    app.dialog()
                        .message(format!(
                            "QuickShare+ could not start its sharing engine.\n\n{}\n\nCheck your network connection and firewall settings, then relaunch the app.",
                            e.user_message()
                        ))
                        .title("QuickShare+ couldn't start")
                        .kind(MessageDialogKind::Error)
                        .blocking_show();
                    return Err(e.into());
                }
            };

            let rx = manager.subscribe();
            #[cfg(target_os = "windows")]
            let initial_dark_mode = match settings.appearance {
                crate::state::AppearanceMode::Dark => true,
                crate::state::AppearanceMode::Light => false,
                crate::state::AppearanceMode::System => win_platform::is_dark_app_theme(),
            };
            app.manage(AppState::new(data_dir, manager, settings, trusted, history));
            // Notify any WebView windows that loaded before `AppState` was managed.
            let _ = app.emit("qsp:backend-ready", ());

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
                let _ = commands::sync_clipboard_shortcut(app.handle(), initial_shortcut_enabled);
            }

            // Forward core events to the frontend and drive history, sounds and tray state.
            tauri::async_runtime::spawn(events::run(app.handle().clone(), rx));

            // Build macOS Menu Bar Tray (Menu Bar Popover First)
            let pop_item =
                MenuItem::with_id(app, "open_popover", "Open QuickShare+ Popover", true, None::<&str>)?;
            let full_item =
                MenuItem::with_id(app, "open_full", "Open Full Window", true, None::<&str>)?;
            #[cfg(target_os = "macos")]
            let send_clip_label = "Send Clipboard to Nearby (⌥⌘C)";
            #[cfg(target_os = "windows")]
            let send_clip_label = "Send Clipboard to Nearby (Win+Alt+C)";
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            let send_clip_label = "Send Clipboard to Nearby (Ctrl+Alt+C)";
            let send_clip_item = MenuItem::with_id(
                app,
                "send_clipboard",
                send_clip_label,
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

            #[cfg(target_os = "macos")]
            let tray_builder = TrayIconBuilder::with_id(popover::TRAY_ID)
                .icon_templated(tray_icons::idle_icon())
                .tooltip("QuickShare+ — Click to open menu bar popover");
            #[cfg(not(target_os = "macos"))]
            let tray_builder = TrayIconBuilder::with_id(popover::TRAY_ID)
                .icon(tray_icons::idle_icon())
                .tooltip("QuickShare+ — Click to open");
            let tray = tray_builder
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "open_popover" => popover::show_popover(app),
                    "open_full" => commands::show_full_window(app),
                    "send_clipboard" => {
                        let app_clone = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ =
                                commands::trigger_quick_send_clipboard(app_clone, None, true).await;
                        });
                    }
                    "toggle_pause" => {
                        let next = {
                            let st = app.state::<AppState>();
                            let s = st.settings.read_safe();
                            if s.visibility == VisibilityMode::Paused {
                                s.resume_visibility
                            } else {
                                VisibilityMode::Paused
                            }
                        };
                        if let Err(e) = commands::apply_visibility(app, next) {
                            tracing::warn!("could not change visibility from the tray: {e}");
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    let app = tray.app_handle();
                    match event {
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            rect,
                            ..
                        } => {
                            popover::remember_tray_rect(app, &rect);
                            popover::toggle_popover(app);
                        }
                        #[cfg(target_os = "windows")]
                        TrayIconEvent::DoubleClick {
                            button: MouseButton::Left,
                            ..
                        } => {
                            commands::show_full_window(app);
                        }
                        TrayIconEvent::Enter { rect, .. } | TrayIconEvent::Move { rect, .. } => {
                            popover::remember_tray_rect(app, &rect);
                        }
                        _ => {}
                    }
                })
                .build(app)?;

            tray::spawn_driver(app.handle().clone(), tray.id().clone());
            banner::configure_banner_window(app.handle());
            updater::spawn_auto_check(app.handle().clone());

            #[cfg(target_os = "windows")]
            {
                if let Some(pop) = app.get_webview_window("popover") {
                    win_platform::apply_window_backdrop(&pop, false, initial_dark_mode);
                }
                if let Some(main) = app.get_webview_window("main") {
                    win_platform::apply_window_backdrop(&main, true, initial_dark_mode);
                }
                if let Some(notif) = app.get_webview_window("notification") {
                    win_platform::apply_window_backdrop(&notif, false, initial_dark_mode);
                }
            }

            #[cfg(all(target_os = "macos", not(debug_assertions)))]
            {
                use tauri_plugin_autostart::ManagerExt;
                let in_applications = std::env::current_exe()
                    .ok()
                    .is_some_and(|p| p.starts_with("/Applications/"));
                if in_applications {
                    if let Some(home) = std::env::var_os("HOME") {
                        let plist = std::path::PathBuf::from(home)
                            .join("Library/LaunchAgents")
                            .join(format!("{}.plist", app.package_info().name));
                        if let Ok(contents) = std::fs::read_to_string(&plist) {
                            if !contents.contains("<string>--background</string>") {
                                let _ = app.autolaunch().enable();
                            }
                        }
                    }
                }
            }

            #[cfg(target_os = "macos")]
            let early_shares = std::mem::take(&mut *EARLY_SHARES.lock_safe());

            // Launched without its window (at login, or by a share): no Dock icon either.
            #[cfg(target_os = "macos")]
            if launched_in_background || !early_shares.is_empty() {
                let policy = if initial_show_in_dock {
                    tauri::ActivationPolicy::Regular
                } else {
                    tauri::ActivationPolicy::Accessory
                };
                app.set_activation_policy(policy);
            }

            #[cfg(not(target_os = "macos"))]
            let cold_share = parse_cli_share_args(&std::env::args().collect::<Vec<_>>());
            #[cfg(target_os = "macos")]
            let cold_share = early_shares;

            let mut cold_share = cold_share.into_iter().peekable();
            if cold_share.peek().is_some() {
                for handoff in cold_share {
                    enqueue_share_handoff(app.handle(), handoff);
                }
            } else if !launched_in_background {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.show();
                    let _ = win.set_focus();
                }
            }

            #[cfg(not(target_os = "macos"))]
            {
                let early = std::mem::take(&mut *EARLY_LAUNCHES.lock_safe());
                for handoff in early {
                    open_from_launch(app.handle(), handoff);
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| match (window.label(), event) {
            ("main", WindowEvent::CloseRequested { api, .. }) => {
                popover::hide_window(window);
                api.prevent_close();
                #[cfg(target_os = "macos")]
                {
                    let app = window.app_handle();
                    let show_in_dock = app.state::<AppState>().settings.read_safe().show_in_dock;
                    if !show_in_dock {
                        let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                    }
                }
            }
            ("popover", WindowEvent::Focused(false)) => {
                let st = window.app_handle().state::<AppState>();
                // Stay open while a file dialog is up or an incoming request awaits an answer.
                if !st.suppress_popover_blur.load(Ordering::SeqCst) {
                    if st.has_pending_incoming() {
                        // Only the request keeps it open now: close it when the request ends.
                        st.popover_passive.store(true, Ordering::SeqCst);
                    } else {
                        st.last_blur_hide_ms.store(popover::now_ms(), Ordering::SeqCst);
                        popover::hide_window(window);
                    }
                }
            }
            ("popover", WindowEvent::Focused(true)) => {
                // The user is now working in it: it is no longer a passive pop-up.
                window
                    .app_handle()
                    .state::<AppState>()
                    .popover_passive
                    .store(false, Ordering::SeqCst);
            }
            ("popover", WindowEvent::CloseRequested { api, .. }) => {
                popover::hide_window(window);
                api.prevent_close();
            }
            ("notification", WindowEvent::CloseRequested { api, .. }) => {
                popover::hide_window(window);
                api.prevent_close();
            }
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_app_state,
            commands::set_tray_activity,
            commands::preview_sound,
            commands::play_sound,
            commands::open_full_window,
            commands::hide_popover,
            commands::update_settings,
            commands::set_visibility,
            commands::list_discovered_devices,
            commands::refresh_discovery,
            commands::inspect_selection,
            commands::start_send_files,
            commands::resend_transfer,
            commands::start_send_text,
            commands::quick_send_clipboard,
            commands::cancel_transfer,
            commands::respond_incoming_transfer,
            commands::generate_send_qr,
            commands::clear_send_qr,
            commands::pair_receive_qr,
            commands::clear_receive_qr,
            commands::list_trusted_devices,
            commands::remove_trusted_device,
            commands::get_history,
            commands::clear_history,
            commands::reveal_in_finder,
            commands::reveal_items_in_finder,
            commands::open_download_dir,
            commands::open_paths,
            commands::copy_files_to_clipboard,
            commands::get_active_banner,
            commands::dismiss_banner,
            commands::open_external_url,
            commands::run_connection_doctor,
            commands::usb_scan_devices,
            commands::usb_list_dir,
            commands::usb_pull_files,
            commands::usb_push_files,
            commands::usb_list_media,
            commands::usb_import_media,
            commands::usb_cancel_import,
            commands::usb_media_thumbnail,
            commands::usb_mkdir,
            commands::usb_delete,
            commands::pick_files,
            commands::pick_folders,
            commands::pick_download_dir,
            commands::get_launch_at_login,
            commands::set_launch_at_login,
            commands::take_pending_share,
            commands::quit_app,
            updater::get_update_status,
            updater::check_for_updates,
            updater::install_update,
        ])
        .build(tauri::generate_context!())
        .map(|app| {
            app.run(|app, event| {
                // Cmd-Q, logout etc. bypass the tray "quit" item; still send the mDNS
                // goodbye so we don't linger as a ghost device for other peers.
                match event {
                    RunEvent::Exit => {
                        app.state::<AppState>().manager.shutdown();
                    }
                    #[cfg(target_os = "macos")]
                    RunEvent::Reopen { .. } => {
                        commands::show_full_window(app);
                    }
                    #[cfg(target_os = "macos")]
                    RunEvent::Opened { urls } => {
                        handle_opened_urls(app, urls);
                    }
                    _ => {}
                }
            })
        });

    if let Err(e) = result {
        tracing::error!("QuickShare+ exited with an error: {e}");
        eprintln!("QuickShare+ exited with an error: {e}");
        std::process::exit(1);
    }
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

    #[test]
    fn parse_cli_share_args_handles_flags_urls_and_paths() {
        use super::parse_cli_share_args;

        let empty = vec!["QuickShare+.exe".to_string(), "--background".to_string()];
        assert!(parse_cli_share_args(&empty).is_none());

        let with_url = vec![
            "QuickShare+.exe".to_string(),
            "--background".to_string(),
            "quickshareplus://share?text=hello+world".to_string(),
        ];
        let parsed = parse_cli_share_args(&with_url).expect("url handoff parsed");
        assert!(parsed.files.is_empty());
        assert_eq!(parsed.text.as_deref(), Some("hello world"));

        let tmp = std::env::temp_dir().join(format!("qsp-cli-test-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&tmp, b"ok").unwrap();
        let with_file = vec![
            "QuickShare+.exe".to_string(),
            tmp.to_string_lossy().into_owned(),
            "/definitely/does/not/exist-qsp".to_string(),
        ];
        let parsed_file = parse_cli_share_args(&with_file).expect("file handoff parsed");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(parsed_file.files, vec![tmp.to_string_lossy().into_owned()]);
        assert!(parsed_file.text.is_none());
    }

    fn handoff_url(path: &std::path::Path) -> tauri::Url {
        let mut url = tauri::Url::parse("quickshareplus://share").unwrap();
        url.query_pairs_mut()
            .append_pair("handoff", &path.to_string_lossy());
        url
    }

    #[test]
    fn share_link_never_touches_files_outside_the_handoff_folder() {
        use super::parse_opened_urls;

        let root = std::env::temp_dir().join(format!("qsp-link-{}", uuid::Uuid::new_v4()));
        let dir = root.join("QuickSharePlusHandoff");
        std::fs::create_dir_all(&dir).unwrap();
        let valid = r#"{"files":["/a/b.txt"],"text":"hi"}"#;
        let name = format!("handoff-{}.json", uuid::Uuid::new_v4());

        // Untouched: a user's file, the right name elsewhere, the wrong name in the folder,
        // and a correctly placed file that is not a handoff payload.
        let notes = root.join("notes.txt");
        let elsewhere = root.join(&name);
        let wrong_name = dir.join("handoff-notes.json");
        let not_payload = dir.join(format!("handoff-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(&notes, "keep me").unwrap();
        std::fs::write(&elsewhere, valid).unwrap();
        std::fs::write(&wrong_name, valid).unwrap();
        std::fs::write(&not_payload, "keep me").unwrap();
        for p in [&notes, &elsewhere, &wrong_name, &not_payload] {
            assert!(parse_opened_urls(&[handoff_url(p)]).is_none(), "{p:?}");
            assert!(p.exists(), "{p:?} must not be deleted");
        }

        // A symlink in the folder must not reach outside it.
        #[cfg(unix)]
        {
            let link = dir.join(format!("handoff-{}.json", uuid::Uuid::new_v4()));
            std::os::unix::fs::symlink(&notes, &link).unwrap();
            assert!(parse_opened_urls(&[handoff_url(&link)]).is_none());
            assert!(notes.exists());
        }

        let real = dir.join(&name);
        std::fs::write(&real, valid).unwrap();
        let parsed = parse_opened_urls(&[handoff_url(&real)]).expect("real handoff parses");
        assert_eq!(parsed.files, vec!["/a/b.txt".to_string()]);
        assert_eq!(parsed.text.as_deref(), Some("hi"));
        assert!(!real.exists(), "consumed handoff is removed");

        // Links may not name files directly.
        let direct = tauri::Url::parse("quickshareplus://share?file=/etc/hosts").unwrap();
        assert!(parse_opened_urls(&[direct]).is_none());
        let _ = std::fs::remove_dir_all(&root);
    }
}
