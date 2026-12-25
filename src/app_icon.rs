use tao::window::Icon;

/// Renders the RemoteDeck 2x2 pad icon into an RGBA buffer for the window title bar and Alt+Tab.
pub fn window_icon() -> Option<Icon> {
    let size: usize = 64;
    let mut rgba = vec![0u8; size * size * 4];

    let s = size as f32;
    let bg = (14u8, 19u8, 29u8);
    let border = (45u8, 74u8, 117u8);
    let blue = (106u8, 166u8, 255u8);
    let rose = (228u8, 113u8, 122u8);
    let slate = (34u8, 46u8, 66u8);
    let slate_border = (62u8, 82u8, 112u8);
    let glyph = (226u8, 234u8, 245u8);

    let pad_start = s * 0.19;
    let gap = s * 0.08;
    let pad_size = (s - pad_start * 2.0 - gap) / 2.0;
    let pad_r = pad_size * 0.24;

    let bg_margin = s * 0.04;
    let bg_inner = s - bg_margin * 2.0;
    let bg_r = bg_inner * 0.22;

    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;

            let d_bg = sd_round_box(
                px - s * 0.5,
                py - s * 0.5,
                bg_inner * 0.5,
                bg_inner * 0.5,
                bg_r,
            );
            let alpha = (0.5 - d_bg).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }

            let mut col = if d_bg > -s * 0.035 { border } else { bg };

            // Top-left pad (blue)
            if in_round_rect(px, py, pad_start, pad_start, pad_size, pad_size, pad_r) {
                col = blue;
            }
            // Top-right pad (slate + play triangle)
            let tx = pad_start + pad_size + gap;
            let ty = pad_start;
            let d_tr = sd_round_rect(px, py, tx, ty, pad_size, pad_size, pad_r);
            if d_tr <= 0.0 {
                col = if d_tr > -1.2 { slate_border } else { slate };
                let nx = (px - tx) / pad_size;
                let ny = (py - ty) / pad_size;
                if in_play_triangle(nx, ny) {
                    col = glyph;
                }
            }
            // Bottom-left pad (slate + two slider bars)
            let bx = pad_start;
            let by = pad_start + pad_size + gap;
            let d_bl = sd_round_rect(px, py, bx, by, pad_size, pad_size, pad_r);
            if d_bl <= 0.0 {
                col = if d_bl > -1.2 { slate_border } else { slate };
                let nx = (px - bx) / pad_size;
                let ny = (py - by) / pad_size;
                if ((0.26..=0.74).contains(&nx) && (0.33..=0.43).contains(&ny))
                    || ((0.26..=0.58).contains(&nx) && (0.57..=0.67).contains(&ny))
                {
                    col = (160, 182, 214);
                }
            }
            // Bottom-right pad (coral-rose)
            if in_round_rect(px, py, tx, by, pad_size, pad_size, pad_r) {
                col = rose;
            }

            let idx = (y * size + x) * 4;
            rgba[idx] = col.0;
            rgba[idx + 1] = col.1;
            rgba[idx + 2] = col.2;
            rgba[idx + 3] = (alpha * 255.0).round() as u8;
        }
    }

    Icon::from_rgba(rgba, size as u32, size as u32).ok()
}

fn sd_round_box(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    outside + inside - r
}

fn sd_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    sd_round_box(px - (x + w * 0.5), py - (y + h * 0.5), w * 0.5, h * 0.5, r)
}

fn in_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> bool {
    sd_round_rect(px, py, x, y, w, h, r) <= 0.0
}

fn in_play_triangle(x: f32, y: f32) -> bool {
    if !(0.38..=0.72).contains(&x) {
        return false;
    }
    let t = (x - 0.38) / (0.72 - 0.38);
    let half = 0.22 * (1.0 - t);
    (y - 0.50).abs() <= half
}
