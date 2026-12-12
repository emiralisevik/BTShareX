use super::{raster::*, *};
use image::imageops;

pub(super) fn apply(e: &Effect, mut img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    match *e {
        Effect::AutoCrop {
            sides,
            padding,
            tolerance,
        } => trim(img, sides, padding, tolerance),
        Effect::Crop { margins } => {
            let [l, t, r, b] = margins.map(|v| i64::from(v.max(0)));
            if l + r >= w as i64 || t + b >= h as i64 {
                return img;
            }
            imageops::crop_imm(
                &img,
                l as u32,
                t as u32,
                w - (l + r) as u32,
                h - (t + b) as u32,
            )
            .to_image()
        }
        Effect::Canvas {
            margins,
            percent,
            color,
        } => {
            let mut m = margins.map(i64::from);
            if percent {
                for (v, n) in m.iter_mut().zip([w, h, w, h]) {
                    *v = *v * i64::from(n) / 100;
                }
            }
            let [l, t, r, b] = m;
            let Some((nw, nh)) = dimensions(i64::from(w) + l + r, i64::from(h) + t + b) else {
                return img;
            };
            canvas(&img, nw, nh, l, t, color)
        }
        Effect::Flip {
            horizontal,
            vertical,
        } => {
            if horizontal {
                imageops::flip_horizontal_in_place(&mut img);
            }
            if vertical {
                imageops::flip_vertical_in_place(&mut img);
            }
            img
        }
        Effect::ForceProportions { ratio, grow, color } => {
            let Some((nw, nh)) = proportions(w, h, ratio, grow) else {
                return img;
            };
            let dx = (i64::from(nw) - i64::from(w)) / 2;
            let dy = (i64::from(nh) - i64::from(h)) / 2;
            if grow {
                canvas(&img, nw, nh, dx, dy, color)
            } else {
                imageops::crop_imm(&img, (-dx) as u32, (-dy) as u32, nw, nh).to_image()
            }
        }
        Effect::Resize {
            width,
            height,
            mode,
            when,
        } => {
            let Some((nw, nh)) = resize_dimensions(w, h, width, height, mode) else {
                return img;
            };
            if (when == ResizeWhen::IfBigger && w <= nw && h <= nh)
                || (when == ResizeWhen::IfSmaller && w >= nw && h >= nh)
            {
                return img;
            }
            if mode == ResizeMode::Cover && width > 0 && height > 0 {
                cover(&img, nw, nh)
            } else {
                resize(img, nw, nh)
            }
        }
        Effect::Scale {
            width_percent,
            height_percent,
        } => {
            let dim = |p: f32, n: u32| {
                if p > 0. {
                    (n as f64 * f64::from(p) / 100.).round().max(1.) as u32
                } else {
                    0
                }
            };
            let Some((nw, nh)) = resize_dimensions(
                w,
                h,
                dim(width_percent, w),
                dim(height_percent, h),
                ResizeMode::Stretch,
            ) else {
                return img;
            };
            resize(img, nw, nh)
        }
        Effect::Rotate {
            angle,
            auto_resize,
            color,
        } => rotate(img, angle, auto_resize, color),
        Effect::RoundedCorners { radius } => rounded(img, radius),
        Effect::Skew { offset: [dx, dy] } => {
            if dx == 0 && dy == 0 {
                return img;
            }
            let Some((nw, nh)) = dimensions(
                i64::from(w) + i64::from(dx).abs(),
                i64::from(h) + i64::from(dy).abs(),
            ) else {
                return img;
            };
            let (sx, sy) = (f64::from(dx) / f64::from(h), f64::from(dy) / f64::from(w));
            let det = 1. - sx * sy;
            if det.abs() < 1e-8 {
                return img;
            }
            surface(nw, nh, |x, y| {
                let x = f64::from(x) + 0.5 + f64::from(dx.min(0));
                let y = f64::from(y) + 0.5 + f64::from(dy.min(0));
                sample(&img, (x - sx * y) / det - 0.5, (y - sy * x) / det - 0.5)
            })
        }
        _ => unreachable!("effect dispatched by catalog"),
    }
}

pub(super) fn trim(img: RgbaImage, sides: [bool; 4], padding: u32, tolerance: u8) -> RgbaImage {
    let (w, h) = img.dimensions();
    let bg = img.get_pixel(0, 0).0;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if !near(p.0, bg, tolerance) {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x0 >= x1 || y0 >= y1 {
        return img;
    }
    x0 = if sides[0] {
        x0.saturating_sub(padding)
    } else {
        0
    };
    y0 = if sides[1] {
        y0.saturating_sub(padding)
    } else {
        0
    };
    x1 = if sides[2] {
        x1.saturating_add(padding).min(w)
    } else {
        w
    };
    y1 = if sides[3] {
        y1.saturating_add(padding).min(h)
    } else {
        h
    };
    if (x0, y0, x1, y1) == (0, 0, w, h) {
        img
    } else {
        imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image()
    }
}

pub(super) fn proportions(w: u32, h: u32, ratio: [u32; 2], grow: bool) -> Option<(u32, u32)> {
    if ratio.contains(&0) {
        return None;
    }
    let r = f64::from(ratio[0]) / f64::from(ratio[1]);
    let change_width = (f64::from(w) / f64::from(h) < r) == grow;
    let dimension = |v: f64| {
        if grow {
            v.ceil() as i64
        } else {
            v.floor().max(1.) as i64
        }
    };
    if change_width {
        dimensions(dimension(f64::from(h) * r), i64::from(h))
    } else {
        dimensions(i64::from(w), dimension(f64::from(w) / r))
    }
}
pub(super) fn resize_dimensions(
    w: u32,
    h: u32,
    nw: u32,
    nh: u32,
    mode: ResizeMode,
) -> Option<(u32, u32)> {
    let (w, h) = (f64::from(w), f64::from(h));
    let (nw, nh) = match (nw, nh) {
        (0, 0) => return None,
        (0, y) => ((w * f64::from(y) / h).round().max(1.) as i64, i64::from(y)),
        (x, 0) => (i64::from(x), (h * f64::from(x) / w).round().max(1.) as i64),
        (x, y) if mode == ResizeMode::Fit => {
            let scale = (f64::from(x) / w).min(f64::from(y) / h);
            (
                (w * scale).round().max(1.) as i64,
                (h * scale).round().max(1.) as i64,
            )
        }
        (x, y) => (i64::from(x), i64::from(y)),
    };
    dimensions(nw, nh)
}
pub(super) fn resize(mut img: RgbaImage, w: u32, h: u32) -> RgbaImage {
    if img.dimensions() == (w, h) {
        return img;
    }
    // imageops filters channels independently. Associate RGB with coverage before filtering.
    premultiply(&mut img);
    let mut result = imageops::resize(&img, w, h, imageops::FilterType::Triangle);
    unpremultiply(&mut result);
    result
}
pub(super) fn premultiply(img: &mut RgbaImage) {
    paint(img, |_, _, mut p| {
        if p[3] < 255 {
            for k in 0..3 {
                p[k] = ((p[k] as u16 * p[3] as u16 + 127) / 255) as u8;
            }
        }
        p
    });
}
pub(super) fn unpremultiply(img: &mut RgbaImage) {
    paint(img, |_, _, mut p| {
        if p[3] > 0 && p[3] < 255 {
            for k in 0..3 {
                p[k] = ((p[k] as u16 * 255 + p[3] as u16 / 2) / p[3] as u16).min(255) as u8;
            }
        }
        p
    });
}
pub(super) fn cover(img: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    let (iw, ih) = img.dimensions();
    let Some((cw, ch)) = proportions(iw, ih, [w, h], false) else {
        return RgbaImage::new(w, h);
    };
    resize(
        imageops::crop_imm(img, (iw - cw) / 2, (ih - ch) / 2, cw, ch).to_image(),
        w,
        h,
    )
}
pub(super) fn rounded(mut img: RgbaImage, radius: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let r = (radius as f32).min(w.min(h) as f32 * 0.5);
    if r == 0. {
        return img;
    }
    // Only the four corner squares need coverage evaluation.
    rows(&mut img, |y, row| {
        let dy = (r - (y.min(h - 1 - y) as f32 + 0.5)).max(0.);
        if dy == 0. {
            return;
        }
        for x in 0..(r.ceil() as u32).min(w / 2 + w % 2) {
            let dx = (r - x as f32 - 0.5).max(0.);
            let a = (r + 0.5 - dx.hypot(dy)).clamp(0., 1.);
            let i = x as usize * 4 + 3;
            row[i] = byte(row[i] as f32 * a);
            let j = (w - 1 - x) as usize * 4 + 3;
            if i != j {
                row[j] = byte(row[j] as f32 * a);
            }
        }
    });
    img
}

fn sample(img: &RgbaImage, x: f64, y: f64) -> Color {
    if x <= -1. || y <= -1. || x >= f64::from(img.width()) || y >= f64::from(img.height()) {
        return CLEAR;
    }
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let fx = (x - x.floor()) as f32;
    let fy = (y - y.floor()) as f32;
    let mut sum = [0.; 4];
    for (sy, wy) in [(y0, 1. - fy), (y0 + 1, fy)] {
        for (sx, wx) in [(x0, 1. - fx), (x0 + 1, fx)] {
            if sx < 0 || sy < 0 || sx >= i64::from(img.width()) || sy >= i64::from(img.height()) {
                continue;
            }
            let p = img.get_pixel(sx as u32, sy as u32);
            let a = p[3] as f32 * wx * wy;
            for k in 0..3 {
                sum[k] += p[k] as f32 * a;
            }
            sum[3] += a;
        }
    }
    if sum[3] <= 0. {
        return CLEAR;
    }
    [
        byte(sum[0] / sum[3]),
        byte(sum[1] / sum[3]),
        byte(sum[2] / sum[3]),
        byte(sum[3]),
    ]
}
fn rotate(img: RgbaImage, angle: f32, expand: bool, bg: Color) -> RgbaImage {
    if !angle.is_finite() || angle.rem_euclid(360.) == 0. {
        return img;
    }
    let (s, c) = f64::from(angle).to_radians().sin_cos();
    let (w, h) = (f64::from(img.width()), f64::from(img.height()));
    let (nw, nh) = if expand {
        let ceil = |n: f64| (n - 1e-9).ceil() as i64;
        let Some(size) = dimensions(
            ceil(w * c.abs() + h * s.abs()),
            ceil(w * s.abs() + h * c.abs()),
        ) else {
            return img;
        };
        size
    } else {
        img.dimensions()
    };
    surface(nw, nh, |x, y| {
        let x = f64::from(x) + 0.5 - f64::from(nw) / 2.;
        let y = f64::from(y) + 0.5 - f64::from(nh) / 2.;
        over(
            bg,
            sample(
                &img,
                c * x + s * y + w / 2. - 0.5,
                -s * x + c * y + h / 2. - 0.5,
            ),
        )
    })
}
