//! Popover window placement and visibility helpers.

use std::sync::atomic::Ordering;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::{AppHandle, Manager, Monitor, PhysicalPosition, Position};

use crate::state::{AppState, MutexExt, TrayRect};

pub const TRAY_ID: &str = "main-tray";
const POPOVER_LOGICAL_WIDTH: f64 = 392.0;
const POPOVER_FALLBACK_LOGICAL_HEIGHT: f64 = 580.0;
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
        .unwrap_or(2.0);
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

/// Place the popover under the tray icon on the monitor that actually holds the icon,
/// using that monitor's scale factor and clamping inside its work area (both axes).
pub fn position_popover(app: &AppHandle, pop: &tauri::WebviewWindow) {
    let rect = current_tray_rect(app);
    let Some(mon) = monitor_for(app, rect) else {
        return;
    };
    let scale = mon.scale_factor();
    let work = mon.work_area();
    let (wx, wy) = (work.position.x as f64, work.position.y as f64);
    let (ww, wh) = (work.size.width as f64, work.size.height as f64);

    let pop_w = POPOVER_LOGICAL_WIDTH * scale;
    let logical_h = match (pop.outer_size(), pop.scale_factor()) {
        (Ok(sz), Ok(sf)) if sf > 0.0 && sz.height > 0 => sz.height as f64 / sf,
        _ => POPOVER_FALLBACK_LOGICAL_HEIGHT,
    };
    let pop_h = logical_h * scale;
    let margin = 8.0 * scale;

    let (mut x, mut y) = match rect {
        Some(r) => (r.x + r.w / 2.0 - pop_w / 2.0, r.y + r.h + 6.0 * scale),
        None => (wx + ww - pop_w - 16.0 * scale, wy + 4.0 * scale),
    };
    let max_x = (wx + ww - pop_w - margin).max(wx + margin);
    x = x.clamp(wx + margin, max_x);
    let max_y = (wy + wh - pop_h - margin).max(wy);
    y = y.min(max_y).max(wy);

    let _ = pop.set_position(Position::Physical(PhysicalPosition::new(
        x.round() as i32,
        y.round() as i32,
    )));
}

/// Position, show and focus the popover.
pub fn show_popover(app: &AppHandle) {
    let Some(pop) = app.get_webview_window("popover") else {
        return;
    };
    position_popover(app, &pop);
    #[cfg(target_os = "macos")]
    let _ = app.show();
    let _ = pop.show();
    let _ = pop.set_focus();
}

/// Position and show the popover WITHOUT activating the app or taking keyboard focus.
/// Used for incoming-request attention so a request never swallows the user's typing.
/// The window is briefly made non-focusable so `show()` orders it front without making it
/// key, then made focusable again so a click on it works normally.
pub fn show_popover_passive(app: &AppHandle) {
    let Some(pop) = app.get_webview_window("popover") else {
        return;
    };
    position_popover(app, &pop);
    if pop.is_visible().unwrap_or(false) {
        return;
    }
    let _ = pop.set_focusable(false);
    let _ = pop.show();
    let _ = pop.set_focusable(true);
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
            let _ = pop.set_focus();
        } else {
            let _ = pop.hide();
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
