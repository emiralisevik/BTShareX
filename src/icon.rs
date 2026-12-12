//! BTShareX mark: a charcoal tile with viewfinder corner brackets (capture) and a centre
//! dot that turns red while recording. Self-contained so build.rs can include it.

fn smooth(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Signed distance to a rounded box centred at the origin.
fn sd_round_box(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - hx + r;
    let qy = py.abs() - hy + r;
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

pub fn emblem_rgba(size: u32, recording: bool) -> Vec<u8> {
    let mut px = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let ss = 4;
    let tile = [27.0, 27.0, 26.0];
    let ink = [236.0, 234.0, 230.0];
    let red = [226.0, 72.0, 64.0];
    // small sizes get thicker strokes so the mark stays legible in the tray
    let stroke = if size <= 20 { 0.13 } else if size <= 32 { 0.105 } else { 0.085 };
    for y in 0..size {
        for x in 0..size {
            let mut acc = [0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let u = (x as f32 + (sx as f32 + 0.5) / ss as f32) / s * 2.0 - 1.0;
                    let v = (y as f32 + (sy as f32 + 0.5) / ss as f32) / s * 2.0 - 1.0;
                    let d_tile = sd_round_box(u, v, 0.94, 0.94, 0.30);
                    let a_tile = 1.0 - smooth(-0.02, 0.02, d_tile);
                    if a_tile <= 0.0 {
                        continue;
                    }
                    let mut col = tile;
                    // corner brackets: an outlined square, with the middle of each side removed
                    let b = 0.52;
                    let ring = sd_round_box(u, v, b, b, 0.12).abs() - stroke / 2.0 * 2.0;
                    let gap = (u.abs() < b * 0.42) || (v.abs() < b * 0.42);
                    let a_br = if gap { 0.0 } else { 1.0 - smooth(-0.015, 0.015, ring) };
                    // centre dot
                    let r_dot = if recording { 0.2 } else { 0.13 };
                    let d_dot = (u * u + v * v).sqrt() - r_dot;
                    let a_dot = 1.0 - smooth(-0.015, 0.015, d_dot);
                    for k in 0..3 {
                        col[k] = col[k] * (1.0 - a_br) + ink[k] * a_br;
                        let dc = if recording { red[k] } else { ink[k] };
                        col[k] = col[k] * (1.0 - a_dot) + dc * a_dot;
                    }
                    acc[0] += col[0] * a_tile;
                    acc[1] += col[1] * a_tile;
                    acc[2] += col[2] * a_tile;
                    acc[3] += a_tile;
                }
            }
            let i = ((y * size + x) * 4) as usize;
            if acc[3] > 0.0 {
                px[i] = (acc[0] / acc[3]) as u8;
                px[i + 1] = (acc[1] / acc[3]) as u8;
                px[i + 2] = (acc[2] / acc[3]) as u8;
                px[i + 3] = (acc[3] / (ss * ss) as f32 * 255.0) as u8;
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    #[test]
    fn preview() {
        let dir = std::env::temp_dir().join("btsharex_icon");
        let _ = std::fs::create_dir_all(&dir);
        let mut sheet = image::RgbaImage::from_pixel(256 + 64 + 64 + 32 + 16 + 60, 256, image::Rgba([240, 239, 236, 255]));
        let mut x = 0;
        for (s, rec) in [(256u32, false), (64, false), (64, true), (32, false), (16, false)] {
            let img = image::RgbaImage::from_raw(s, s, super::emblem_rgba(s, rec)).unwrap();
            image::imageops::overlay(&mut sheet, &img, x, 0);
            x += s as i64 + 12;
        }
        sheet.save(dir.join("preview.png")).unwrap();
    }
}
