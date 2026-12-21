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

/// Circular progress ring with centered directional arrow (↓ receiving, ↑ sending).
/// Rendered as a 4x supersampled monochrome template image so macOS tints it automatically.
pub fn progress_ring_icon(percent: u8, direction: crate::state::TransferFlow) -> Image<'static> {
    const CX: f32 = 22.0;
    const CY: f32 = 22.0;
    const R: f32 = 16.5;
    const HALF_W: f32 = 2.6;
    const TRACK_ALPHA: f32 = 0.24;
    const INNER_STROKE_R: f32 = 1.85;

    let pct = percent.min(100);
    let sweep = (pct as f32 / 100.0) * TAU;
    let end_x = CX + R * sweep.sin();
    let end_y = CY - R * sweep.cos();

    render_aa(move |x, y| {
        let dx = x - CX;
        let dy = y - CY;
        let r = (dx * dx + dy * dy).sqrt();
        let on_ring = (r - R).abs() <= HALF_W;

        let ring_a = if pct == 100 {
            if on_ring { 1.0 } else { 0.0 }
        } else {
            let start_cap = ((x - CX).powi(2) + (y - (CY - R)).powi(2)).sqrt() <= HALF_W;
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
            crate::state::TransferFlow::Receiving => dist_segment(x, y, 22.0, 14.5, 22.0, 28.5)
                .min(dist_segment(x, y, 16.5, 23.0, 22.0, 28.5))
                .min(dist_segment(x, y, 27.5, 23.0, 22.0, 28.5)),
            crate::state::TransferFlow::Sending => dist_segment(x, y, 22.0, 29.5, 22.0, 15.5)
                .min(dist_segment(x, y, 16.5, 21.0, 22.0, 15.5))
                .min(dist_segment(x, y, 27.5, 21.0, 22.0, 15.5)),
        };
        let arrow_a = if arrow_d <= INNER_STROKE_R { 1.0 } else { 0.0 };

        ring_a.max(arrow_a)
    })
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

fn ring_alpha(x: f32, y: f32) -> f32 {
    let r = ((x - 22.0).powi(2) + (y - 22.0).powi(2)).sqrt();
    if (14.8..=18.0).contains(&r) {
        1.0
    } else {
        0.0
    }
}

/// Completion flash: circled checkmark.
pub fn check_icon() -> Image<'static> {
    render_aa(|x, y| {
        let d = dist_segment(x, y, 13.0, 22.5, 19.5, 29.0)
            .min(dist_segment(x, y, 19.5, 29.0, 31.5, 15.5));
        if d <= 2.1 {
            1.0
        } else {
            ring_alpha(x, y)
        }
    })
}

/// Failure flash: circled exclamation mark.
pub fn alert_icon() -> Image<'static> {
    render_aa(|x, y| {
        let bar = dist_segment(x, y, 22.0, 12.5, 22.0, 24.0);
        let dot = ((x - 22.0).powi(2) + (y - 30.0).powi(2)).sqrt();
        if bar <= 2.1 || dot <= 2.4 {
            1.0
        } else {
            ring_alpha(x, y)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TransferFlow;

    fn alpha_sum(img: &Image<'_>) -> u64 {
        img.rgba()
            .chunks_exact(4)
            .map(|px| px[3] as u64)
            .sum()
    }

    fn assert_template_monochrome(img: &Image<'_>) {
        assert_eq!(img.width(), SIZE);
        assert_eq!(img.height(), SIZE);
        for px in img.rgba().chunks_exact(4) {
            assert_eq!(px[0], 0);
            assert_eq!(px[1], 0);
            assert_eq!(px[2], 0);
        }
    }

    #[test]
    fn progress_ring_is_monochrome_and_fills_monotonically() {
        for flow in [TransferFlow::Sending, TransferFlow::Receiving] {
            let mut prev = 0u64;
            for pct in [0u8, 25, 50, 75, 100] {
                let img = progress_ring_icon(pct, flow);
                assert_template_monochrome(&img);
                let total = alpha_sum(&img);
                assert!(
                    total > prev,
                    "expected alpha sum to strictly increase for {flow:?} at {pct}% ({total} <= {prev})"
                );
                prev = total;
            }
        }
    }

    #[test]
    fn progress_ring_distinguishes_sending_and_receiving_arrows() {
        let send_img = progress_ring_icon(50, TransferFlow::Sending);
        let recv_img = progress_ring_icon(50, TransferFlow::Receiving);
        assert_ne!(send_img.rgba(), recv_img.rgba());
    }
}
