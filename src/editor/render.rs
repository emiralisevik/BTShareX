//! CPU rasterizer for annotations (tiny-skia + ab_glyph). The editor uses the same code
//! for its preview and for export, so what you see is exactly what gets saved.
//! `t_ms` selects the frame of animated stickers (for animated GIF export).

use super::shapes::*;
use crate::stickers::StickerAnim;
use ab_glyph::{Font, FontArc, OutlineCurve, ScaleFont};
use image::RgbaImage;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::OnceLock;
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, StrokeDash, Transform};

// ------------------------------------------------------------------ fonts

pub const FONT_FAMILIES: &[&str] = &["Segoe UI", "Arial", "Calibri", "Consolas", "Comic Sans MS", "Impact", "Georgia", "Times New Roman"];

fn family_files(family: &str) -> [&'static str; 4] {
    match family {
        "Arial" => ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
        "Calibri" => ["calibri.ttf", "calibrib.ttf", "calibrii.ttf", "calibriz.ttf"],
        "Consolas" => ["consola.ttf", "consolab.ttf", "consolai.ttf", "consolaz.ttf"],
        "Comic Sans MS" => ["comic.ttf", "comicbd.ttf", "comici.ttf", "comicz.ttf"],
        "Impact" => ["impact.ttf", "impact.ttf", "impact.ttf", "impact.ttf"],
        "Georgia" => ["georgia.ttf", "georgiab.ttf", "georgiai.ttf", "georgiaz.ttf"],
        "Times New Roman" => ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
        _ => ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"],
    }
}

fn fonts_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into())).join("Fonts")
}

fn font_cache() -> &'static Mutex<HashMap<String, Option<FontArc>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<FontArc>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_font_file(file: &str, index: u32) -> Option<FontArc> {
    let key = format!("{file}#{index}");
    let mut c = font_cache().lock();
    if let Some(f) = c.get(&key) {
        return f.clone();
    }
    let f = std::fs::read(fonts_dir().join(file)).ok().and_then(|d| ab_glyph::FontVec::try_from_vec_and_index(d, index).ok()).map(FontArc::new);
    c.insert(key, f.clone());
    f
}

pub fn font_for(style: &Style) -> Option<FontArc> {
    let files = family_files(&style.font_family);
    let idx = (style.bold as usize) | ((style.italic as usize) << 1);
    load_font_file(files[idx], 0).or_else(|| load_font_file(files[0], 0)).or_else(|| load_font_file("segoeui.ttf", 0)).or_else(|| load_font_file("arial.ttf", 0))
}

fn fallback_fonts() -> Vec<FontArc> {
    ["seguisym.ttf", "msyh.ttc", "YuGothM.ttc", "malgun.ttf", "Nirmala.ttf", "seguiemj.ttf"].iter().filter_map(|f| load_font_file(f, 0)).collect()
}

// ------------------------------------------------------------------ text layout

pub struct GlyphPos {
    font: FontArc,
    id: ab_glyph::GlyphId,
    x: f32,
    y: f32,
}

/// Lays out text (word-wrapped at `max_w` if > 0). Returns glyphs and the text size.
pub fn layout(style: &Style, text: &str, max_w: f32) -> (Vec<GlyphPos>, f32, f32) {
    let Some(main) = font_for(style) else { return (vec![], 0.0, 0.0) };
    let px = style.font_size.max(4.0);
    CURRENT_PX.with(|p| *p.borrow_mut() = px);
    let fb = fallback_fonts();
    let scaled = main.as_scaled(px);
    let line_h = scaled.ascent() - scaled.descent() + scaled.line_gap();
    let mut glyphs = Vec::new();
    let mut y = scaled.ascent();
    let mut max_line_w = 0f32;
    for para in text.split('\n') {
        let mut x = 0f32;
        let words: Vec<&str> = para.split_inclusive(' ').collect();
        let mut line_has = false;
        for word in words {
            // measure word
            let ww: f32 = word.chars().map(|c| pick(&main, &fb, c).1).sum();
            if max_w > 0.0 && line_has && x + ww > max_w + 0.5 && !word.trim().is_empty() {
                max_line_w = max_line_w.max(x);
                x = 0.0;
                y += line_h;
            }
            for c in word.chars() {
                let (f, adv) = pick(&main, &fb, c);
                let gid = f.glyph_id(c);
                glyphs.push(GlyphPos { font: f.clone(), id: gid, x, y });
                x += adv;
            }
            line_has = true;
        }
        max_line_w = max_line_w.max(x);
        y += line_h;
    }
    (glyphs, max_line_w, (y - scaled.ascent() - scaled.line_gap()).max(1.0))
}

fn pick<'a>(main: &'a FontArc, fb: &'a [FontArc], c: char) -> (&'a FontArc, f32) {
    let use_font = if main.glyph_id(c).0 != 0 || c.is_whitespace() { main } else { fb.iter().find(|f| f.glyph_id(c).0 != 0).unwrap_or(main) };
    let sf = use_font.as_scaled(CURRENT_PX.with(|p| *p.borrow()));
    (use_font, sf.h_advance(use_font.glyph_id(c)))
}

thread_local! {
    static CURRENT_PX: std::cell::RefCell<f32> = const { std::cell::RefCell::new(28.0) };
}

/// Builds a tiny-skia path for laid out glyphs offset by (ox, oy).
fn glyph_path(glyphs: &[GlyphPos], px: f32, ox: f32, oy: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    for g in glyphs {
        let Some(outline) = g.font.outline(g.id) else { continue };
        let sf = g.font.as_scaled(px);
        let (hs, vs) = (sf.h_scale_factor(), sf.v_scale_factor());
        let tx = |p: ab_glyph::Point| (ox + g.x + p.x * hs, oy + g.y - p.y * vs);
        let mut last: Option<(f32, f32)> = None;
        for c in &outline.curves {
            let (p0, rest): (ab_glyph::Point, Vec<ab_glyph::Point>) = match c {
                OutlineCurve::Line(a, b) => (*a, vec![*b]),
                OutlineCurve::Quad(a, b, cc) => (*a, vec![*b, *cc]),
                OutlineCurve::Cubic(a, b, cc, d) => (*a, vec![*b, *cc, *d]),
            };
            let s = tx(p0);
            if last.map(|l| (l.0 - s.0).abs() > 0.01 || (l.1 - s.1).abs() > 0.01).unwrap_or(true) {
                if last.is_some() {
                    pb.close();
                }
                pb.move_to(s.0, s.1);
            }
            match rest.len() {
                1 => {
                    let e = tx(rest[0]);
                    pb.line_to(e.0, e.1);
                    last = Some(e);
                }
                2 => {
                    let (c1, e) = (tx(rest[0]), tx(rest[1]));
                    pb.quad_to(c1.0, c1.1, e.0, e.1);
                    last = Some(e);
                }
                _ => {
                    let (c1, c2, e) = (tx(rest[0]), tx(rest[1]), tx(rest[2]));
                    pb.cubic_to(c1.0, c1.1, c2.0, c2.1, e.0, e.1);
                    last = Some(e);
                }
            }
        }
        if last.is_some() {
            pb.close();
        }
    }
    pb.finish()
}

/// Measures text (w, h) for a style.
pub fn measure(style: &Style, text: &str, max_w: f32) -> (f32, f32) {
    CURRENT_PX.with(|p| *p.borrow_mut() = style.font_size.max(4.0));
    let (_, w, h) = layout(style, text, max_w);
    (w, h)
}

// ------------------------------------------------------------------ helpers

fn paint(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn stroke(s: &Style) -> Stroke {
    let mut st = Stroke { width: s.width.max(0.5), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
    if s.dashed {
        st.dash = StrokeDash::new(vec![s.width * 3.0, s.width * 2.0], 0.0);
    }
    st
}

fn rrect(r: [f32; 4], rad: f32) -> Option<Path> {
    let (l, t, rr, b) = (r[0], r[1], r[2], r[3]);
    if rr - l < 0.5 || b - t < 0.5 {
        return None;
    }
    let rad = rad.min((rr - l) / 2.0).min((b - t) / 2.0).max(0.0);
    if rad < 0.5 {
        return Some(PathBuilder::from_rect(Rect::from_ltrb(l, t, rr, b)?));
    }
    let k = 0.552_284_8 * rad;
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rr - rad, t);
    pb.cubic_to(rr - rad + k, t, rr, t + rad - k, rr, t + rad);
    pb.line_to(rr, b - rad);
    pb.cubic_to(rr, b - rad + k, rr - rad + k, b, rr - rad, b);
    pb.line_to(l + rad, b);
    pb.cubic_to(l + rad - k, b, l, b - rad + k, l, b - rad);
    pb.line_to(l, t + rad);
    pb.cubic_to(l, t + rad - k, l + rad - k, t, l + rad, t);
    pb.close();
    pb.finish()
}

fn oval(r: [f32; 4]) -> Option<Path> {
    PathBuilder::from_oval(Rect::from_ltrb(r[0], r[1], r[2], r[3])?)
}

fn polyline(pts: &[[f32; 2]]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let first = pts.first()?;
    pb.move_to(first[0], first[1]);
    if pts.len() == 1 {
        pb.line_to(first[0] + 0.01, first[1]);
    }
    for p in &pts[1..] {
        pb.line_to(p[0], p[1]);
    }
    pb.finish()
}

fn arrow_head(from: [f32; 2], to: [f32; 2], w: f32) -> Option<Path> {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.01 {
        return None;
    }
    let (ux, uy) = (dx / len, dy / len);
    let size = (w * 3.0 + 8.0).min(len * 0.9).max(6.0);
    let half = size * 0.6;
    let base = [to[0] - ux * size, to[1] - uy * size];
    let mut pb = PathBuilder::new();
    pb.move_to(to[0], to[1]);
    pb.line_to(base[0] - uy * half, base[1] + ux * half);
    pb.line_to(base[0] + ux * size * 0.25, base[1] + uy * size * 0.25);
    pb.line_to(base[0] + uy * half, base[1] - ux * half);
    pb.close();
    pb.finish()
}

/// Draws a path with optional soft drop shadow.
fn fill_with_shadow(pm: &mut Pixmap, path: &Path, c: [u8; 4], shadow: bool) {
    if shadow {
        pm.fill_path(path, &paint([0, 0, 0, (c[3] as u32 * 90 / 255) as u8]), FillRule::Winding, Transform::from_translate(2.5, 2.5), None);
    }
    pm.fill_path(path, &paint(c), FillRule::Winding, Transform::identity(), None);
}

fn stroke_with_shadow(pm: &mut Pixmap, path: &Path, s: &Style, c: [u8; 4]) {
    if s.width <= 0.0 || c[3] == 0 {
        return;
    }
    let st = stroke(s);
    if s.shadow {
        pm.stroke_path(path, &paint([0, 0, 0, (c[3] as u32 * 90 / 255) as u8]), &st, Transform::from_translate(2.5, 2.5), None);
    }
    pm.stroke_path(path, &paint(c), &st, Transform::identity(), None);
}

// ------------------------------------------------------------------ image <-> pixmap

pub fn to_pixmap(img: &RgbaImage) -> Pixmap {
    let mut pm = Pixmap::new(img.width().max(1), img.height().max(1)).expect("pixmap");
    for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(img.as_raw().chunks_exact(4)) {
        let a = s[3] as u32;
        d[0] = ((s[0] as u32 * a + 127) / 255) as u8;
        d[1] = ((s[1] as u32 * a + 127) / 255) as u8;
        d[2] = ((s[2] as u32 * a + 127) / 255) as u8;
        d[3] = s[3];
    }
    pm
}

pub fn from_pixmap(pm: &Pixmap) -> RgbaImage {
    let mut out = Vec::with_capacity(pm.data().len());
    for p in pm.data().chunks_exact(4) {
        let a = p[3] as u32;
        if a == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
        } else {
            out.extend_from_slice(&[((p[0] as u32 * 255 + a / 2) / a).min(255) as u8, ((p[1] as u32 * 255 + a / 2) / a).min(255) as u8, ((p[2] as u32 * 255 + a / 2) / a).min(255) as u8, p[3]]);
        }
    }
    RgbaImage::from_raw(pm.width(), pm.height(), out).unwrap_or_default()
}

fn draw_image(pm: &mut Pixmap, img: &RgbaImage, r: [f32; 4]) {
    if img.width() == 0 || r[2] - r[0] < 1.0 {
        return;
    }
    let src = to_pixmap(img);
    let sx = (r[2] - r[0]) / img.width() as f32;
    let sy = (r[3] - r[1]) / img.height() as f32;
    let pp = PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    pm.draw_pixmap(0, 0, src.as_ref(), &pp, Transform::from_row(sx, 0.0, 0.0, sy, r[0], r[1]), None);
}

// ------------------------------------------------------------------ assets cache

fn sticker_cache() -> &'static Mutex<HashMap<String, Option<StickerAnim>>> {
    static C: OnceLock<Mutex<HashMap<String, Option<StickerAnim>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn sticker(path: &str) -> Option<StickerAnim> {
    let mut c = sticker_cache().lock();
    c.entry(path.to_string()).or_insert_with(|| crate::stickers::load_sticker(std::path::Path::new(path)).ok()).clone()
}

/// (duration of the longest animated sticker in ms, frame interval) or None if nothing animates.
pub fn animation_info(shapes: &[Shape]) -> Option<(u32, u32)> {
    let mut dur = 0;
    let mut step = u32::MAX;
    for s in shapes {
        if let ShapeKind::Sticker { path } = &s.kind {
            if let Some(a) = sticker(path).filter(|a| a.is_animated()) {
                dur = dur.max(a.duration_ms());
                step = step.min(a.frame_interval_ms());
            }
        }
    }
    (dur > 0).then_some((dur.min(30_000), step.clamp(20, 100)))
}

// ------------------------------------------------------------------ effects on pixels

fn clamp_rect(r: [f32; 4], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let l = r[0].floor().max(0.0) as u32;
    let t = r[1].floor().max(0.0) as u32;
    let rr = (r[2].ceil().max(0.0) as u32).min(w);
    let b = (r[3].ceil().max(0.0) as u32).min(h);
    (rr > l && b > t).then_some((l, t, rr, b))
}

fn box_blur(img: &mut RgbaImage, r: u32) {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if r == 0 || w == 0 || h == 0 {
        return;
    }
    let r = r as usize;
    let mut tmp = vec![0u8; w * h * 4];
    for pass in 0..3 {
        let _ = pass;
        // horizontal
        {
            let src = img.as_raw();
            for y in 0..h {
                let mut acc = [0u32; 4];
                let row = y * w * 4;
                for x in 0..=r.min(w - 1) {
                    for k in 0..4 {
                        acc[k] += src[row + x * 4 + k] as u32;
                    }
                }
                let mut cnt = r.min(w - 1) + 1;
                for x in 0..w {
                    for k in 0..4 {
                        tmp[row + x * 4 + k] = (acc[k] / cnt as u32) as u8;
                    }
                    if x + r + 1 < w {
                        for k in 0..4 {
                            acc[k] += src[row + (x + r + 1) * 4 + k] as u32;
                        }
                        cnt += 1;
                    }
                    if x >= r {
                        for k in 0..4 {
                            acc[k] -= src[row + (x - r) * 4 + k] as u32;
                        }
                        cnt -= 1;
                    }
                }
            }
        }
        // vertical
        let dst: &mut [u8] = img;
        for x in 0..w {
            let mut acc = [0u32; 4];
            for y in 0..=r.min(h - 1) {
                for k in 0..4 {
                    acc[k] += tmp[(y * w + x) * 4 + k] as u32;
                }
            }
            let mut cnt = r.min(h - 1) + 1;
            for y in 0..h {
                for k in 0..4 {
                    dst[(y * w + x) * 4 + k] = (acc[k] / cnt as u32) as u8;
                }
                if y + r + 1 < h {
                    for k in 0..4 {
                        acc[k] += tmp[((y + r + 1) * w + x) * 4 + k] as u32;
                    }
                    cnt += 1;
                }
                if y >= r {
                    for k in 0..4 {
                        acc[k] -= tmp[((y - r) * w + x) * 4 + k] as u32;
                    }
                    cnt -= 1;
                }
            }
        }
    }
}

fn apply_effect(img: &mut RgbaImage, s: &Shape) {
    let r = s.rect();
    let (w, h) = (img.width(), img.height());
    match s.kind {
        ShapeKind::Spotlight => {
            let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
            let (rx, ry) = (((r[2] - r[0]) / 2.0).max(1.0), ((r[3] - r[1]) / 2.0).max(1.0));
            let keep = 1.0 - s.style.spotlight_dim.clamp(0.0, 1.0);
            for (x, y, p) in img.enumerate_pixels_mut() {
                let d = ((x as f32 + 0.5 - cx) / rx).powi(2) + ((y as f32 + 0.5 - cy) / ry).powi(2);
                if d > 1.0 {
                    let f = if d < 1.08 { keep + (1.0 - keep) * (1.08 - d) / 0.08 } else { keep };
                    for k in 0..3 {
                        p[k] = (p[k] as f32 * f) as u8;
                    }
                }
            }
        }
        _ => {
            let Some((l, t, rr, b)) = clamp_rect(r, w, h) else { return };
            let mut sub = image::imageops::crop_imm(img, l, t, rr - l, b - t).to_image();
            match s.kind {
                ShapeKind::Blur => box_blur(&mut sub, (s.style.blur_radius / 2.0).max(1.0) as u32),
                ShapeKind::Pixelate => {
                    let ps = s.style.pixel_size.max(2.0) as u32;
                    let (sw, sh) = (sub.width(), sub.height());
                    for by in (0..sh).step_by(ps as usize) {
                        for bx in (0..sw).step_by(ps as usize) {
                            let (ex, ey) = ((bx + ps).min(sw), (by + ps).min(sh));
                            let mut acc = [0u32; 4];
                            let n = (ex - bx) * (ey - by);
                            for y in by..ey {
                                for x in bx..ex {
                                    let p = sub.get_pixel(x, y);
                                    for k in 0..4 {
                                        acc[k] += p[k] as u32;
                                    }
                                }
                            }
                            let c = image::Rgba([(acc[0] / n) as u8, (acc[1] / n) as u8, (acc[2] / n) as u8, (acc[3] / n) as u8]);
                            for y in by..ey {
                                for x in bx..ex {
                                    sub.put_pixel(x, y, c);
                                }
                            }
                        }
                    }
                }
                ShapeKind::Highlight => {
                    let hl = s.style.highlight;
                    for p in sub.pixels_mut() {
                        for k in 0..3 {
                            p[k] = ((p[k] as u32 * hl[k] as u32) / 255) as u8;
                        }
                    }
                }
                ShapeKind::Magnify => {
                    let m = s.style.magnify.clamp(1.1, 10.0);
                    let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                    let (sw, sh) = ((r[2] - r[0]) / m, (r[3] - r[1]) / m);
                    if let Some((sl, st, sr, sb)) = clamp_rect([cx - sw / 2.0, cy - sh / 2.0, cx + sw / 2.0, cy + sh / 2.0], w, h) {
                        let src = image::imageops::crop_imm(img, sl, st, sr - sl, sb - st).to_image();
                        sub = image::imageops::resize(&src, rr - l, b - t, image::imageops::FilterType::Triangle);
                    }
                }
                _ => {}
            }
            image::imageops::replace(img, &sub, l as i64, t as i64);
        }
    }
}

// ------------------------------------------------------------------ main entry

/// Renders `shapes` over `base`. Effects apply to everything drawn before them.
pub fn render(base: &RgbaImage, shapes: &[Shape], t_ms: u32) -> RgbaImage {
    let mut img = base.clone();
    let mut pm: Option<Pixmap> = None;
    for s in shapes {
        if s.kind.is_effect() {
            if let Some(p) = pm.take() {
                img = from_pixmap(&p);
            }
            apply_effect(&mut img, s);
            if matches!(s.kind, ShapeKind::Magnify) {
                let mut p = to_pixmap(&img);
                if let Some(path) = rrect(s.rect(), s.style.corner_radius) {
                    stroke_with_shadow(&mut p, &path, &s.style, s.style.stroke);
                }
                pm = Some(p);
            }
            continue;
        }
        let p = pm.get_or_insert_with(|| to_pixmap(&img));
        draw_shape(p, s, t_ms, &img);
    }
    match pm {
        Some(p) => from_pixmap(&p),
        None => img,
    }
}

fn draw_text_block(pm: &mut Pixmap, s: &Style, text: &str, r: [f32; 4], outline: Option<[u8; 4]>) {
    if text.is_empty() {
        return;
    }
    CURRENT_PX.with(|p| *p.borrow_mut() = s.font_size.max(4.0));
    let pad = (s.font_size * 0.25).max(4.0);
    let max_w = (r[2] - r[0] - pad * 2.0).max(0.0);
    let (glyphs, _, _) = layout(s, text, if max_w > s.font_size { max_w } else { 0.0 });
    let Some(path) = glyph_path(&glyphs, s.font_size.max(4.0), r[0] + pad, r[1] + pad) else { return };
    if let Some(oc) = outline {
        let st = Stroke { width: (s.font_size / 6.0).max(2.0), line_join: LineJoin::Round, ..Default::default() };
        pm.stroke_path(&path, &paint(oc), &st, Transform::identity(), None);
    }
    fill_with_shadow(pm, &path, s.text_color, s.shadow && outline.is_none());
}

fn draw_shape(pm: &mut Pixmap, s: &Shape, t_ms: u32, _img: &RgbaImage) {
    let st = &s.style;
    let r = s.rect();
    match &s.kind {
        ShapeKind::Rectangle => {
            if let Some(p) = rrect(r, st.corner_radius) {
                if st.fill[3] > 0 {
                    fill_with_shadow(pm, &p, st.fill, st.shadow && st.width <= 0.0);
                }
                stroke_with_shadow(pm, &p, st, st.stroke);
            }
        }
        ShapeKind::Ellipse => {
            if let Some(p) = oval(r) {
                if st.fill[3] > 0 {
                    fill_with_shadow(pm, &p, st.fill, st.shadow && st.width <= 0.0);
                }
                stroke_with_shadow(pm, &p, st, st.stroke);
            }
        }
        ShapeKind::Line | ShapeKind::Arrow | ShapeKind::Freehand | ShapeKind::FreehandArrow => {
            let arrow = matches!(s.kind, ShapeKind::Arrow | ShapeKind::FreehandArrow);
            let heads_kind = if s.kind.is_freehand() { ArrowHeads::End } else { st.arrow_heads };
            // end the shaft inside the head so the line and the tip read as one shape
            let mut shaft = s.points.clone();
            if arrow && !s.kind.is_freehand() && shaft.len() == 2 {
                let (a, b) = (shaft[0], shaft[1]);
                let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
                let size = (st.width * 3.0 + 8.0).min(len * 0.9).max(6.0);
                if len > size {
                    let (ux, uy) = ((b[0] - a[0]) / len, (b[1] - a[1]) / len);
                    let cut = size * 0.7;
                    if matches!(heads_kind, ArrowHeads::End | ArrowHeads::Both) {
                        shaft[1] = [b[0] - ux * cut, b[1] - uy * cut];
                    }
                    if matches!(heads_kind, ArrowHeads::Start | ArrowHeads::Both) {
                        shaft[0] = [a[0] + ux * cut, a[1] + uy * cut];
                    }
                }
            }
            let mut head_paths: Vec<Path> = Vec::new();
            if arrow && s.points.len() >= 2 {
                let n = s.points.len();
                // use a point a bit back along freehand paths for a stable direction
                let back = |from_end: bool| -> ([f32; 2], [f32; 2]) {
                    if from_end {
                        let tip = s.points[n - 1];
                        let prev = s.points.iter().rev().find(|p| ((p[0] - tip[0]).powi(2) + (p[1] - tip[1]).powi(2)).sqrt() > st.width * 3.0 + 6.0).copied().unwrap_or(s.points[0]);
                        (prev, tip)
                    } else {
                        let tip = s.points[0];
                        let prev = s.points.iter().find(|p| ((p[0] - tip[0]).powi(2) + (p[1] - tip[1]).powi(2)).sqrt() > st.width * 3.0 + 6.0).copied().unwrap_or(s.points[n - 1]);
                        (prev, tip)
                    }
                };
                if matches!(heads_kind, ArrowHeads::End | ArrowHeads::Both) {
                    let (a, b) = back(true);
                    head_paths.extend(arrow_head(a, b, st.width));
                }
                if matches!(heads_kind, ArrowHeads::Start | ArrowHeads::Both) {
                    let (a, b) = back(false);
                    head_paths.extend(arrow_head(a, b, st.width));
                }
            }
            // shadows first, then the shaft, then solid heads on top: one connected arrow
            for h in &head_paths {
                fill_with_shadow(pm, h, st.stroke, st.shadow);
            }
            if let Some(p) = polyline(&shaft) {
                stroke_with_shadow(pm, &p, st, st.stroke);
            }
            for h in &head_paths {
                fill_with_shadow(pm, h, st.stroke, false);
            }
        }
        ShapeKind::Text { text } => {
            if let Some(p) = rrect(r, st.corner_radius) {
                if st.fill[3] > 0 {
                    pm.fill_path(&p, &paint(st.fill), FillRule::Winding, Transform::identity(), None);
                }
                if st.width > 0.0 && st.stroke[3] > 0 {
                    pm.stroke_path(&p, &paint(st.stroke), &stroke(st), Transform::identity(), None);
                }
            }
            draw_text_block(pm, st, text, r, None);
        }
        ShapeKind::TextOutline { text } => draw_text_block(pm, st, text, r, Some(st.stroke)),
        ShapeKind::TextBackground { text } => {
            let (tw, th) = measure(st, text, 0.0);
            let pad = (st.font_size * 0.25).max(4.0);
            let bg = [r[0], r[1], r[0] + tw + pad * 2.0, r[1] + th + pad * 2.0];
            if let Some(p) = rrect(bg, st.corner_radius.max(st.font_size * 0.2)) {
                let fill = if st.fill[3] > 0 { st.fill } else { st.stroke };
                fill_with_shadow(pm, &p, fill, st.shadow);
            }
            draw_text_block(pm, &Style { shadow: false, ..st.clone() }, text, [bg[0], bg[1], bg[2] + 1.0, bg[3]], None);
        }
        ShapeKind::SpeechBalloon { text } => {
            let fill = if st.fill[3] > 0 { st.fill } else { [255, 255, 255, 255] };
            let mut pb = PathBuilder::new();
            if let Some(body) = rrect(r, st.corner_radius.max(10.0)) {
                pb.push_path(&body);
            }
            if let Some(tail) = s.points.get(2) {
                let (cx, cy) = ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0);
                let wdt = ((r[2] - r[0]).min(r[3] - r[1]) * 0.18).max(8.0);
                let horizontal = (tail[0] - cx).abs() > (tail[1] - cy).abs() * 1.5;
                pb.move_to(if horizontal { cx } else { cx - wdt }, if horizontal { cy - wdt } else { cy });
                pb.line_to(tail[0], tail[1]);
                pb.line_to(if horizontal { cx } else { cx + wdt }, if horizontal { cy + wdt } else { cy });
                pb.close();
            }
            if let Some(path) = pb.finish() {
                fill_with_shadow(pm, &path, fill, st.shadow);
                if st.width > 0.0 {
                    pm.stroke_path(&path, &paint(st.stroke), &stroke(st), Transform::identity(), None);
                }
            }
            let text_style = Style { text_color: if st.text_color == [255, 255, 255, 255] && fill[0] > 200 && fill[1] > 200 { [20, 20, 20, 255] } else { st.text_color }, shadow: false, ..st.clone() };
            draw_text_block(pm, &text_style, text, r, None);
        }
        ShapeKind::Step { number } => {
            let c = s.points.first().copied().unwrap_or([0.0, 0.0]);
            let rad = step_radius(st);
            if let Some(p) = oval([c[0] - rad, c[1] - rad, c[0] + rad, c[1] + rad]) {
                let fill = if st.fill[3] > 0 { st.fill } else { st.stroke };
                fill_with_shadow(pm, &p, fill, st.shadow);
            }
            let txt = number.to_string();
            let ts = Style { font_size: rad * 1.15, bold: true, shadow: false, ..st.clone() };
            let (tw, th) = measure(&ts, &txt, 0.0);
            let pad = (ts.font_size * 0.25).max(4.0);
            draw_text_block(pm, &ts, &txt, [c[0] - tw / 2.0 - pad, c[1] - th / 2.0 - pad, c[0] + tw / 2.0 + pad + 1.0, c[1] + th / 2.0 + pad], None);
        }
        ShapeKind::Image { path } => {
            if let Some(StickerAnim::Static(i)) = sticker(path) {
                draw_image(pm, &i, r);
            }
        }
        ShapeKind::Sticker { path } => {
            if let Some(a) = sticker(path) {
                let (w, h) = ((r[2] - r[0]).max(1.0) as u32, (r[3] - r[1]).max(1.0) as u32);
                let frame = a.frame_at(t_ms, w, h);
                draw_image(pm, &frame, r);
            }
        }
        ShapeKind::Cursor => {
            let o = s.points.first().copied().unwrap_or([0.0, 0.0]);
            let pts = [[0.0, 0.0], [0.0, 25.0], [6.0, 19.0], [10.5, 29.0], [14.5, 27.0], [10.0, 17.5], [18.0, 17.5]];
            let mut pb = PathBuilder::new();
            pb.move_to(o[0] + pts[0][0], o[1] + pts[0][1]);
            for p in &pts[1..] {
                pb.line_to(o[0] + p[0], o[1] + p[1]);
            }
            pb.close();
            if let Some(p) = pb.finish() {
                fill_with_shadow(pm, &p, [255, 255, 255, 255], true);
                pm.stroke_path(&p, &paint([0, 0, 0, 255]), &Stroke { width: 1.5, line_join: LineJoin::Round, ..Default::default() }, Transform::identity(), None);
            }
        }
        ShapeKind::SmartEraser { color } => {
            if let Some(p) = rrect(r, 0.0) {
                pm.fill_path(&p, &paint(*color), FillRule::Winding, Transform::identity(), None);
            }
        }
        _ => {}
    }
    let _ = Color::BLACK;
}
