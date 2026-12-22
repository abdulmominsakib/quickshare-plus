//! Popover window placement and visibility helpers.

use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, Position};

use crate::state::{AppState, MutexExt, TrayRect};

pub const TRAY_ID: &str = "main-tray";
const POPOVER_LOGICAL_WIDTH: f64 = 392.0;
const POPOVER_FALLBACK_LOGICAL_HEIGHT: f64 = if cfg!(target_os = "windows") {
    544.0
} else {
    580.0
};
/// A tray click this soon after the popover was blur-hidden is the click that caused the blur.
const BLUR_TOGGLE_GRACE_MS: u64 = 350;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Remember the tray icon rect (converted to physical pixels).
pub fn remember_tray_rect(app: &AppHandle, rect: &tauri::Rect) -> TrayRect {
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(if cfg!(target_os = "macos") { 2.0 } else { 1.0 });
    let p = rect.position.to_physical::<f64>(scale);
    let s = rect.size.to_physical::<f64>(scale);
    let r = TrayRect {
        x: p.x,
        y: p.y,
        w: s.width,
        h: s.height,
    };
    *app.state::<AppState>().tray_rect.lock_safe() = Some(r);
    r
}

fn current_tray_rect(app: &AppHandle) -> Option<TrayRect> {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(Some(rect)) = tray.rect() {
            return Some(remember_tray_rect(app, &rect));
        }
    }
    *app.state::<AppState>().tray_rect.lock_safe()
}

fn monitor_for(app: &AppHandle, rect: Option<TrayRect>) -> Option<Monitor> {
    if let Some(r) = rect {
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        if let Ok(Some(m)) = app.monitor_from_point(cx, cy) {
            return Some(m);
        }
        if let Ok(mons) = app.available_monitors() {
            for m in mons {
                let (p, s) = (m.position(), m.size());
                if cx >= p.x as f64
                    && cx < (p.x + s.width as i32) as f64
                    && cy >= p.y as f64
                    && cy < (p.y + s.height as i32) as f64
                {
                    return Some(m);
                }
            }
        }
    }
    app.primary_monitor().ok().flatten()
}

/// Compute clamped physical-pixel top-left origin for the popover relative to the monitor work area
/// and tray icon rect. Handles top menu bars (macOS), bottom taskbars (Windows), and hidden/overflow
/// tray icons (`tray_rect == None`).
pub(crate) fn compute_popover_origin(
    work: (f64, f64, f64, f64),
    pop_size: (f64, f64),
    scale: f64,
    tray_rect: Option<TrayRect>,
    prefer_bottom_fallback: bool,
) -> (i32, i32) {
    let (wx, wy, ww, wh) = work;
    let (pop_w, pop_h) = pop_size;
    let margin = 8.0 * scale;

    let (mut x, mut y) = match tray_rect {
        Some(r) => {
            let cx = r.x + r.w / 2.0 - pop_w / 2.0;
            let ry = if r.y + r.h / 2.0 > wy + wh / 2.0 {
                // Bottom taskbar: open popover above the tray icon.
                r.y - pop_h - 8.0 * scale
            } else {
                // Top menu bar / taskbar: open popover below the tray icon.
                r.y + r.h + 6.0 * scale
            };
            (cx, ry)
        }
        None if prefer_bottom_fallback => (
            wx + ww - pop_w - 12.0 * scale,
            wy + wh - pop_h - 12.0 * scale,
        ),
        None => (wx + ww - pop_w - 16.0 * scale, wy + 4.0 * scale),
    };
    let max_x = (wx + ww - pop_w - margin).max(wx + margin);
    x = x.clamp(wx + margin, max_x);
    let max_y = (wy + wh - pop_h - margin).max(wy);
    let min_y = if prefer_bottom_fallback {
        wy + margin
    } else {
        wy
    };
    y = y.min(max_y).max(min_y);

    (x.round() as i32, y.round() as i32)
}

/// Place the popover anchored to the tray icon on the monitor that actually holds the icon,
/// using that monitor's scale factor and clamping inside its work area (both axes).
pub fn position_popover(app: &AppHandle, pop: &tauri::WebviewWindow) {
    let rect = current_tray_rect(app);
    let Some(mon) = monitor_for(app, rect) else {
        return;
    };
    let scale = mon.scale_factor();
    let work = mon.work_area();
    let work_tuple = (
        work.position.x as f64,
        work.position.y as f64,
        work.size.width as f64,
        work.size.height as f64,
    );

    let pop_w = POPOVER_LOGICAL_WIDTH * scale;
    let logical_h = match (pop.outer_size(), pop.scale_factor()) {
        (Ok(sz), Ok(sf)) if sf > 0.0 && sz.height > 0 => sz.height as f64 / sf,
        _ => POPOVER_FALLBACK_LOGICAL_HEIGHT,
    };
    let pop_h = logical_h * scale;

    let (x, y) = compute_popover_origin(
        work_tuple,
        (pop_w, pop_h),
        scale,
        rect,
        cfg!(target_os = "windows"),
    );

    let _ = pop.set_position(Position::Physical(PhysicalPosition::new(x, y)));
}

/// Popover fade-in length. Short, like a native menu-bar popover.
#[cfg(target_os = "macos")]
const FADE_IN_SECS: f64 = 0.14;

/// Tell the webview to play its (transform-only) entrance and, on macOS, put the
/// window at alpha 0 so the native blur, shadow and content all fade in together
/// instead of the material popping in first and the content animating inside it.
fn prepare_reveal(app: &AppHandle, pop: &tauri::WebviewWindow) {
    let _ = app.emit_to("popover", "qsp:popover-shown", ());
    #[cfg(target_os = "macos")]
    if let Some(win) = ns_window(pop) {
        win.setAlphaValue(0.0);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pop;
}

fn finish_reveal(pop: &tauri::WebviewWindow) {
    #[cfg(target_os = "macos")]
    if let Some(win) = ns_window(pop) {
        use objc2_app_kit::{NSAnimatablePropertyContainer, NSAnimationContext};
        NSAnimationContext::beginGrouping();
        NSAnimationContext::currentContext().setDuration(FADE_IN_SECS);
        win.animator().setAlphaValue(1.0);
        NSAnimationContext::endGrouping();
    }
    #[cfg(not(target_os = "macos"))]
    let _ = pop;
}

#[cfg(target_os = "macos")]
fn ns_window(pop: &tauri::WebviewWindow) -> Option<&objc2_app_kit::NSWindow> {
    let ptr = pop.ns_window().ok()?;
    // SAFETY: Tauri returns the live NSWindow backing this webview window; it outlives
    // this call, and every caller runs on the main thread.
    unsafe { (ptr as *const objc2_app_kit::NSWindow).as_ref() }
}

/// Hide any app window. Every hide goes through here: on Windows, tao skips
/// `hide()` whenever it believes the window is already hidden, so make sure natively too.
/// Call on the main thread.
pub fn hide_window(win: &tauri::Window) {
    let _ = win.hide();
    #[cfg(target_os = "windows")]
    crate::win_platform::force_hide(win);
}

/// Position, show and focus the popover.
pub fn show_popover(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let app = &handle;
        let Some(pop) = app.get_webview_window("popover") else {
            return;
        };
        app.state::<AppState>()
            .popover_passive
            .store(false, Ordering::SeqCst);
        position_popover(app, &pop);
        prepare_reveal(app, &pop);
        #[cfg(target_os = "macos")]
        {
            let main_visible = app
                .get_webview_window("main")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            if !main_visible {
                let _ = app.show();
            }
        }
        let _ = pop.show();
        let _ = pop.set_focus();
        finish_reveal(&pop);
    });
}

/// Position and show the popover WITHOUT activating the app or taking keyboard focus.
/// Used for incoming-request attention so a request never swallows the user's typing.
/// The window is briefly made non-focusable so `show()` orders it front without making it
/// key, then made focusable again so a click on it works normally.
pub fn show_popover_passive(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let app = &handle;
        let Some(pop) = app.get_webview_window("popover") else {
            return;
        };
        position_popover(app, &pop);
        if pop.is_visible().unwrap_or(false) {
            return;
        }
        app.state::<AppState>()
            .popover_passive
            .store(true, Ordering::SeqCst);
        prepare_reveal(app, &pop);
        #[cfg(target_os = "windows")]
        crate::win_platform::show_window_no_activate(&pop);
        #[cfg(not(target_os = "windows"))]
        {
            let _ = pop.set_focusable(false);
            let _ = pop.show();
            let _ = pop.set_focusable(true);
        }
        finish_reveal(&pop);
    });
}

/// Tray click: toggle, without the blur-then-reopen race.
pub fn toggle_popover(app: &AppHandle) {
    let Some(pop) = app.get_webview_window("popover") else {
        return;
    };
    let st = app.state::<AppState>();
    if pop.is_visible().unwrap_or(false) {
        if st.has_pending_incoming() {
            // Pinned while a request is pending: never close it from the tray.
            // `show()` first: tao ignores focus requests for windows it thinks are hidden.
            let _ = pop.show();
            let _ = pop.set_focus();
        } else {
            hide_window(&pop.as_ref().window());
        }
        return;
    }
    let since_blur = now_ms().saturating_sub(st.last_blur_hide_ms.load(Ordering::SeqCst));
    if since_blur < BLUR_TOGGLE_GRACE_MS {
        // The mouse-down of this very click blurred (and hid) the popover: treat as "close".
        return;
    }
    show_popover(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_popover_origin_handles_top_bar_bottom_taskbar_and_overflow() {
        // macOS top menu bar (2x retina, 1440x900 logical -> 2880x1800 physical, work starts at y=50)
        let (x, y) = compute_popover_origin(
            (0.0, 50.0, 2880.0, 1750.0),
            (784.0, 1160.0),
            2.0,
            Some(TrayRect {
                x: 2400.0,
                y: 0.0,
                w: 44.0,
                h: 44.0,
            }),
            false,
        );
        assert_eq!(x, 2030);
        assert_eq!(y, 56);

        // Windows bottom taskbar (1x, 1920x1080 screen, taskbar height 48 -> work area 1920x1032)
        let (wx, wy) = compute_popover_origin(
            (0.0, 0.0, 1920.0, 1032.0),
            (392.0, 580.0),
            1.0,
            Some(TrayRect {
                x: 1700.0,
                y: 1036.0,
                w: 24.0,
                h: 40.0,
            }),
            true,
        );
        assert_eq!(wx, 1516);
        assert_eq!(wy, 444);

        // Windows overflow tray (no tray rect) anchors bottom-right of work area
        let (fx, fy) = compute_popover_origin((0.0, 0.0, 1920.0, 1032.0), (392.0, 580.0), 1.0, None, true);
        assert_eq!(fx, 1516);
        assert_eq!(fy, 440);
    }
}
