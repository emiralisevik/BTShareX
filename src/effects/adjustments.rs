use super::{raster::*, *};
const LUMA: [f32; 3] = [0.212671, 0.715160, 0.072169];
fn perceived(p: Color) -> u8 {
    let [r, g, b, _] = p.map(f32::from);
    (0.299 * r * r + 0.587 * g * g + 0.114 * b * b).sqrt() as u8
}
fn lut(img: &mut RgbaImage, f: impl Fn(f32) -> f32) {
    let table: [u8; 256] = std::array::from_fn(|i| byte(f(i as f32)));
    paint(img, |_, _, [r, g, b, a]| {
        [table[r as usize], table[g as usize], table[b as usize], a]
    });
}
fn matrix(img: &mut RgbaImage, m: [[f32; 5]; 4]) {
    paint(img, |_, _, p| {
        let [r, g, b, a] = p.map(f32::from);
        m.map(|v| byte(v[0] * r + v[1] * g + v[2] * b + v[3] * a + v[4] * 255.))
    });
}
pub(super) fn apply(e: &Effect, mut img: RgbaImage) -> RgbaImage {
    let [lr, lg, lb] = LUMA;
    match *e {
        Effect::Alpha { value, addition } => paint(&mut img, |_, _, [r, g, b, a]| {
            [r, g, b, byte(a as f32 * value + addition * 255.)]
        }),
        Effect::BlackWhite {} => paint(&mut img, |_, _, [r, g, b, a]| {
            let v = byte(1.5 * (f32::from(r) + f32::from(g) + f32::from(b)) - 255.);
            [v, v, v, a]
        }),
        Effect::Brightness { value } => lut(&mut img, |v| v + value * 255.),
        Effect::Contrast { value } => lut(&mut img, |v| v * value),
        Effect::Gamma { value } => lut(&mut img, |v| {
            (v / 255.).powf(1. / value.clamp(0.1, 5.)) * 255.
        }),
        Effect::Inverse {} => lut(&mut img, |v| 255. - v),
        Effect::Grayscale { value } => paint(&mut img, |_, _, [r, g, b, a]| {
            let v = byte((lr * r as f32 + lg * g as f32 + lb * b as f32) * value);
            [v, v, v, a]
        }),
        Effect::Saturation { value } => paint(&mut img, |_, _, p| {
            let [r, g, b, _] = p.map(f32::from);
            let l = (lr * r + lg * g + lb * b) * (1. - value);
            [
                byte(l + r * value),
                byte(l + g * value),
                byte(l + b * value),
                p[3],
            ]
        }),
        Effect::Colorize { color, value } => paint(&mut img, |_, _, p| {
            let l = (lr * p[0] as f32 + lg * p[1] as f32 + lb * p[2] as f32) * value / 255.;
            let mut out = p;
            for k in 0..3 {
                out[k] = byte(l * color[k] as f32 + (1. - value) * p[k] as f32);
            }
            out
        }),
        Effect::Hue { angle } => {
            let (s, c) = angle.to_radians().sin_cos();
            matrix(
                &mut img,
                [
                    [
                        lr + c * (1. - lr) - s * lr,
                        lg - c * lg - s * lg,
                        lb - c * lb + s * (1. - lb),
                        0.,
                        0.,
                    ],
                    [
                        lr - c * lr + s * 0.143,
                        lg + c * (1. - lg) + s * 0.14,
                        lb - c * lb - s * 0.283,
                        0.,
                        0.,
                    ],
                    [
                        lr - c * lr - s * (1. - lr),
                        lg - c * lg + s * lg,
                        lb + c * (1. - lb) + s * lb,
                        0.,
                        0.,
                    ],
                    IDENTITY[3],
                ],
            );
        }
        Effect::Sepia { value } => matrix(
            &mut img,
            [
                [0.393 * value, 0.769 * value, 0.189 * value, 0., 0.],
                [0.349 * value, 0.686 * value, 0.168 * value, 0., 0.],
                [0.272 * value, 0.534 * value, 0.131 * value, 0., 0.],
                IDENTITY[3],
            ],
        ),
        Effect::ColorMatrix { matrix: m } => matrix(&mut img, m),
        Effect::Polaroid {} => matrix(
            &mut img,
            [
                [1.438, -0.122, -0.016, 0., -0.03],
                [-0.062, 1.378, -0.016, 0., 0.05],
                [-0.062, -0.122, 1.483, 0., -0.02],
                IDENTITY[3],
            ],
        ),
        Effect::ReplaceColor {
            source,
            auto_source,
            target,
            threshold,
        } => {
            let source = if auto_source {
                img.get_pixel(0, 0).0
            } else {
                source
            };
            paint(&mut img, |_, _, p| {
                if p.iter()
                    .zip(source)
                    .all(|(&c, s)| c.abs_diff(s) <= threshold)
                {
                    target
                } else {
                    p
                }
            });
        }
        Effect::SelectiveColor {
            light,
            dark,
            palette_size,
        } => {
            let count = palette_size.clamp(2, 100);
            let palette: Vec<_> = (0..count)
                .map(|i| {
                    let t = i as f32 / (count - 1) as f32;
                    let p = std::array::from_fn(|k| {
                        byte((1. - t) * light[k] as f32 + t * dark[k] as f32)
                    });
                    (perceived(p), p)
                })
                .collect();
            let table: [Color; 256] = std::array::from_fn(|i| {
                palette
                    .iter()
                    .min_by_key(|(l, _)| l.abs_diff(i as u8))
                    .map_or(light, |(_, p)| *p)
            });
            paint(&mut img, |_, _, p| {
                let [r, g, b, _] = table[perceived(p) as usize];
                [r, g, b, p[3]]
            });
        }
        _ => unreachable!("effect dispatched by catalog"),
    }
    img
}
