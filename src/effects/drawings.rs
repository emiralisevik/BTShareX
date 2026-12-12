use super::{
    geometry::{proportions, resize, resize_dimensions},
    raster::*,
    *,
};
use ab_glyph::{point, Font, FontArc, Glyph, ScaleFont};
use rand::Rng;
use std::{path::Path, sync::OnceLock};

pub(super) fn apply(e: &Effect, mut img: RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    match e {
        Effect::Background {
            color,
            use_gradient,
            gradient: g,
        } => {
            if *use_gradient {
                let mut bg = gradient(w, h, g);
                overlay(&mut bg, &img, 0, 0);
                bg
            } else {
                paint(&mut img, |_, _, p| over(*color, p));
                img
            }
        }
        Effect::BackgroundImage { path, center, tile } => {
            let Some(bg) = load(path) else {
                return img;
            };
            let mut out = if *tile {
                let pos = if *center {
                    Placement::Center
                } else {
                    Placement::TopLeft
                };
                let offset = placed(pos, [w, h], [bg.width(), bg.height()], [0, 0]);
                surface(w, h, |x, y| tiled(&bg, x, y, offset))
            } else {
                let (iw, ih) = bg.dimensions();
                let Some((cw, ch)) = proportions(iw, ih, [w, h], false) else {
                    return img;
                };
                let (x, y) = if *center {
                    ((iw - cw) / 2, (ih - ch) / 2)
                } else {
                    (0, 0)
                };
                resize(
                    image::imageops::crop_imm(&bg, x, y, cw, ch).to_image(),
                    w,
                    h,
                )
            };
            overlay(&mut out, &img, 0, 0);
            out
        }
        Effect::Checkerboard {
            size,
            color,
            color2,
        } => {
            let n = (*size).max(1);
            paint(&mut img, |x, y, p| {
                over(
                    if (x / n ^ y / n) & 1 == 0 {
                        *color
                    } else {
                        *color2
                    },
                    p,
                )
            });
            img
        }
        Effect::Border {
            size,
            outside,
            dashed,
            color,
        } => {
            if *size == 0 {
                return img;
            }
            if *outside {
                let n = i64::from(*size);
                let Some((nw, nh)) = dimensions(i64::from(w) + 2 * n, i64::from(h) + 2 * n) else {
                    return img;
                };
                img = canvas(&img, nw, nh, n, n, CLEAR);
            }
            let (w, h) = img.dimensions();
            paint(&mut img, |x, y, p| {
                let (right, bottom) = (w - 1 - x, h - 1 - y);
                let d = x.min(right).min(y).min(bottom);
                if d >= *size {
                    return p;
                }
                let pos = if d == y {
                    u64::from(x)
                } else if d == right {
                    u64::from(w) + u64::from(y)
                } else if d == bottom {
                    u64::from(w) + u64::from(h) + u64::from(right)
                } else {
                    2 * u64::from(w) + u64::from(h) + u64::from(bottom)
                };
                if !dashed || pos / (3 * u64::from(*size)) % 2 == 0 {
                    over(p, *color)
                } else {
                    p
                }
            });
            img
        }
        Effect::Image {
            path,
            placement,
            offset,
            opacity: alpha,
            size_mode,
            size,
            tile,
            auto_hide,
        } => {
            let Some(mut mark) = load(path) else {
                return img;
            };
            let (mw, mh) = mark.dimensions();
            if *size_mode != ImageSizeMode::Original {
                let percent = |v: u32, n: u32| {
                    (u64::from(v) * u64::from(n) / 100).min(u64::from(u32::MAX)) as u32
                };
                let [nw, nh] = match size_mode {
                    ImageSizeMode::PercentOfCanvas => [percent(size[0], w), percent(size[1], h)],
                    ImageSizeMode::PercentOfWatermark => {
                        [percent(size[0], mw), percent(size[1], mh)]
                    }
                    _ => *size,
                };
                if nw != 0 || nh != 0 {
                    let Some((nw, nh)) = resize_dimensions(mw, mh, nw, nh, ResizeMode::Stretch)
                    else {
                        return img;
                    };
                    mark = resize(mark, nw, nh);
                }
            }
            if *auto_hide && (mark.width() > w || mark.height() > h) {
                return img;
            }
            let origin = placed(*placement, [w, h], [mark.width(), mark.height()], *offset);
            if *alpha != 1. {
                paint(&mut mark, |_, _, p| opacity(p, alpha.clamp(0., 1.)));
            }
            if *tile {
                paint(&mut img, |x, y, p| over(p, tiled(&mark, x, y, origin)));
            } else {
                overlay(&mut img, &mark, origin[0], origin[1]);
            }
            img
        }
        Effect::Particles {
            folder,
            count,
            size_min,
            size_max,
            background,
        } => particles(img, folder, *count, *size_min, *size_max, *background),
        Effect::Text { text, style } | Effect::TextAdvanced { text, style } => {
            watermark(img, text, style)
        }
        _ => unreachable!("effect dispatched by catalog"),
    }
}

fn tiled(src: &RgbaImage, x: u32, y: u32, [dx, dy]: [i64; 2]) -> Color {
    src.get_pixel(
        (i64::from(x) - dx).rem_euclid(i64::from(src.width())) as u32,
        (i64::from(y) - dy).rem_euclid(i64::from(src.height())) as u32,
    )
    .0
}
fn particles(
    mut img: RgbaImage,
    folder: &str,
    count: u32,
    low: u32,
    high: u32,
    behind: bool,
) -> RgbaImage {
    let Ok(items) = std::fs::read_dir(folder) else {
        return img;
    };
    let files: Vec<_> = items
        .filter_map(Result::ok)
        .map(|p| p.path())
        .filter(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|s| {
                matches!(
                    s.to_ascii_lowercase().as_str(),
                    "png"
                        | "bti"
                        | "gif"
                        | "webp"
                        | "jpg"
                        | "jpeg"
                        | "bmp"
                        | "tif"
                        | "tiff"
                        | "ico"
                )
            })
        })
        .collect();
    if files.is_empty() || count == 0 {
        return img;
    }
    let (w, h) = img.dimensions();
    let mut back = if behind {
        Some(RgbaImage::new(w, h))
    } else {
        None
    };
    let mut rng = rand::thread_rng();
    let (lo, hi) = (low.min(high).clamp(1, 2048), low.max(high).clamp(1, 2048));
    for _ in 0..count.min(1000) {
        let path = &files[rng.gen_range(0..files.len())];
        let Ok(src) = crate::codec::load_image(path) else {
            continue;
        };
        if src.width() == 0 || src.height() == 0 {
            continue;
        }
        let size = rng.gen_range(lo..=hi);
        let Some((nw, nh)) =
            resize_dimensions(src.width(), src.height(), size, size, ResizeMode::Fit)
        else {
            continue;
        };
        let mark = resize(src, nw, nh);
        let x = rng.gen_range(0..=w.saturating_sub(nw));
        let y = rng.gen_range(0..=h.saturating_sub(nh));
        overlay(
            back.as_mut().unwrap_or(&mut img),
            &mark,
            i64::from(x),
            i64::from(y),
        );
    }
    if let Some(mut back) = back {
        overlay(&mut back, &img, 0, 0);
        back
    } else {
        img
    }
}

fn font(path: &str) -> Option<FontArc> {
    fn read(path: &Path) -> Option<FontArc> {
        FontArc::try_from_vec(std::fs::read(path).ok()?).ok()
    }
    if !path.is_empty() {
        if let Some(f) = read(Path::new(path)) {
            return Some(f);
        }
    }
    static SYSTEM: OnceLock<Option<FontArc>> = OnceLock::new();
    SYSTEM
        .get_or_init(|| {
            let system = std::env::var_os("WINDIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| "C:/Windows".into())
                .join("Fonts");
            ["segoeui.ttf", "arial.ttf"]
                .iter()
                .find_map(|f| read(&system.join(f)))
        })
        .clone()
}
fn watermark(mut img: RgbaImage, text: &str, style: &TextStyle) -> RgbaImage {
    if text.is_empty() {
        return img;
    }
    let Some(font) = font(&style.font_path) else {
        return img;
    };
    let scale = font.as_scaled(style.font_size.clamp(1., 1024.));
    let line_height = (scale.height() + scale.line_gap()).max(1.);
    let outline = style.outline.min(128);
    let pad = style.padding.min(4096) + outline;
    // Keep typographic advances and ink bounds: negative bearings and multiline descenders
    // must fit even when the box is anchored at the right or bottom edge.
    let mut glyphs = Vec::new();
    let (mut xmin, mut ymin, mut xmax, mut ymax) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    for (line_no, line) in text.split('\n').enumerate() {
        let y = line_no as f32 * line_height + scale.ascent();
        let mut x = 0.;
        let mut prev = None;
        for c in line.trim_end_matches('\r').chars() {
            if c == '\t' {
                x += scale.h_advance(scale.glyph_id(' ')) * 4.;
                prev = None;
                continue;
            }
            let id = scale.glyph_id(c);
            if let Some(p) = prev {
                x += scale.kern(p, id);
            }
            if let Some(g) = font.outline_glyph(Glyph {
                id,
                scale: scale.scale(),
                position: point(x, y),
            }) {
                let b = g.px_bounds();
                xmin = xmin.min(b.min.x);
                ymin = ymin.min(b.min.y);
                xmax = xmax.max(b.max.x);
                ymax = ymax.max(b.max.y);
                glyphs.push(g);
            }
            x += scale.h_advance(id);
            prev = Some(id);
        }
        xmax = xmax.max(x);
        ymax = ymax.max(y - scale.descent());
    }
    let left = xmin.floor() as i64;
    let top = ymin.floor() as i64;
    let Some((tw, th)) = dimensions(
        xmax.ceil() as i64 - left + 2 * i64::from(pad),
        ymax.ceil() as i64 - top + 2 * i64::from(pad),
    ) else {
        return img;
    };
    let (w, h) = img.dimensions();
    if style.auto_hide && (tw > w || th > h) {
        return img;
    }
    let [dx, dy] = placed(style.placement, [w, h], [tw, th], style.offset);
    let mut mask = vec![0u8; tw as usize * th as usize];
    for g in glyphs {
        let bounds = g.px_bounds();
        let gx = bounds.min.x as i64 - left + i64::from(pad);
        let gy = bounds.min.y as i64 - top + i64::from(pad);
        g.draw(|x, y, a| {
            let x = gx + i64::from(x);
            let y = gy + i64::from(y);
            if (0..i64::from(tw)).contains(&x) && (0..i64::from(th)).contains(&y) {
                let pixel = &mut mask[y as usize * tw as usize + x as usize];
                *pixel = byte(255. * a + f32::from(*pixel) * (1. - a));
            }
        });
    }
    let distance =
        (outline > 0).then(|| filters::distance_field(tw as usize, th as usize, |i| mask[i]));
    let index = |x: i64, y: i64| {
        ((0..i64::from(tw)).contains(&x) && (0..i64::from(th)).contains(&y))
            .then(|| y as usize * tw as usize + x as usize)
    };
    let [sx, sy] = style.shadow_offset.map(i64::from);
    paint(&mut img, |x, y, mut p| {
        let (x, y) = (i64::from(x) - dx, i64::from(y) - dy);
        let i = index(x, y);
        if style.background && i.is_some() {
            p = over(p, style.background_color);
        }
        if style.shadow {
            if let Some(j) = index(x - sx, y - sy) {
                p = over(p, opacity(style.shadow_color, mask[j] as f32 / 255.));
            }
        }
        if let Some(i) = i {
            if let Some(d) = &distance {
                p = over(
                    p,
                    opacity(
                        style.outline_color,
                        (outline as f32 + 1. - d[i]).clamp(0., 1.),
                    ),
                );
            }
            p = over(p, opacity(style.color, mask[i] as f32 / 255.));
        }
        p
    });
    img
}
