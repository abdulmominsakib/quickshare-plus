//! Short UI sounds, played natively by the backend (non-blocking, debounced).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::path::BaseDirectory;
use tauri::{AppHandle, Manager};

use crate::state::{AppState, MutexExt};

pub const SOUND_NAMES: [&str; 5] = ["incoming", "sent", "received", "failed", "copied"];
const DEBOUNCE: Duration = Duration::from_millis(300);

fn last_played() -> &'static Mutex<HashMap<&'static str, Instant>> {
    static LAST: OnceLock<Mutex<HashMap<&'static str, Instant>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonical(name: &str) -> Option<&'static str> {
    SOUND_NAMES.iter().copied().find(|n| *n == name)
}

fn resolve(app: &AppHandle, name: &str) -> Option<PathBuf> {
    let rel = format!("sounds/{name}.wav");
    if let Ok(p) = app.path().resolve(&rel, BaseDirectory::Resource) {
        if p.exists() {
            return Some(p);
        }
    }
    // Dev fallback: read straight from the source tree.
    let dev = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(&rel);
    dev.exists().then_some(dev)
}

fn play_now(app: &AppHandle, name: &'static str) {
    {
        let mut last = last_played().lock_safe();
        let now = Instant::now();
        if let Some(prev) = last.get(name) {
            if now.duration_since(*prev) < DEBOUNCE {
                return;
            }
        }
        last.insert(name, now);
    }
    let Some(path) = resolve(app, name) else {
        tracing::warn!("sound '{name}' not found");
        return;
    };
    #[cfg(target_os = "macos")]
    {
        match std::process::Command::new("/usr/bin/afplay")
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            Ok(mut child) => {
                // Reap the child without blocking the caller.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
            }
            Err(e) => tracing::warn!("failed to spawn afplay: {e}"),
        }
    }
    #[cfg(target_os = "windows")]
    {
        crate::win_platform::play_wav_async(&path);
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let _ = path;
}

/// Play a sound if the user has sounds enabled.
pub fn play(app: &AppHandle, name: &str) {
    let Some(name) = canonical(name) else { return };
    if app.state::<AppState>().sound_enabled() {
        play_now(app, name);
    }
}

/// Play regardless of the `sound_enabled` setting (settings preview).
pub fn preview(app: &AppHandle, name: &str) -> Result<(), String> {
    let name = canonical(name).ok_or_else(|| format!("Unknown sound '{name}'"))?;
    play_now(app, name);
    Ok(())
}
