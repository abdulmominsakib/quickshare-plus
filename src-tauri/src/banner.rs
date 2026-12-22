//! AirDrop-style floating completion notification banner for macOS.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
#[cfg(target_os = "macos")]
use std::time::Duration;

use qsp_core::{CompletedTransfer, DeviceType, TextKind};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, Position};

use crate::state::{AppState, MutexExt, TrayRect};

pub const BANNER_WINDOW_LABEL: &str = "notification";
const BANNER_LOGICAL_WIDTH: f64 = 388.0;
const BANNER_LOGICAL_HEIGHT: f64 = 134.0;
#[cfg(target_os = "macos")]
const FADE_IN_SECS: f64 = 0.18;
#[cfg(target_os = "macos")]
const FADE_OUT_SECS: f64 = 0.16;
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MAX_THUMB_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionBanner {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub device_name: String,
    pub device_type: DeviceType,
    pub saved_paths: Vec<PathBuf>,
    pub text_content: Option<String>,
    pub text_kind: Option<TextKind>,
    pub text_is_sensitive: bool,
    pub auto_copied: bool,
    pub thumbnail_data_url: Option<String>,
    pub media_kind: String, // "photo" | "video" | "audio" | "pdf" | "archive" | "url" | "text" | "file"
    pub item_count: usize,
}

pub(crate) fn classify_ext(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some(
            "jpg" | "jpeg" | "png" | "heic" | "heif" | "webp" | "gif" | "bmp" | "tif" | "tiff"
            | "avif" | "dng" | "raw" | "cr2" | "nef" | "arw",
        ) => "photo",
        Some("mp4" | "mov" | "m4v" | "mkv" | "webm" | "avi" | "3gp") => "video",
        Some("mp3" | "m4a" | "wav" | "flac" | "aac" | "ogg" | "opus") => "audio",
        Some("pdf") => "pdf",
        Some("zip" | "tar" | "gz" | "bz2" | "xz" | "7z" | "rar" | "dmg") => "archive",
        _ => "file",
    }
}

pub(crate) fn is_image_path(path: &Path) -> bool {
    classify_ext(path) == "photo"
}

pub fn build_banner(
    completed: &CompletedTransfer,
    thumbnail_data_url: Option<String>,
) -> CompletionBanner {
    let (title, subtitle, media_kind, item_count) = if !completed.saved_paths.is_empty() {
        let count = completed.saved_paths.len();
        let first = &completed.saved_paths[0];
        let first_kind = classify_ext(first);
        let subtitle = if count == 1 {
            match first_kind {
                "photo" => format!("Received a photo from {}", completed.device_name),
                "video" => format!("Received a video from {}", completed.device_name),
                "audio" => format!("Received audio from {}", completed.device_name),
                _ => {
                    let name = first
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "a file".into());
                    format!("Received {name} from {}", completed.device_name)
                }
            }
        } else {
            let all_same = completed
                .saved_paths
                .iter()
                .all(|p| classify_ext(p) == first_kind);
            if all_same && first_kind == "photo" {
                format!("Received {count} photos from {}", completed.device_name)
            } else if all_same && first_kind == "video" {
                format!("Received {count} videos from {}", completed.device_name)
            } else {
                format!("Received {count} items from {}", completed.device_name)
            }
        };
        (
            "QuickShare+ Complete".to_string(),
            subtitle,
            first_kind.to_string(),
            count,
        )
    } else if completed.text_content.is_some() {
        let is_url = completed.text_kind == Some(TextKind::Url);
        let title = if completed.auto_copied {
            "QuickShare+ Copied"
        } else {
            "QuickShare+ Complete"
        };
        let subtitle = if is_url {
            format!("Received a link from {}", completed.device_name)
        } else if completed.text_is_sensitive && !completed.auto_copied {
            format!("Received sensitive text from {}", completed.device_name)
        } else if completed.auto_copied {
            format!("Copied text from {}", completed.device_name)
        } else {
            format!("Received text from {}", completed.device_name)
        };
        (
            title.to_string(),
            subtitle,
            if is_url { "url" } else { "text" }.to_string(),
            1,
        )
    } else {
        (
            "QuickShare+ Complete".to_string(),
            format!("Received from {}", completed.device_name),
            "file".to_string(),
            0,
        )
    };

    CompletionBanner {
        id: completed.transfer_id.clone(),
        title,
        subtitle,
        device_name: completed.device_name.clone(),
        device_type: completed.device_type,
        saved_paths: completed.saved_paths.clone(),
        text_content: completed.text_content.clone(),
        text_kind: completed.text_kind,
        text_is_sensitive: completed.text_is_sensitive,
        auto_copied: completed.auto_copied,
        thumbnail_data_url,
        media_kind,
        item_count,
    }
}

#[cfg(target_os = "macos")]
fn generate_thumbnail_data_url(path: &Path) -> Option<String> {
    use base64::Engine as _;
    use std::process::{Command, Stdio};

    if !path.is_file() {
        return None;
    }

    let kind = classify_ext(path);
    if !matches!(kind, "photo" | "video" | "pdf") {
        return None;
    }

    let unique = uuid::Uuid::new_v4();

    if kind == "photo" {
        let tmp_jpg = std::env::temp_dir().join(format!("qsp-thumb-{unique}.jpg"));
        let status = Command::new("/usr/bin/sips")
            .args(["-Z", "160", "-s", "format", "jpeg", "-s", "formatOptions", "82"])
            .arg(path)
            .arg("--out")
            .arg(&tmp_jpg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();

        let encoded = if status.is_ok_and(|s| s.success()) {
            std::fs::read(&tmp_jpg).ok().and_then(|bytes| {
                if !bytes.is_empty() && bytes.len() <= MAX_THUMB_BYTES {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    Some(format!("data:image/jpeg;base64,{b64}"))
                } else {
                    None
                }
            })
        } else {
            None
        };
        let _ = std::fs::remove_file(&tmp_jpg);
        if encoded.is_some() {
            return encoded;
        }
    }

    let tmp_dir = std::env::temp_dir().join(format!("qsp-ql-{unique}"));
    if std::fs::create_dir_all(&tmp_dir).is_err() {
        return None;
    }

    let status = Command::new("/usr/bin/qlmanage")
        .args(["-t", "-s", "160", "-o"])
        .arg(&tmp_dir)
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();

    let encoded = if status.is_ok_and(|s| s.success()) {
        std::fs::read_dir(&tmp_dir).ok().and_then(|entries| {
            entries.flatten().find_map(|entry| {
                let p = entry.path();
                let is_png = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"));
                if !is_png {
                    return None;
                }
                let bytes = std::fs::read(&p).ok()?;
                if bytes.is_empty() || bytes.len() > MAX_THUMB_BYTES {
                    return None;
                }
                let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                Some(format!("data:image/png;base64,{b64}"))
            })
        })
    } else {
        None
    };

    let _ = std::fs::remove_dir_all(&tmp_dir);
    encoded
}

#[cfg(target_os = "windows")]
fn generate_thumbnail_data_url(path: &Path) -> Option<String> {
    use base64::Engine as _;
    use image::codecs::jpeg::JpegEncoder;
    use std::io::Cursor;

    if !path.is_file() {
        return None;
    }

    let kind = classify_ext(path);
    if !matches!(kind, "photo" | "video" | "pdf") {
        return None;
    }

    if let Some(jpeg) = crate::win_platform::shell_thumbnail_jpeg(path, 160, MAX_THUMB_BYTES) {
        let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
        return Some(format!("data:image/jpeg;base64,{b64}"));
    }

    if kind == "photo" {
        if let Ok(img) = image::open(path) {
            let thumb = img.thumbnail(160, 160).to_rgb8();
            let mut jpeg = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg), 82);
            if encoder
                .encode(
                    thumb.as_raw(),
                    thumb.width(),
                    thumb.height(),
                    image::ColorType::Rgb8.into(),
                )
                .is_ok()
                && !jpeg.is_empty()
                && jpeg.len() <= MAX_THUMB_BYTES
            {
                let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
                return Some(format!("data:image/jpeg;base64,{b64}"));
            }
        }
    }

    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn generate_thumbnail_data_url(_path: &Path) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn ns_window(win: &tauri::WebviewWindow) -> Option<&objc2_app_kit::NSWindow> {
    let ptr = win.ns_window().ok()?;
    // SAFETY: Tauri returns the live NSWindow backing this webview window; it outlives
    // this call, and every caller runs on the main thread.
    unsafe { (ptr as *const objc2_app_kit::NSWindow).as_ref() }
}

#[cfg(target_os = "macos")]
fn apply_macos_window_props(win: &tauri::WebviewWindow) {
    use objc2_app_kit::{NSStatusWindowLevel, NSWindowCollectionBehavior};
    if let Some(ns_win) = ns_window(win) {
        ns_win.setLevel(NSStatusWindowLevel);
        ns_win.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }
}

pub fn configure_banner_window(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        #[cfg(target_os = "macos")]
        if let Some(win) = handle.get_webview_window(BANNER_WINDOW_LABEL) {
            apply_macos_window_props(&win);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = handle;
    });
}

fn monitor_for(app: &AppHandle, rect: Option<TrayRect>) -> Option<Monitor> {
    if let Some(r) = rect {
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        if let Ok(Some(m)) = app.monitor_from_point(cx, cy) {
            return Some(m);
        }
    }
    app.primary_monitor().ok().flatten()
}

fn position_banner(app: &AppHandle, win: &tauri::WebviewWindow) {
    let rect = *app.state::<AppState>().tray_rect.lock_safe();
    let Some(mon) = monitor_for(app, rect) else {
        return;
    };
    let scale = mon.scale_factor();
    let work = mon.work_area();
    let (wx, wy) = (work.position.x as f64, work.position.y as f64);
    let (ww, wh) = (work.size.width as f64, work.size.height as f64);

    let win_w = BANNER_LOGICAL_WIDTH * scale;
    let win_h = BANNER_LOGICAL_HEIGHT * scale;
    let right_margin = 14.0 * scale;

    let min_x = wx + 8.0 * scale;
    let max_x = (wx + ww - win_w - right_margin).max(min_x);
    let x = max_x;

    let y = if cfg!(target_os = "windows") {
        // Bottom-right above the taskbar to match native Windows toast notifications.
        (wy + wh - win_h - 12.0 * scale).max(wy)
    } else {
        let top_margin = 12.0 * scale;
        let max_y = (wy + wh - win_h - 8.0 * scale).max(wy);
        (wy + top_margin).clamp(wy, max_y)
    };

    let _ = win.set_position(Position::Physical(PhysicalPosition::new(
        x.round() as i32,
        y.round() as i32,
    )));
}

pub fn show_banner(app: &AppHandle, banner: CompletionBanner) {
    let st = app.state::<AppState>();
    st.banner_gen.fetch_add(1, Ordering::SeqCst);
    *st.active_banner.lock_safe() = Some(banner.clone());

    let _ = app.emit_to(BANNER_WINDOW_LABEL, "qsp:banner-show", &banner);

    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(win) = handle.get_webview_window(BANNER_WINDOW_LABEL) else {
            return;
        };
        #[cfg(target_os = "macos")]
        apply_macos_window_props(&win);
        position_banner(&handle, &win);

        let was_visible = win.is_visible().unwrap_or(false);
        if !was_visible {
            #[cfg(target_os = "macos")]
            if let Some(ns_win) = ns_window(&win) {
                ns_win.setAlphaValue(0.0);
            }
            #[cfg(target_os = "windows")]
            crate::win_platform::show_window_no_activate(&win);
            #[cfg(not(target_os = "windows"))]
            {
                let _ = win.set_focusable(false);
                let _ = win.show();
                let _ = win.set_focusable(true);
            }
            #[cfg(target_os = "macos")]
            if let Some(ns_win) = ns_window(&win) {
                use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext};
                NSAnimationContext::beginGrouping();
                NSAnimationContext::currentContext().setDuration(FADE_IN_SECS);
                ns_win.animator().setAlphaValue(1.0);
                NSAnimationContext::endGrouping();
            }
        } else {
            #[cfg(target_os = "macos")]
            if let Some(ns_win) = ns_window(&win) {
                use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext};
                NSAnimationContext::beginGrouping();
                NSAnimationContext::currentContext().setDuration(FADE_IN_SECS);
                ns_win.animator().setAlphaValue(1.0);
                NSAnimationContext::endGrouping();
            }
        }
    });
}

pub fn hide_banner(app: &AppHandle) {
    let gen = app
        .state::<AppState>()
        .banner_gen
        .fetch_add(1, Ordering::SeqCst)
        + 1;
    *app.state::<AppState>().active_banner.lock_safe() = None;

    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(win) = handle.get_webview_window(BANNER_WINDOW_LABEL) else {
            return;
        };
        if !win.is_visible().unwrap_or(false) {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if let Some(ns_win) = ns_window(&win) {
                use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext};
                NSAnimationContext::beginGrouping();
                NSAnimationContext::currentContext().setDuration(FADE_OUT_SECS);
                ns_win.animator().setAlphaValue(0.0);
                NSAnimationContext::endGrouping();
            }
            let hide_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(Duration::from_millis(180)).await;
                if hide_handle.state::<AppState>().banner_gen.load(Ordering::SeqCst) == gen {
                    let inner = hide_handle.clone();
                    let _ = hide_handle.run_on_main_thread(move || {
                        if inner.state::<AppState>().banner_gen.load(Ordering::SeqCst) == gen {
                            if let Some(w) = inner.get_webview_window(BANNER_WINDOW_LABEL) {
                                crate::popover::hide_window(&w.as_ref().window());
                            }
                        }
                    });
                }
            });
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = gen;
            crate::popover::hide_window(&win.as_ref().window());
        }
    });
}

pub fn present_completed(app: AppHandle, completed: CompletedTransfer) {
    tauri::async_runtime::spawn(async move {
        let thumb = if let Some(first_path) = completed.saved_paths.first().cloned() {
            tokio::task::spawn_blocking(move || generate_thumbnail_data_url(&first_path))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let banner = build_banner(&completed, thumb);
        show_banner(&app, banner);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use qsp_core::TransferDirection;

    fn sample_completed() -> CompletedTransfer {
        CompletedTransfer {
            transfer_id: "t-1".into(),
            direction: TransferDirection::Inbound,
            device_name: "Pixel 9 Pro".into(),
            device_type: DeviceType::Phone,
            saved_paths: Vec::new(),
            text_content: None,
            text_kind: None,
            text_is_sensitive: false,
            qr_verified: false,
            auto_copied: false,
            total_bytes: 1024,
            average_bps: 1024,
            duration_ms: 100,
            peer_fingerprint: "dev:abc".into(),
        }
    }

    #[test]
    fn classify_ext_detects_media_types() {
        assert_eq!(classify_ext(Path::new("/a/photo.HEIC")), "photo");
        assert_eq!(classify_ext(Path::new("/a/raw.dng")), "photo");
        assert_eq!(classify_ext(Path::new("/a/clip.MOV")), "video");
        assert_eq!(classify_ext(Path::new("/a/song.flac")), "audio");
        assert_eq!(classify_ext(Path::new("/a/doc.pdf")), "pdf");
        assert_eq!(classify_ext(Path::new("/a/pack.zip")), "archive");
        assert_eq!(classify_ext(Path::new("/a/notes.txt")), "file");
        assert_eq!(classify_ext(Path::new("/a/noext")), "file");
        assert!(is_image_path(Path::new("/a/img.jpg")));
        assert!(!is_image_path(Path::new("/a/vid.mp4")));
    }

    #[test]
    fn build_banner_single_photo() {
        let mut c = sample_completed();
        c.saved_paths = vec![PathBuf::from("/tmp/IMG_001.jpg")];
        let b = build_banner(&c, Some("data:image/jpeg;base64,AAA".into()));
        assert_eq!(b.title, "QuickShare+ Complete");
        assert_eq!(b.subtitle, "Received a photo from Pixel 9 Pro");
        assert_eq!(b.media_kind, "photo");
        assert_eq!(b.item_count, 1);
        assert!(b.thumbnail_data_url.is_some());
    }

    #[test]
    fn build_banner_multiple_photos() {
        let mut c = sample_completed();
        c.saved_paths = vec![
            PathBuf::from("/tmp/a.jpg"),
            PathBuf::from("/tmp/b.png"),
            PathBuf::from("/tmp/c.heic"),
        ];
        let b = build_banner(&c, None);
        assert_eq!(b.subtitle, "Received 3 photos from Pixel 9 Pro");
        assert_eq!(b.media_kind, "photo");
        assert_eq!(b.item_count, 3);
    }

    #[test]
    fn build_banner_single_video() {
        let mut c = sample_completed();
        c.saved_paths = vec![PathBuf::from("/tmp/clip.mp4")];
        let b = build_banner(&c, None);
        assert_eq!(b.subtitle, "Received a video from Pixel 9 Pro");
        assert_eq!(b.media_kind, "video");
    }

    #[test]
    fn build_banner_single_pdf() {
        let mut c = sample_completed();
        c.saved_paths = vec![PathBuf::from("/tmp/Invoice.pdf")];
        let b = build_banner(&c, None);
        assert_eq!(b.subtitle, "Received Invoice.pdf from Pixel 9 Pro");
        assert_eq!(b.media_kind, "pdf");
    }

    #[test]
    fn build_banner_mixed_items() {
        let mut c = sample_completed();
        c.saved_paths = vec![
            PathBuf::from("/tmp/a.jpg"),
            PathBuf::from("/tmp/b.pdf"),
        ];
        let b = build_banner(&c, None);
        assert_eq!(b.subtitle, "Received 2 items from Pixel 9 Pro");
        assert_eq!(b.item_count, 2);
    }

    #[test]
    fn build_banner_url_and_text_variants() {
        let mut url_c = sample_completed();
        url_c.text_content = Some("https://example.com".into());
        url_c.text_kind = Some(TextKind::Url);
        let url_b = build_banner(&url_c, None);
        assert_eq!(url_b.title, "QuickShare+ Complete");
        assert_eq!(url_b.subtitle, "Received a link from Pixel 9 Pro");
        assert_eq!(url_b.media_kind, "url");

        let mut plain_c = sample_completed();
        plain_c.text_content = Some("hello".into());
        plain_c.text_kind = Some(TextKind::Plain);
        let plain_b = build_banner(&plain_c, None);
        assert_eq!(plain_b.title, "QuickShare+ Complete");
        assert_eq!(plain_b.subtitle, "Received text from Pixel 9 Pro");
        assert_eq!(plain_b.media_kind, "text");

        let mut auto_c = sample_completed();
        auto_c.text_content = Some("hello".into());
        auto_c.text_kind = Some(TextKind::Plain);
        auto_c.auto_copied = true;
        let auto_b = build_banner(&auto_c, None);
        assert_eq!(auto_b.title, "QuickShare+ Copied");
        assert_eq!(auto_b.subtitle, "Copied text from Pixel 9 Pro");
        assert!(auto_b.auto_copied);

        let mut sens_c = sample_completed();
        sens_c.text_content = Some("123456".into());
        sens_c.text_kind = Some(TextKind::Plain);
        sens_c.text_is_sensitive = true;
        let sens_b = build_banner(&sens_c, None);
        assert_eq!(sens_b.title, "QuickShare+ Complete");
        assert_eq!(sens_b.subtitle, "Received sensitive text from Pixel 9 Pro");
        assert!(sens_b.text_is_sensitive);
    }
}
