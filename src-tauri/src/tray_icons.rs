use tauri::image::Image;

const SIZE: u32 = 44;

/// Render a 4x supersampled 44x44 monochrome template image (`#000000` + alpha)
/// so macOS automatically tints it for Light & Dark menu bars.
fn render_aa(pixel_fn: impl Fn(f32, f32) -> f32) -> Image<'static> {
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
            rgba[idx] = 0;
            rgba[idx + 1] = 0;
            rgba[idx + 2] = 0;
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

fn two_arrows_alpha(x: f32, y: f32) -> f32 {
    let r = 1.95f32;
    // Upper arrow pointing right
    let d1 = dist_segment(x, y, 7.5, 16.5, 35.5, 16.5);
    let d2 = dist_segment(x, y, 27.5, 9.0, 35.5, 16.5);
    // Lower arrow pointing left
    let d3 = dist_segment(x, y, 8.5, 27.5, 36.5, 27.5);
    let d4 = dist_segment(x, y, 16.5, 35.0, 8.5, 27.5);
    let min_d = d1.min(d2).min(d3).min(d4);
    if min_d <= r {
        1.0
    } else {
        0.0
    }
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

pub fn pending_icon() -> Image<'static> {
    render_aa(|x, y| {
        let dx = x - 35.5;
        let dy = y - 8.5;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist <= 4.3 {
            1.0
        } else if dist <= 6.2 {
            0.0 // crisp halo cutout
        } else {
            two_arrows_alpha(x, y)
        }
    })
}

/// Cupertino 12-spoke spinning activity indicator for menu bar discovering / pairing / USB busy states.
pub fn loading_frame(frame: u8) -> Image<'static> {
    let active = (frame % 12) as i32;
    render_aa(|x, y| {
        let cx = 22.0;
        let cy = 22.0;
        let mut max_a = 0.0f32;

        // 12 radial ticks around the perimeter
        for i in 0..12 {
            let angle = (i as f32) * std::f32::consts::TAU / 12.0 - std::f32::consts::FRAC_PI_2;
            let cos = angle.cos();
            let sin = angle.sin();
            let d = dist_segment(
                x,
                y,
                cx + cos * 11.2,
                cy + sin * 11.2,
                cx + cos * 17.5,
                cy + sin * 17.5,
            );
            if d <= 1.55 {
                let delta = (active - i + 12) % 12;
                let spoke_a = match delta {
                    0 => 1.0,
                    1 => 0.85,
                    2 => 0.70,
                    3 => 0.55,
                    4 => 0.42,
                    5 => 0.30,
                    _ => 0.20,
                };
                max_a = max_a.max(spoke_a);
            }
        }

        // Subtle center dot
        let center_d = ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt();
        if center_d <= 2.6 {
            max_a = max_a.max(0.85);
        }
        max_a
    })
}

/// Cupertino circular progress ring (`0..=100`) for active wireless/USB file transfers.
pub fn progress_ring(percent: u8) -> Image<'static> {
    let pct = (percent.min(100) as f32) / 100.0;
    render_aa(|x, y| {
        let cx = 22.0;
        let cy = 22.0;
        let dx = x - cx;
        let dy = y - cy;
        let r = (dx * dx + dy * dy).sqrt();

        // Compact center bidirectional arrow glyph
        let inner = if r <= 9.5 {
            let u = dist_segment(x, y, 16.0, 19.5, 28.0, 19.5)
                .min(dist_segment(x, y, 24.5, 16.5, 28.0, 19.5));
            let l = dist_segment(x, y, 16.0, 24.5, 28.0, 24.5)
                .min(dist_segment(x, y, 19.5, 27.5, 16.0, 24.5));
            if u.min(l) <= 1.25 {
                0.95
            } else {
                0.0
            }
        } else {
            0.0
        };

        // Outer track + clockwise progress arc from 12 o'clock
        if (14.2..=18.2).contains(&r) {
            let mut angle = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
            if angle < 0.0 {
                angle += std::f32::consts::TAU;
            }
            let frac = angle / std::f32::consts::TAU;
            if frac <= pct {
                1.0
            } else {
                0.24
            }
        } else {
            inner
        }
    })
}
