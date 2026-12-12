use super::{
    geometry::{premultiply, unpremultiply},
    raster::*,
    *,
};
use rand::Rng;
use rayon::prelude::*;
#[path = "blur.rs"]
mod blur;

pub(super) fn apply(e: &Effect, mut img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    match *e {
        Effect::Blur { radius } | Effect::GaussianBlur { radius } => {
            if radius == 0 {
                return img;
            }
            premultiply(&mut img);
            if matches!(e, Effect::Blur { .. }) {
                blur::boxes::<4>(
                    &mut img,
                    w as usize,
                    h as usize,
                    &[radius.min(512) as usize],
                );
            } else {
                blur::boxes::<4>(
                    &mut img,
                    w as usize,
                    h as usize,
                    &blur::gaussian_radii(radius),
                );
            }
            unpremultiply(&mut img);
            img
        }
        Effect::ColorDepth { bits } => {
            let levels = (1u32 << bits.clamp(1, 8)) - 1;
            let lut: [u8; 256] = std::array::from_fn(|i| {
                (((i as u32 * levels + 127) / 255 * 255 + levels / 2) / levels) as u8
            });
            paint(&mut img, |_, _, [r, g, b, a]| {
                [lut[r as usize], lut[g as usize], lut[b as usize], a]
            });
            img
        }
        Effect::MatrixConvolution {
            ref kernel,
            factor,
            offset,
        } => {
            if !matches!(kernel.len(), 9 | 25) || !factor.is_finite() || factor == 0. {
                return img;
            }
            convolution(&img, kernel, factor, offset)
        }
        Effect::EdgeDetect {} => {
            convolution(&img, &[-1., -1., -1., 0., 0., 0., 1., 1., 1.], 1., 127.)
        }
        Effect::Emboss {} => convolution(&img, &[-1., 0., -1., 0., 4., 0., -1., 0., -1.], 1., 127.),
        Effect::MeanRemoval {} => {
            convolution(&img, &[-1., -1., -1., -1., 9., -1., -1., -1., -1.], 1., 0.)
        }
        Effect::Sharpen {} => convolution(&img, &[0., -2., 0., -2., 11., -2., 0., -2., 0.], 3., 0.),
        Effect::Smooth {} => convolution(&img, &[1.; 9], 9., 0.),
        Effect::Glow {
            radius,
            strength,
            color,
            offset,
        } => shadow(img, radius, strength, offset, color, true),
        Effect::Shadow {
            radius,
            opacity,
            offset,
            color,
            auto_resize,
        } => shadow(img, radius, opacity, offset, color, auto_resize),
        Effect::Outline {
            size,
            padding,
            color,
            outline_only,
        } => {
            let distance = distance_field(w as usize, h as usize, |i| img.as_raw()[4 * i + 3]);
            paint(&mut img, |x, y, p| {
                let d = distance[y as usize * w as usize + x as usize];
                let inner = d - padding as f32;
                let outer = (padding as f32 + size as f32 + 1.) - d;
                let ring = opacity(color, inner.min(outer).clamp(0., 1.));
                if outline_only {
                    ring
                } else {
                    over(p, ring)
                }
            });
            img
        }
        Effect::Pixelate {
            size,
            border_size,
            border_color,
        } => pixelate(&img, size, border_size, border_color),
        Effect::RgbSplit { red, green, blue } => surface(w, h, |x, y| {
            let fetch = |[dx, dy]: [i32; 2]| {
                img.get_pixel(
                    (i64::from(x) - i64::from(dx)).clamp(0, i64::from(w - 1)) as u32,
                    (i64::from(y) - i64::from(dy)).clamp(0, i64::from(h - 1)) as u32,
                )
            };
            let (r, g, b) = (fetch(red), fetch(green), fetch(blue));
            [
                (u16::from(r[0]) * u16::from(r[3]) / 255) as u8,
                (u16::from(g[1]) * u16::from(g[3]) / 255) as u8,
                (u16::from(b[2]) * u16::from(b[3]) / 255) as u8,
                ((u16::from(r[3]) + u16::from(g[3]) + u16::from(b[3])) / 3) as u8,
            ]
        }),
        Effect::Reflection {
            percentage,
            max_alpha,
            min_alpha,
            offset,
            skew,
        } => {
            let rh = (u64::from(h) * u64::from(percentage.clamp(1, 100)) / 100).max(1) as u32;
            let top = i64::from(h) + i64::from(offset);
            let Some((nw, nh)) = dimensions(
                i64::from(w) + i64::from(skew).abs(),
                i64::from(h).max(top + i64::from(rh)),
            ) else {
                return img;
            };
            surface(nw, nh, |x, y| {
                let base = if x < w && y < h {
                    img.get_pixel(x, y).0
                } else {
                    CLEAR
                };
                let sy = i64::from(y) - top;
                if !(0..i64::from(rh)).contains(&sy) {
                    return base;
                }
                let t = sy as f32 / rh.saturating_sub(1).max(1) as f32;
                let sx = i64::from(x) - (skew as f32 * t).round() as i64 + i64::from(skew.min(0));
                if !(0..i64::from(w)).contains(&sx) {
                    return base;
                }
                let mut p = img.get_pixel(sx as u32, h - 1 - sy as u32).0;
                p[3] = p[3].min(byte(max_alpha as f32 * (1. - t) + min_alpha as f32 * t));
                over(base, p)
            })
        }
        Effect::Slice { height, shift } => {
            let lo = height[0].min(height[1]).clamp(1, h);
            let hi = height[0].max(height[1]).clamp(lo, h);
            let mut rng = rand::thread_rng();
            let mut offsets = Vec::with_capacity(h as usize);
            while offsets.len() < h as usize {
                let n = rng.gen_range(lo..=hi) as usize;
                let dx = i64::from(rng.gen_range(shift[0].min(shift[1])..=shift[0].max(shift[1])));
                let dx = if rng.gen_bool(0.5) { -dx } else { dx };
                offsets.resize((offsets.len() + n).min(h as usize), dx);
            }
            surface(w, h, |x, y| {
                let sx = i64::from(x) - offsets[y as usize];
                if (0..i64::from(w)).contains(&sx) {
                    img.get_pixel(sx as u32, y).0
                } else {
                    CLEAR
                }
            })
        }
        Effect::TornEdge {
            depth,
            range,
            sides,
            curved,
        } => edges(img, depth, range, sides, Some(curved)),
        Effect::WaveEdge {
            depth,
            range,
            sides,
        } => edges(img, depth, range, sides, None),
        _ => unreachable!("effect dispatched by catalog"),
    }
}

fn convolution(img: &RgbaImage, kernel: &[f32], factor: f32, bias: f32) -> RgbaImage {
    let n = if kernel.len() == 25 { 5 } else { 3 };
    // Compile taps once so zero coefficients need no samples in the pixel loop.
    let taps: Vec<_> = kernel
        .iter()
        .enumerate()
        .filter(|(_, v)| **v != 0.)
        .map(|(i, &v)| {
            (
                (i % n) as i64 - (n / 2) as i64,
                (i / n) as i64 - (n / 2) as i64,
                v / factor,
            )
        })
        .collect();
    let (w, h) = img.dimensions();
    surface(w, h, |x, y| {
        let mut sum = [bias; 3];
        for &(dx, dy, v) in &taps {
            let px = (i64::from(x) + dx).clamp(0, i64::from(w) - 1) as u32;
            let py = (i64::from(y) + dy).clamp(0, i64::from(h) - 1) as u32;
            let p = img.get_pixel(px, py);
            for k in 0..3 {
                sum[k] += p[k] as f32 * v;
            }
        }
        [
            byte(sum[0]),
            byte(sum[1]),
            byte(sum[2]),
            img.get_pixel(x, y)[3],
        ]
    })
}
pub(super) fn shadow(
    img: RgbaImage,
    radius: u32,
    strength: f32,
    offset: [i32; 2],
    color: Color,
    expand: bool,
) -> RgbaImage {
    let (w, h) = img.dimensions();
    let r = i64::from(radius.min(512));
    let [dx, dy] = offset.map(i64::from);
    let Some((mw, mh)) = dimensions(i64::from(w) + 2 * r, i64::from(h) + 2 * r) else {
        return img;
    };
    let (nw, nh, ox, oy) = if expand {
        let Some((nw, nh)) = dimensions(i64::from(mw) + dx.abs(), i64::from(mh) + dy.abs()) else {
            return img;
        };
        (nw, nh, r - dx.min(0), r - dy.min(0))
    } else {
        (w, h, 0, 0)
    };
    let mut mask = vec![0; mw as usize * mh as usize];
    mask.par_chunks_mut(mw as usize)
        .skip(r as usize)
        .take(h as usize)
        .enumerate()
        .for_each(|(y, row)| {
            let start = y * w as usize * 4;
            for (d, p) in row[r as usize..]
                .iter_mut()
                .zip(img.as_raw()[start..start + w as usize * 4].chunks_exact(4))
            {
                *d = p[3];
            }
        });
    blur::boxes::<1>(
        &mut mask,
        mw as usize,
        mh as usize,
        &blur::gaussian_radii(radius),
    );
    let mut result = surface(nw, nh, |x, y| {
        let mx = i64::from(x) - ox - dx + r;
        let my = i64::from(y) - oy - dy + r;
        if !(0..i64::from(mw)).contains(&mx) || !(0..i64::from(mh)).contains(&my) {
            return CLEAR;
        }
        opacity(
            color,
            mask[my as usize * mw as usize + mx as usize] as f32 * strength.max(0.) / 255.,
        )
    });
    overlay(&mut result, &img, ox, oy);
    result
}

// Two chamfer sweeps approximate Euclidean distance to the nearest covered pixel.
// Also used to stroke antialiased glyph masks without repeatedly drawing the glyphs.
pub(super) fn distance_field(w: usize, h: usize, alpha: impl Fn(usize) -> u8) -> Vec<f32> {
    let mut d: Vec<_> = (0..w * h)
        .map(|i| match alpha(i) {
            0 => f32::INFINITY,
            a => 1. - a as f32 / 255.,
        })
        .collect();
    let diag = std::f32::consts::SQRT_2;
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let mut v = d[i];
            if x > 0 {
                v = v.min(d[i - 1] + 1.);
            }
            if y > 0 {
                v = v.min(d[i - w] + 1.);
                if x > 0 {
                    v = v.min(d[i - w - 1] + diag);
                }
                if x + 1 < w {
                    v = v.min(d[i - w + 1] + diag);
                }
            }
            d[i] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let i = y * w + x;
            let mut v = d[i];
            if x + 1 < w {
                v = v.min(d[i + 1] + 1.);
            }
            if y + 1 < h {
                v = v.min(d[i + w] + 1.);
                if x > 0 {
                    v = v.min(d[i + w - 1] + diag);
                }
                if x + 1 < w {
                    v = v.min(d[i + w + 1] + diag);
                }
            }
            d[i] = v;
        }
    }
    d
}
fn pixelate(img: &RgbaImage, size: u32, border: u32, color: Color) -> RgbaImage {
    let (w, h) = img.dimensions();
    let size = size.clamp(1, w.max(h));
    let blocks = surface(w.div_ceil(size), h.div_ceil(size), |bx, by| {
        let mut sum = [0u64; 4];
        let mut n = 0;
        for y in by * size..((by + 1).saturating_mul(size)).min(h) {
            for x in bx * size..((bx + 1).saturating_mul(size)).min(w) {
                let p = img.get_pixel(x, y);
                for k in 0..3 {
                    sum[k] += u64::from(p[k]) * u64::from(p[3]);
                }
                sum[3] += u64::from(p[3]);
                n += 1;
            }
        }
        let a = sum[3].max(1);
        [
            (sum[0] / a) as u8,
            (sum[1] / a) as u8,
            (sum[2] / a) as u8,
            (sum[3] / n) as u8,
        ]
    });
    surface(w, h, |x, y| {
        let p = blocks.get_pixel(x / size, y / size).0;
        if x % size < border || y % size < border {
            over(p, color)
        } else {
            p
        }
    })
}
fn edges(
    mut img: RgbaImage,
    depth: u32,
    range: u32,
    sides: [bool; 4],
    torn: Option<bool>,
) -> RgbaImage {
    let (w, h) = img.dimensions();
    let period = range.clamp(1, 65536);
    let mut rng = rand::thread_rng();
    let mut edge = |length: u32, limit: u32| {
        let mut a = rng.gen::<f32>();
        let mut b = rng.gen::<f32>();
        let amplitude = (depth as f32).min(limit as f32 * 0.49);
        (0..length)
            .map(|i| {
                let mut t = (i % period) as f32 / period as f32;
                let wave = if let Some(curve) = torn {
                    if i % period == 0 {
                        a = b;
                        b = rng.gen();
                    }
                    if curve {
                        t = t * t * (3. - 2. * t);
                    }
                    a + (b - a) * t
                } else {
                    0.5 - 0.5 * (t * std::f32::consts::TAU).cos()
                };
                amplitude * wave
            })
            .collect::<Vec<_>>()
    };
    let (l, t, r, b) = (edge(h, w), edge(w, h), edge(h, w), edge(w, h));
    paint(&mut img, |x, y, p| {
        let mut cov = 1.0f32;
        for (on, d) in sides.iter().zip([
            x as f32 - l[y as usize],
            y as f32 - t[x as usize],
            (w - 1 - x) as f32 - r[y as usize],
            (h - 1 - y) as f32 - b[x as usize],
        ]) {
            if *on {
                cov = cov.min(d + 1.);
            }
        }
        opacity(p, cov.clamp(0., 1.))
    });
    img
}
