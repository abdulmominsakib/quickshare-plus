//! App updates from GitHub Releases.
//!
//! One check runs for the whole app and its result is broadcast to every window. Updates are
//! found automatically but only installed when the user asks, and never during a transfer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Error as UpdaterError, Update, UpdaterExt};

use crate::state::{AppState, MutexExt, RwLockExt};

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(8);
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
/// Longest silence during a download before it fails (the download itself has no time limit).
const STALL_TIMEOUT: Duration = Duration::from_secs(30);
/// Debug builds only: check this URL instead of GitHub (see `release_to_github.sh --help`).
#[cfg(debug_assertions)]
const ENDPOINT_OVERRIDE_ENV: &str = "QSP_UPDATE_ENDPOINT";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    /// Downloaded; waiting for running transfers to end.
    Waiting,
    Installing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// False when something else updates the app (Microsoft Store).
    pub supported: bool,
    pub current_version: String,
    pub phase: UpdatePhase,
    /// The newer version, once one is known.
    pub version: Option<String>,
    pub percent: u8,
    /// Why the last user-requested check or install failed.
    pub error: Option<String>,
}

pub struct UpdateManager {
    status: Mutex<UpdateStatus>,
    update: Mutex<Option<Update>>,
    /// Held for the length of a check or an install, so they never overlap.
    busy: AtomicBool,
}

/// Clears the busy flag however the operation ends.
struct BusyGuard<'a>(&'a AtomicBool);

impl<'a> BusyGuard<'a> {
    fn acquire(flag: &'a AtomicBool) -> Option<Self> {
        // `then`, not `then_some`: a guard built for a refused attempt would release the flag.
        (!flag.swap(true, Ordering::SeqCst)).then(|| Self(flag))
    }
}

impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

impl UpdateManager {
    pub fn new() -> Self {
        Self {
            status: Mutex::new(UpdateStatus {
                supported: updates_supported(),
                current_version: env!("CARGO_PKG_VERSION").into(),
                phase: UpdatePhase::Idle,
                version: None,
                percent: 0,
                error: None,
            }),
            update: Mutex::new(None),
            busy: AtomicBool::new(false),
        }
    }

    fn snapshot(&self) -> UpdateStatus {
        self.status.lock_safe().clone()
    }
}

/// Microsoft Store packages are updated by the Store; the installer from GitHub would add a
/// second copy of the app next to the packaged one.
fn updates_supported() -> bool {
    #[cfg(target_os = "windows")]
    return !crate::win_platform::is_packaged();
    #[cfg(target_os = "macos")]
    return true;
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    false
}

fn set_status(app: &AppHandle, change: impl FnOnce(&mut UpdateStatus)) -> UpdateStatus {
    let next = {
        let manager = app.state::<UpdateManager>();
        let mut status = manager.status.lock_safe();
        change(&mut status);
        status.clone()
    };
    let _ = app.emit("qsp:update-status", &next);
    next
}

/// Look for a newer release. `Ok(None)` also covers a release that has no build for this
/// platform (yet).
async fn fetch_update(app: &AppHandle) -> Result<Option<Update>, UpdaterError> {
    let builder = app
        .updater_builder()
        .timeout(CHECK_TIMEOUT)
        .configure_client(|client| client.read_timeout(STALL_TIMEOUT));
    #[cfg(debug_assertions)]
    let builder = match std::env::var(ENDPOINT_OVERRIDE_ENV) {
        Ok(raw) => builder.endpoints(vec![raw.parse()?])?,
        Err(_) => builder,
    };
    // Windows only: the installer takes over from here and the process exits without
    // `RunEvent::Exit`, so say goodbye to peers and take the tray icon away first. The installer
    // can still fail to start, so do nothing here that `resume_after_failed_install` can't undo.
    let handle = app.clone();
    let builder = builder.on_before_exit(move || {
        handle.state::<AppState>().manager.stop_advertising();
        set_tray_visible(&handle, false);
    });
    match builder.build()?.check().await {
        Err(UpdaterError::TargetNotFound(_) | UpdaterError::TargetsNotFound(_)) => Ok(None),
        other => other,
    }
}

fn set_tray_visible(app: &AppHandle, visible: bool) {
    if let Some(tray) = app.tray_by_id(crate::popover::TRAY_ID) {
        if let Err(e) = tray.set_visible(visible) {
            tracing::warn!("could not change the tray icon: {e}");
        }
    }
}

/// The installer did not start (blocked by antivirus or policy, say): keep running as before.
#[cfg(target_os = "windows")]
fn resume_after_failed_install(app: &AppHandle) {
    set_tray_visible(app, true);
    if let Err(e) = app.state::<AppState>().manager.refresh_advertising() {
        tracing::warn!("could not become visible again after a failed update: {e}");
    }
}

async fn check(app: &AppHandle, user_requested: bool) -> UpdateStatus {
    let manager = app.state::<UpdateManager>();
    if !manager.snapshot().supported {
        return manager.snapshot();
    }
    let Some(_busy) = BusyGuard::acquire(&manager.busy) else {
        return manager.snapshot();
    };
    let before = manager.snapshot();
    if user_requested {
        set_status(app, |s| {
            s.phase = UpdatePhase::Checking;
            s.error = None;
        });
    }
    match fetch_update(app).await {
        Ok(found) => {
            let version = found.as_ref().map(|u| u.version.clone());
            *manager.update.lock_safe() = found;
            set_status(app, |s| {
                s.phase = if version.is_some() {
                    UpdatePhase::Available
                } else {
                    UpdatePhase::UpToDate
                };
                s.version = version;
                s.error = None;
            })
        }
        Err(e) => {
            tracing::warn!("update check failed: {e}");
            // Keep offering an update found earlier.
            set_status(app, |s| {
                s.phase = before.phase;
                if user_requested {
                    s.error = Some(
                        "Couldn't check for updates. Check your internet connection and try again."
                            .into(),
                    );
                }
            })
        }
    }
}

fn transfer_running(app: &AppHandle) -> bool {
    app.state::<AppState>().transfer_running()
}

async fn wait_for_transfers(app: &AppHandle) {
    if !transfer_running(app) {
        return;
    }
    set_status(app, |s| s.phase = UpdatePhase::Waiting);
    while transfer_running(app) {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn download_and_install(app: &AppHandle, update: Update) -> Result<(), UpdaterError> {
    set_status(app, |s| {
        s.phase = UpdatePhase::Downloading;
        s.percent = 0;
        s.error = None;
    });
    let mut received = 0u64;
    let mut shown = 0u8;
    let bytes = update
        .download(
            |chunk, total| {
                received += chunk as u64;
                let percent = download_percent(received, total);
                if percent != shown {
                    shown = percent;
                    set_status(app, |s| s.percent = percent);
                }
            },
            || {},
        )
        .await?;

    wait_for_transfers(app).await;
    set_status(app, |s| s.phase = UpdatePhase::Installing);
    // Blocks on disk work, and on macOS possibly on an administrator prompt. On Windows this
    // starts the installer and exits the app.
    let installed = tauri::async_runtime::spawn_blocking(move || update.install(bytes))
        .await
        .map_err(UpdaterError::Tauri)
        .and_then(|res| res);
    #[cfg(target_os = "windows")]
    if installed.is_err() {
        let handle = app.clone();
        // Waits for the network, so not on the async runtime.
        let _ = tauri::async_runtime::spawn_blocking(move || resume_after_failed_install(&handle))
            .await;
    }
    installed?;

    // A transfer may have started while installing; the old version keeps running until then.
    wait_for_transfers(app).await;
    app.request_restart();
    Ok(())
}

fn download_percent(received: u64, total: Option<u64>) -> u8 {
    match total {
        Some(total) if total > 0 => (received.saturating_mul(100) / total).min(100) as u8,
        _ => 0,
    }
}

/// Check shortly after launch and then every few hours, unless turned off in Settings.
pub fn spawn_auto_check(app: AppHandle) {
    // Development builds would otherwise offer to replace themselves.
    #[cfg(debug_assertions)]
    if std::env::var_os(ENDPOINT_OVERRIDE_ENV).is_none() {
        return;
    }
    if !app.state::<UpdateManager>().snapshot().supported {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            let enabled = app
                .state::<AppState>()
                .settings
                .read_safe()
                .auto_check_updates;
            if enabled {
                check(&app, false).await;
            }
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
}

#[tauri::command]
pub fn get_update_status(manager: State<'_, UpdateManager>) -> UpdateStatus {
    manager.snapshot()
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> UpdateStatus {
    check(&app, true).await
}

/// Download the available update, install it and restart into it.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    let manager = app.state::<UpdateManager>();
    let Some(busy) = BusyGuard::acquire(&manager.busy) else {
        return Ok(()); // Already checking or installing; the status shows it.
    };
    let Some(update) = manager.update.lock_safe().clone() else {
        return Err("No update is available.".into());
    };
    if let Err(e) = download_and_install(&app, update).await {
        tracing::error!("update failed: {e}");
        let message = "Couldn't install the update. Try again, or download it from the release page.";
        set_status(&app, |s| {
            s.phase = UpdatePhase::Available;
            s.error = Some(message.into());
        });
        return Err(message.into());
    }
    // The restart is under way: keep further checks and installs out.
    std::mem::forget(busy);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_bounded_and_survives_a_missing_length() {
        assert_eq!(download_percent(0, Some(200)), 0);
        assert_eq!(download_percent(50, Some(200)), 25);
        assert_eq!(download_percent(500, Some(200)), 100);
        assert_eq!(download_percent(500, Some(0)), 0);
        assert_eq!(download_percent(500, None), 0);
    }

    #[test]
    fn busy_guard_excludes_and_releases() {
        let flag = AtomicBool::new(false);
        let guard = BusyGuard::acquire(&flag).expect("free");
        assert!(BusyGuard::acquire(&flag).is_none());
        // A refused attempt must not release the holder's flag.
        assert!(BusyGuard::acquire(&flag).is_none());
        drop(guard);
        assert!(BusyGuard::acquire(&flag).is_some());
    }
}
