use super::*;
use image::Rgba;
use rayon::prelude::*;

pub(super) fn byte(x: f32) -> u8 {
    x.round() as u8
}

// Imported presets can specify arbitrary geometry. Reject unrepresentable or excessively
// large generated surfaces before allocating. Unchanged images do not need this check.
pub(super) fn dimensions(w: i64, h: i64) -> Option<(u32, u32)> {
    if w <= 0 || h <= 0 || w > 65536 || h > 65536 || w * h > 64 * 1024 * 1024 {
        None
    } else {
        Some((w as u32, h as u32))
    }
}
pub(super) fn rows(img: &mut RgbaImage, f: impl Fn(u32, &mut [u8]) + Sync + Send) {
    let stride = img.width() as usize * 4;
    if stride == 0 {
        return;
    }
    if img.as_raw().len() < 128 * 1024 {
        img.chunks_mut(stride)
            .enumerate()
            .for_each(|(y, row)| f(y as u32, row));
    } else {
        img.par_chunks_mut(stride)
            .enumerate()
            .for_each(|(y, row)| f(y as u32, row));
    }
}
pub(super) fn paint(img: &mut RgbaImage, f: impl Fn(u32, u32, Color) -> Color + Sync + Send) {
    rows(img, |y, row| {
        for (x, p) in row.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&f(x as u32, y, [p[0], p[1], p[2], p[3]]));
        }
    });
}
pub(super) fn surface(w: u32, h: u32, f: impl Fn(u32, u32) -> Color + Sync + Send) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    paint(&mut img, |x, y, _| f(x, y));
    img
}
pub(super) fn over(dst: Color, src: Color) -> Color {
    if src[3] == 255 || dst[3] == 0 {
        return src;
    }
    if src[3] == 0 {
        return dst;
    }
    let a = u32::from(src[3]) * 255;
    let b = u32::from(dst[3]) * (255 - u32::from(src[3]));
    let sum = a + b;
    let channel =
        |i: usize| ((u32::from(src[i]) * a + u32::from(dst[i]) * b + sum / 2) / sum) as u8;
    [
        channel(0),
        channel(1),
        channel(2),
        ((sum + 127) / 255) as u8,
    ]
}
pub(super) fn opacity(mut p: Color, value: f32) -> Color {
    p[3] = byte(p[3] as f32 * value);
    p
}
pub(super) fn overlay(dst: &mut RgbaImage, src: &RgbaImage, dx: i64, dy: i64) {
    let left = dx.max(0).min(dst.width() as i64);
    let right = (dx + src.width() as i64).clamp(0, dst.width() as i64);
    if left >= right {
        return;
    }
    rows(dst, |y, row| {
        let sy = y as i64 - dy;
        if !(0..src.height() as i64).contains(&sy) {
            return;
        }
        let offset = (sy as usize * src.width() as usize + (left - dx) as usize) * 4;
        let target = &mut row[left as usize * 4..right as usize * 4];
        for (d, s) in target
            .chunks_exact_mut(4)
            .zip(src.as_raw()[offset..].chunks_exact(4))
        {
            if s[3] == 255 {
                d.copy_from_slice(s);
            } else if s[3] != 0 {
                let c = over([d[0], d[1], d[2], d[3]], [s[0], s[1], s[2], s[3]]);
                d.copy_from_slice(&c);
            }
        }
    });
}
pub(super) fn canvas(img: &RgbaImage, w: u32, h: u32, x: i64, y: i64, color: Color) -> RgbaImage {
    let mut out = RgbaImage::from_pixel(w, h, Rgba(color));
    overlay(&mut out, img, x, y);
    out
}
pub(super) fn gradient(w: u32, h: u32, g: &Gradient) -> RgbaImage {
    let mut stops: Vec<_> = g.stops.iter().filter(|s| s.position.is_finite()).collect();
    stops.sort_by(|a, b| a.position.total_cmp(&b.position));
    if stops.is_empty() {
        return RgbaImage::new(w, h);
    }
    let (sin, cos) = g.angle.to_radians().sin_cos();
    let dx = w.saturating_sub(1) as f32 * cos;
    let dy = h.saturating_sub(1) as f32 * sin;
    let span = (dx.abs() + dy.abs()).max(f32::EPSILON);
    let start = dx.min(0.) + dy.min(0.);
    // Interpolate stops once, independently of image area.
    let mut next = 0;
    let lut: [Color; 1025] = std::array::from_fn(|i| {
        let t = i as f32 / 1024.;
        while next < stops.len() && stops[next].position <= t {
            next += 1;
        }
        if next == 0 {
            return stops[0].color;
        }
        if next == stops.len() {
            return stops[next - 1].color;
        }
        let (a, b) = (stops[next - 1], stops[next]);
        let u = (t - a.position) / (b.position - a.position);
        std::array::from_fn(|k| byte(a.color[k] as f32 * (1. - u) + b.color[k] as f32 * u))
    });
    surface(w, h, |x, y| {
        lut[(((x as f32 * cos + y as f32 * sin - start) / span).clamp(0., 1.) * 1024.).round()
            as usize]
    })
}
pub(super) fn load(path: &str) -> Option<RgbaImage> {
    if path.trim().is_empty() {
        return None;
    }
    crate::codec::load_image(std::path::Path::new(path))
        .ok()
        .filter(|i| i.width() > 0 && i.height() > 0)
}
pub(super) fn near(a: Color, b: Color, t: u8) -> bool {
    (a[3] == 0 && b[3] == 0) || a.iter().zip(b).all(|(&x, y)| x.abs_diff(y) <= t)
}
pub(super) fn placed(p: Placement, canvas: [u32; 2], size: [u32; 2], offset: [i32; 2]) -> [i64; 2] {
    use Placement::*;
    let x = i64::from(canvas[0]) - i64::from(size[0]);
    let y = i64::from(canvas[1]) - i64::from(size[1]);
    let [dx, dy] = offset.map(i64::from);
    [
        match p {
            TopLeft | CenterLeft | BottomLeft => dx,
            TopCenter | Center | BottomCenter => x / 2 + dx,
            _ => x - dx,
        },
        match p {
            TopLeft | TopCenter | TopRight => dy,
            CenterLeft | Center | CenterRight => y / 2 + dy,
            _ => y - dy,
        },
    ]
}
