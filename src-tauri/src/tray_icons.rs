use tauri::image::Image;

const SIZE: u32 = 44;

/// Base RGB color for monochrome tray icons.
/// On macOS template images must be `#000000` so AppKit auto-tints for light/dark menu bars.
/// On Windows we pick dark or light ink based on the taskbar theme.
fn icon_fg_rgb() -> [u8; 3] {
    #[cfg(target_os = "macos")]
    {
        [0, 0, 0]
    }
    #[cfg(target_os = "windows")]
    {
        if crate::win_platform::is_light_taskbar() {
            [24, 24, 28]
        } else {
            [255, 255, 255]
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        [255, 255, 255]
    }
}

/// Render a 4x supersampled 44x44 monochrome image using the platform foreground color.
fn render_aa(pixel_fn: impl Fn(f32, f32) -> f32) -> Image<'static> {
    let [fr, fg, fb] = icon_fg_rgb();
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let mut acc = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let fx = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let fy = y as f32 + (sy as f32 + 0.5) * 0.25;
                    acc = acc.max(0.0) + pixel_fn(fx, fy).clamp(0.0, 1.0);
                }
            }
            let alpha = ((acc / 16.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            let idx = ((y * SIZE + x) * 4) as usize;
            rgba[idx] = fr;
            rgba[idx + 1] = fg;
            rgba[idx + 2] = fb;
            rgba[idx + 3] = alpha;
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

fn dist_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let wx = px - ax;
    let wy = py - ay;
    let len_sq = vx * vx + vy * vy;
    let t = if len_sq > 0.0 {
        ((wx * vx + wy * vy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (ax + t * vx);
    let dy = py - (ay + t * vy);
    (dx * dx + dy * dy).sqrt()
}

use std::f32::consts::TAU;

// Arrow geometry (44x44 canvas). Upper arrow points right, lower arrow points left.
const UP_SHAFT: (f32, f32, f32, f32) = (7.5, 16.5, 35.5, 16.5);
const UP_BARB: (f32, f32, f32, f32) = (27.5, 9.0, 35.5, 16.5);
const LOW_SHAFT: (f32, f32, f32, f32) = (8.5, 27.5, 36.5, 27.5);
const LOW_BARB: (f32, f32, f32, f32) = (16.5, 35.0, 8.5, 27.5);
const STROKE_R: f32 = 1.95;

fn seg(x: f32, y: f32, s: (f32, f32, f32, f32)) -> f32 {
    dist_segment(x, y, s.0, s.1, s.2, s.3)
}

/// One arrow: the shaft alpha is modulated by `shaft_mod(x)`, the head is always `head`.
fn arrow(
    x: f32,
    y: f32,
    shaft: (f32, f32, f32, f32),
    barb: (f32, f32, f32, f32),
    head: f32,
    shaft_mod: impl Fn(f32) -> f32,
) -> f32 {
    let mut a = 0.0f32;
    if seg(x, y, shaft) <= STROKE_R {
        a = a.max(shaft_mod(x));
    }
    if seg(x, y, barb) <= STROKE_R {
        a = a.max(head);
    }
    a
}

fn two_arrows_alpha(x: f32, y: f32) -> f32 {
    arrow(x, y, UP_SHAFT, UP_BARB, 1.0, |_| 1.0).max(arrow(x, y, LOW_SHAFT, LOW_BARB, 1.0, |_| 1.0))
}

pub fn idle_icon() -> Image<'static> {
    render_aa(two_arrows_alpha)
}

pub fn paused_icon() -> Image<'static> {
    render_aa(|x, y| {
        let base = two_arrows_alpha(x, y) * 0.45;
        let slash = dist_segment(x, y, 9.0, 35.0, 35.0, 9.0);
        if slash <= 1.7 {
            1.0
        } else {
            base
        }
    })
}

pub const PENDING_FRAMES: usize = 8;
pub const BREATHING_FRAMES: usize = 12;

/// Fixed Retina pill dimensions (`74pt × 22pt` at 2×) so the menu bar never jitters horizontally.
#[cfg(any(target_os = "macos", test))]
pub const PILL_W: u32 = 148;
#[cfg(any(target_os = "macos", test))]
pub const PILL_H: u32 = 44;

#[cfg(any(target_os = "macos", test))]
const PILL_X0: f32 = 2.0;
#[cfg(any(target_os = "macos", test))]
const PILL_X1: f32 = 146.0;
#[cfg(any(target_os = "macos", test))]
const PILL_Y0: f32 = 3.0;
#[cfg(any(target_os = "macos", test))]
const PILL_Y1: f32 = 41.0;
#[cfg(any(target_os = "macos", test))]
const PILL_R: f32 = 19.0;

#[cfg(any(target_os = "macos", test))]
const RING_CX: f32 = 22.0;
#[cfg(any(target_os = "macos", test))]
const RING_CY: f32 = 22.0;
#[cfg(any(target_os = "macos", test))]
const RING_R: f32 = 11.5;

#[cfg(any(target_os = "macos", test))]
const TEXT_SLOT_X: f64 = 39.0;
#[cfg(any(target_os = "macos", test))]
const TEXT_SLOT_W: f64 = 98.0;

/// 4x supersampled straight-RGBA renderer with premultiplied accumulation to avoid dark fringing.
fn render_rgba(w: u32, h: u32, pixel_fn: impl Fn(f32, f32) -> [f32; 4]) -> Vec<u8> {
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let mut acc_r = 0.0f32;
            let mut acc_g = 0.0f32;
            let mut acc_b = 0.0f32;
            let mut acc_a = 0.0f32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let fx = x as f32 + (sx as f32 + 0.5) * 0.25;
                    let fy = y as f32 + (sy as f32 + 0.5) * 0.25;
                    let [r, g, b, a] = pixel_fn(fx, fy);
                    let a = a.clamp(0.0, 1.0);
                    acc_r += r.clamp(0.0, 1.0) * a;
                    acc_g += g.clamp(0.0, 1.0) * a;
                    acc_b += b.clamp(0.0, 1.0) * a;
                    acc_a += a;
                }
            }
            let out_a = (acc_a / 16.0).clamp(0.0, 1.0);
            let idx = ((y * w + x) * 4) as usize;
            if acc_a > 1e-5 {
                rgba[idx] = ((acc_r / acc_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 1] = ((acc_g / acc_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 2] = ((acc_b / acc_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                rgba[idx + 3] = (out_a * 255.0).round() as u8;
            }
        }
    }
    rgba
}

/// Signed distance to the rounded capsule pill (negative inside).
#[cfg(any(target_os = "macos", test))]
fn pill_sdf(x: f32, y: f32) -> f32 {
    let cx = (PILL_X0 + PILL_X1) * 0.5;
    let cy = (PILL_Y0 + PILL_Y1) * 0.5;
    let hx = (PILL_X1 - PILL_X0) * 0.5 - PILL_R;
    let hy = (PILL_Y1 - PILL_Y0) * 0.5 - PILL_R;
    let qx = (x - cx).abs() - hx;
    let qy = (y - cy).abs() - hy;
    let out_d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let in_d = qx.max(qy).min(0.0);
    out_d + in_d - PILL_R
}

/// Blend white with alpha `fg_a` over an opaque/translucent pill sample.
fn blend_white_over(base: [f32; 4], fg_a: f32) -> [f32; 4] {
    let fa = fg_a.clamp(0.0, 1.0);
    if fa <= 0.0 {
        return base;
    }
    let ba = base[3].clamp(0.0, 1.0);
    let out_a = fa + ba * (1.0 - fa);
    if out_a <= 1e-5 {
        return [0.0, 0.0, 0.0, 0.0];
    }
    [
        (fa + base[0] * ba * (1.0 - fa)) / out_a,
        (fa + base[1] * ba * (1.0 - fa)) / out_a,
        (fa + base[2] * ba * (1.0 - fa)) / out_a,
        out_a,
    ]
}

#[cfg(any(target_os = "macos", test))]
fn pill_base(x: f32, y: f32, top_rgb: [f32; 3], bot_rgb: [f32; 3]) -> Option<[f32; 4]> {
    let d = pill_sdf(x, y);
    if d > 0.0 {
        return None;
    }
    let t = ((y - PILL_Y0) / (PILL_Y1 - PILL_Y0)).clamp(0.0, 1.0);
    let rgb = [
        top_rgb[0] + (bot_rgb[0] - top_rgb[0]) * t,
        top_rgb[1] + (bot_rgb[1] - top_rgb[1]) * t,
        top_rgb[2] + (bot_rgb[2] - top_rgb[2]) * t,
    ];
    let mut col = [rgb[0], rgb[1], rgb[2], 1.0];
    // Subtle 1px inner rim highlight for crisp separation on dark and light menu bars.
    if d >= -1.0 {
        col = blend_white_over(col, 0.18);
    }
    Some(col)
}

#[cfg(target_os = "macos")]
fn composite_white_text(rgba: &mut [u8], w: u32, h: u32, text: &str, slot_x: f64, slot_w: f64) {
    use objc2::AnyThread;
    use objc2_app_kit::{
        NSBitmapImageRep, NSCalibratedRGBColorSpace, NSColor, NSFont, NSFontAttributeName,
        NSFontWeightSemibold, NSForegroundColorAttributeName, NSGraphicsContext, NSStringDrawing,
    };
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::{NSDictionary, NSString};

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }

    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            w as isize,
            h as isize,
            8,
            4,
            true,
            false,
            NSCalibratedRGBColorSpace,
            (w * 4) as isize,
            32,
        )
    };
    let Some(rep) = rep else {
        return;
    };
    let Some(ctx) = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep) else {
        return;
    };

    let ns_str = NSString::from_str(trimmed);
    let white = NSColor::whiteColor();

    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));

    let mut chosen_font_size = 24.0f64;
    let mut chosen_attrs = None;
    let mut chosen_size = None;

    for candidate in [24.0f64, 21.0, 19.0] {
        let font = unsafe { NSFont::monospacedDigitSystemFontOfSize_weight(candidate, NSFontWeightSemibold) };
        let keys: [&NSString; 2] =
            unsafe { [NSFontAttributeName, NSForegroundColorAttributeName] };
        let vals: [&objc2::runtime::AnyObject; 2] = [font.as_ref(), white.as_ref()];
        let attrs = NSDictionary::from_slices(&keys, &vals);
        let sz = unsafe { ns_str.sizeWithAttributes(Some(&attrs)) };
        chosen_font_size = candidate;
        chosen_attrs = Some(attrs);
        chosen_size = Some(sz);
        if sz.width <= slot_w {
            break;
        }
    }

    let _ = chosen_font_size;
    if let (Some(attrs), Some(sz)) = (chosen_attrs, chosen_size) {
        let draw_x = slot_x + (slot_w - sz.width) * 0.5;
        let draw_y = (h as f64 - sz.height) * 0.5 - 0.5;
        unsafe {
            ns_str.drawAtPoint_withAttributes(CGPoint::new(draw_x, draw_y), Some(&attrs));
        }
    }

    ctx.flushGraphics();
    NSGraphicsContext::restoreGraphicsState_class();

    let ptr = rep.bitmapData();
    if ptr.is_null() {
        return;
    }
    let byte_len = (w as usize) * (h as usize) * 4;
    let mask = unsafe { std::slice::from_raw_parts(ptr, byte_len) };

    for i in 0..(w as usize * h as usize) {
        let fa = mask[i * 4 + 3] as f32 / 255.0;
        if fa <= 0.0 {
            continue;
        }
        let idx = i * 4;
        let ba = rgba[idx + 3] as f32 / 255.0;
        let out_a = fa + ba * (1.0 - fa);
        if out_a <= 1e-5 {
            continue;
        }
        let br = rgba[idx] as f32 / 255.0;
        let bg = rgba[idx + 1] as f32 / 255.0;
        let bb = rgba[idx + 2] as f32 / 255.0;
        rgba[idx] = (((fa + br * ba * (1.0 - fa)) / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
        rgba[idx + 1] =
            (((fa + bg * ba * (1.0 - fa)) / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
        rgba[idx + 2] =
            (((fa + bb * ba * (1.0 - fa)) / out_a).clamp(0.0, 1.0) * 255.0).round() as u8;
        rgba[idx + 3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

#[cfg(all(not(target_os = "macos"), test))]
fn composite_white_text(_rgba: &mut [u8], _w: u32, _h: u32, _text: &str, _slot_x: f64, _slot_w: f64) {}

/// Fixed-width black transfer pill with white circular progress ring, direction arrow,
/// and monospaced-digit percentage label (`0%`–`100%`).
#[cfg(any(target_os = "macos", test))]
pub fn progress_pill_icon(percent: u8, direction: crate::state::TransferFlow) -> Image<'static> {
    const TOP_RGB: [f32; 3] = [0x16 as f32 / 255.0, 0x16 as f32 / 255.0, 0x18 as f32 / 255.0];
    const BOT_RGB: [f32; 3] = [0x08 as f32 / 255.0, 0x08 as f32 / 255.0, 0x0A as f32 / 255.0];
    const HALF_W: f32 = 2.1;
    const TRACK_ALPHA: f32 = 0.30;
    const INNER_STROKE_R: f32 = 1.45;

    let pct = percent.min(100);
    let sweep = (pct as f32 / 100.0) * TAU;
    let end_x = RING_CX + RING_R * sweep.sin();
    let end_y = RING_CY - RING_R * sweep.cos();

    let mut rgba = render_rgba(PILL_W, PILL_H, move |x, y| {
        let Some(base) = pill_base(x, y, TOP_RGB, BOT_RGB) else {
            return [0.0, 0.0, 0.0, 0.0];
        };
        let dx = x - RING_CX;
        let dy = y - RING_CY;
        let r = (dx * dx + dy * dy).sqrt();
        let on_ring = (r - RING_R).abs() <= HALF_W;

        let ring_a = if pct == 100 {
            if on_ring { 1.0 } else { 0.0 }
        } else {
            let start_cap =
                ((x - RING_CX).powi(2) + (y - (RING_CY - RING_R)).powi(2)).sqrt() <= HALF_W;
            if pct == 0 {
                if start_cap {
                    0.75
                } else if on_ring {
                    TRACK_ALPHA
                } else {
                    0.0
                }
            } else {
                let end_cap = ((x - end_x).powi(2) + (y - end_y).powi(2)).sqrt() <= HALF_W;
                let theta = dx.atan2(-dy);
                let cw = if theta < 0.0 { theta + TAU } else { theta };
                if start_cap || end_cap || (on_ring && cw <= sweep) {
                    1.0
                } else if on_ring {
                    TRACK_ALPHA
                } else {
                    0.0
                }
            }
        };

        let arrow_d = match direction {
            crate::state::TransferFlow::Receiving => dist_segment(x, y, 22.0, 16.8, 22.0, 26.8)
                .min(dist_segment(x, y, 18.0, 22.8, 22.0, 26.8))
                .min(dist_segment(x, y, 26.0, 22.8, 22.0, 26.8)),
            crate::state::TransferFlow::Sending => dist_segment(x, y, 22.0, 27.2, 22.0, 17.2)
                .min(dist_segment(x, y, 18.0, 21.2, 22.0, 17.2))
                .min(dist_segment(x, y, 26.0, 21.2, 22.0, 17.2)),
        };
        let arrow_a = if arrow_d <= INNER_STROKE_R { 1.0 } else { 0.0 };

        blend_white_over(base, ring_a.max(arrow_a))
    });

    let label = format!("{pct}%");
    composite_white_text(&mut rgba, PILL_W, PILL_H, &label, TEXT_SLOT_X, TEXT_SLOT_W);
    Image::new_owned(rgba, PILL_W, PILL_H)
}

/// Fixed-width completion/failure flash pill matching the transfer pill geometry.
#[cfg(any(target_os = "macos", test))]
pub fn flash_pill_icon(ok: bool, label: &str) -> Image<'static> {
    let (top_rgb, bot_rgb) = if ok {
        (
            [0x34 as f32 / 255.0, 0xC7 as f32 / 255.0, 0x59 as f32 / 255.0],
            [0x24 as f32 / 255.0, 0xB0 as f32 / 255.0, 0x47 as f32 / 255.0],
        )
    } else {
        (
            [0xFF as f32 / 255.0, 0x45 as f32 / 255.0, 0x3A as f32 / 255.0],
            [0xE0 as f32 / 255.0, 0x34 as f32 / 255.0, 0x2A as f32 / 255.0],
        )
    };
    const HALF_W: f32 = 1.9;

    let mut rgba = render_rgba(PILL_W, PILL_H, move |x, y| {
        let Some(base) = pill_base(x, y, top_rgb, bot_rgb) else {
            return [0.0, 0.0, 0.0, 0.0];
        };
        let r = ((x - RING_CX).powi(2) + (y - RING_CY).powi(2)).sqrt();
        let ring_a: f32 = if (r - RING_R).abs() <= HALF_W { 1.0 } else { 0.0 };

        let glyph_a = if ok {
            let d = dist_segment(x, y, 16.5, 22.3, 20.2, 26.0)
                .min(dist_segment(x, y, 20.2, 26.0, 27.6, 18.2));
            if d <= 1.65 { 1.0 } else { 0.0 }
        } else {
            let bar = dist_segment(x, y, 22.0, 16.5, 22.0, 23.0);
            let dot = ((x - 22.0).powi(2) + (y - 27.0).powi(2)).sqrt();
            if bar <= 1.65 || dot <= 1.85 { 1.0 } else { 0.0 }
        };

        blend_white_over(base, ring_a.max(glyph_a))
    });

    composite_white_text(&mut rgba, PILL_W, PILL_H, label, TEXT_SLOT_X, TEXT_SLOT_W);
    Image::new_owned(rgba, PILL_W, PILL_H)
}

/// Square `44×44` circular progress ring badge for Windows/Linux system trays.
#[allow(dead_code)]
pub fn progress_square_icon(percent: u8, direction: crate::state::TransferFlow) -> Image<'static> {
    const CX: f32 = 22.0;
    const CY: f32 = 22.0;
    const DISC_R: f32 = 20.0;
    const ARC_R: f32 = 14.5;
    const HALF_W: f32 = 2.6;
    const TRACK_ALPHA: f32 = 0.28;
    const INNER_STROKE_R: f32 = 1.9;

    let pct = percent.min(100);
    let sweep = (pct as f32 / 100.0) * TAU;
    let end_x = CX + ARC_R * sweep.sin();
    let end_y = CY - ARC_R * sweep.cos();

    let rgba = render_rgba(SIZE, SIZE, move |x, y| {
        let dx = x - CX;
        let dy = y - CY;
        let r = (dx * dx + dy * dy).sqrt();
        if r > DISC_R {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let mut col = [0.09, 0.09, 0.11, 0.96];
        if r >= DISC_R - 1.2 {
            col = blend_white_over(col, 0.16);
        }

        let on_ring = (r - ARC_R).abs() <= HALF_W;
        let ring_a = if pct == 100 {
            if on_ring { 1.0 } else { 0.0 }
        } else {
            let start_cap = ((x - CX).powi(2) + (y - (CY - ARC_R)).powi(2)).sqrt() <= HALF_W;
            if pct == 0 {
                if start_cap {
                    0.75
                } else if on_ring {
                    TRACK_ALPHA
                } else {
                    0.0
                }
            } else {
                let end_cap = ((x - end_x).powi(2) + (y - end_y).powi(2)).sqrt() <= HALF_W;
                let theta = dx.atan2(-dy);
                let cw = if theta < 0.0 { theta + TAU } else { theta };
                if start_cap || end_cap || (on_ring && cw <= sweep) {
                    1.0
                } else if on_ring {
                    TRACK_ALPHA
                } else {
                    0.0
                }
            }
        };

        let arrow_d = match direction {
            crate::state::TransferFlow::Receiving => dist_segment(x, y, 22.0, 14.5, 22.0, 29.0)
                .min(dist_segment(x, y, 16.0, 23.0, 22.0, 29.0))
                .min(dist_segment(x, y, 28.0, 23.0, 22.0, 29.0)),
            crate::state::TransferFlow::Sending => dist_segment(x, y, 22.0, 29.5, 22.0, 15.0)
                .min(dist_segment(x, y, 16.0, 21.0, 22.0, 15.0))
                .min(dist_segment(x, y, 28.0, 21.0, 22.0, 15.0)),
        };
        let arrow_a = if arrow_d <= INNER_STROKE_R { 1.0 } else { 0.0 };

        blend_white_over(col, ring_a.max(arrow_a))
    });
    Image::new_owned(rgba, SIZE, SIZE)
}

/// Square `44×44` green check / red alert badge for Windows/Linux system trays.
#[allow(dead_code)]
pub fn flash_square_icon(ok: bool) -> Image<'static> {
    const CX: f32 = 22.0;
    const CY: f32 = 22.0;
    const DISC_R: f32 = 20.0;

    let (top_rgb, bot_rgb) = if ok {
        (
            [0x34 as f32 / 255.0, 0xC7 as f32 / 255.0, 0x59 as f32 / 255.0],
            [0x24 as f32 / 255.0, 0xB0 as f32 / 255.0, 0x47 as f32 / 255.0],
        )
    } else {
        (
            [0xFF as f32 / 255.0, 0x45 as f32 / 255.0, 0x3A as f32 / 255.0],
            [0xE0 as f32 / 255.0, 0x34 as f32 / 255.0, 0x2A as f32 / 255.0],
        )
    };

    let rgba = render_rgba(SIZE, SIZE, move |x, y| {
        let r = ((x - CX).powi(2) + (y - CY).powi(2)).sqrt();
        if r > DISC_R {
            return [0.0, 0.0, 0.0, 0.0];
        }
        let t = (y / SIZE as f32).clamp(0.0, 1.0);
        let col = [
            top_rgb[0] + (bot_rgb[0] - top_rgb[0]) * t,
            top_rgb[1] + (bot_rgb[1] - top_rgb[1]) * t,
            top_rgb[2] + (bot_rgb[2] - top_rgb[2]) * t,
            1.0,
        ];
        let glyph_a = if ok {
            let d = dist_segment(x, y, 13.0, 22.5, 19.2, 28.8)
                .min(dist_segment(x, y, 19.2, 28.8, 31.2, 15.8));
            if d <= 2.6 { 1.0 } else { 0.0 }
        } else {
            let bar = dist_segment(x, y, 22.0, 12.5, 22.0, 24.0);
            let dot = ((x - 22.0).powi(2) + (y - 30.5).powi(2)).sqrt();
            if bar <= 2.6 || dot <= 2.8 { 1.0 } else { 0.0 }
        };
        blend_white_over(col, glyph_a)
    });
    Image::new_owned(rgba, SIZE, SIZE)
}

/// Attention ping: arrows plus a badge dot with an expanding, fading ring.
pub fn pending_frame(frame: usize) -> Image<'static> {
    let f = frame % PENDING_FRAMES;
    // Ring expands during the first 6 frames, then rests on the dot alone.
    let ring = if f < 6 {
        let prog = f as f32 / 5.0;
        Some((5.8 + prog * 3.8, (1.0 - prog).powf(1.2).max(0.0)))
    } else {
        None
    };
    render_aa(move |x, y| {
        let (cx, cy) = (34.0f32, 10.0f32);
        let dist = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
        if dist <= 3.8 {
            return 1.0;
        }
        if let Some((r, a)) = ring {
            let d = (dist - r).abs();
            if d <= 0.9 {
                return a;
            }
            if d <= 2.0 && a > 0.25 {
                return 0.0;
            }
        }
        if dist <= 5.6 {
            return 0.0;
        }
        two_arrows_alpha(x, y)
    })
}

/// Subtle breathing pulse of the whole icon, used while discovering / connecting / USB busy.
pub fn breathing_frame(frame: usize) -> Image<'static> {
    let phase = (frame % BREATHING_FRAMES) as f32 / BREATHING_FRAMES as f32;
    let a = 0.38 + 0.62 * (0.5 - 0.5 * (TAU * phase).cos());
    render_aa(move |x, y| two_arrows_alpha(x, y) * a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TransferFlow;

    fn pixel(img: &Image<'_>, x: u32, y: u32) -> [u8; 4] {
        let idx = ((y * img.width() + x) * 4) as usize;
        let rgba = img.rgba();
        [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
    }

    #[cfg(target_os = "macos")]
    fn has_bright_white_in_text_slot(img: &Image<'_>) -> bool {
        for y in 8..36 {
            for x in 40..136 {
                let p = pixel(img, x, y);
                if p[0] > 235 && p[1] > 235 && p[2] > 235 && p[3] == 255 {
                    return true;
                }
            }
        }
        false
    }

    #[test]
    fn progress_pill_has_fixed_size_and_black_fill() {
        let mut prev_bytes = None;
        for pct in [0u8, 20, 87, 100] {
            let recv = progress_pill_icon(pct, TransferFlow::Receiving);
            let send = progress_pill_icon(pct, TransferFlow::Sending);
            assert_eq!(recv.width(), PILL_W);
            assert_eq!(recv.height(), PILL_H);
            assert_eq!(send.width(), PILL_W);
            assert_eq!(send.height(), PILL_H);

            // Corner outside the capsule must remain transparent.
            assert_eq!(pixel(&recv, 0, 0)[3], 0);

            // Inside the pill away from glyph/text should be black.
            let bg = pixel(&recv, 140, 22);
            assert_eq!(bg[3], 255);
            assert!(
                bg[0] < 32 && bg[1] < 32 && bg[2] < 32,
                "expected black fill at {pct}%, got {bg:?}"
            );

            // Sending and receiving inner arrows must differ.
            assert_ne!(recv.rgba(), send.rgba());

            // Verify native text actually rasterized inside the right slot on macOS.
            #[cfg(target_os = "macos")]
            assert!(
                has_bright_white_in_text_slot(&recv),
                "expected white percentage text in slot for {pct}%"
            );

            if let Some(prev) = prev_bytes {
                assert_ne!(recv.rgba(), prev, "expected distinct frame at {pct}%");
            }
            prev_bytes = Some(recv.rgba().to_vec());
        }
    }

    #[test]
    fn flash_pill_has_same_fixed_size() {
        let ok = flash_pill_icon(true, "Done");
        let err = flash_pill_icon(false, "Failed");
        assert_eq!(ok.width(), PILL_W);
        assert_eq!(ok.height(), PILL_H);
        assert_eq!(err.width(), PILL_W);
        assert_eq!(err.height(), PILL_H);

        let ok_bg = pixel(&ok, 140, 22);
        let err_bg = pixel(&err, 140, 22);
        assert!(ok_bg[1] > ok_bg[0] && ok_bg[1] > ok_bg[2], "expected green fill, got {ok_bg:?}");
        assert!(err_bg[0] > err_bg[1] && err_bg[0] > err_bg[2], "expected red fill, got {err_bg:?}");

        #[cfg(target_os = "macos")]
        {
            assert!(has_bright_white_in_text_slot(&ok));
            assert!(has_bright_white_in_text_slot(&err));
        }
    }

    #[test]
    fn square_tray_icons_render_distinct_states() {
        let r0 = progress_square_icon(0, TransferFlow::Receiving);
        let r60 = progress_square_icon(60, TransferFlow::Receiving);
        let s60 = progress_square_icon(60, TransferFlow::Sending);
        assert_eq!(r0.width(), SIZE);
        assert_eq!(r0.height(), SIZE);
        assert_eq!(pixel(&r0, 0, 0)[3], 0);
        assert_ne!(r0.rgba(), r60.rgba());
        assert_ne!(r60.rgba(), s60.rgba());

        let ok = flash_square_icon(true);
        let err = flash_square_icon(false);
        assert_eq!(ok.width(), SIZE);
        assert_eq!(ok.height(), SIZE);
        let ok_bg = pixel(&ok, 8, 22);
        let err_bg = pixel(&err, 8, 22);
        assert!(ok_bg[1] > ok_bg[0] && ok_bg[1] > ok_bg[2]);
        assert!(err_bg[0] > err_bg[1] && err_bg[0] > err_bg[2]);
    }
}
