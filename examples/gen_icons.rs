//! Generates BTShareX's UI icon set as PNG files (assets/icons/*.png) from vector
//! definitions on a 24×24 grid, plus `src/app/icons_gen.rs` which embeds them.
//! Run: cargo run --release --example gen_icons
//!
//! Icons are white with alpha (tinted at draw time) so one set works on light and dark themes.
//! Path syntax: M L H V Q C Z (absolute), plus O cx cy r (circle), E cx cy rx ry (ellipse),
//! R x y w h radius (rounded rect). Each element is stroked ('s') or filled ('f').

use tiny_skia::*;

#[allow(dead_code)]
#[path = "../src/icon.rs"]
mod emblem;

const ICONS: &[(&str, &[(char, &str)])] = &[
    ("region", &[('s', "M4 9 V6 Q4 4 6 4 H9 M15 4 H18 Q20 4 20 6 V9 M20 15 V18 Q20 20 18 20 H15 M9 20 H6 Q4 20 4 18 V15")]),
    ("monitor", &[('s', "R3 4 18 12 2"), ('s', "M9 20 H15 M12 16 V20")]),
    ("window", &[('s', "R3 4 18 16 2"), ('s', "M3 9 H21")]),
    ("scroll", &[('s', "R7 3 10 18 5"), ('s', "M12 7 V10")]),
    ("record", &[('s', "O12 12 8.5"), ('f', "O12 12 4.5")]),
    ("film", &[('s', "R3 5 18 14 2"), ('s', "M7 5 V19 M17 5 V19 M3 9.5 H7 M3 14.5 H7 M17 9.5 H21 M17 14.5 H21")]),
    ("video", &[('s', "R3 6 13 12 2"), ('s', "M16 10 L21 7 V17 L16 14")]),
    ("text", &[('s', "M5 7 V5 H19 V7 M12 5 V19 M9 19 H15")]),
    ("ocr", &[('s', "M4 8 V4 H8 M16 4 H20 V8 M20 16 V20 H16 M8 20 H4 V16"), ('s', "M8.5 9 H15.5 M12 9 V16")]),
    ("dropper", &[('s', "M13 6 L18 11"), ('s', "M15.5 3.5 Q18 1 20.5 3.5 Q23 6 20.5 8.5 L18 11 L13 6 Z"), ('s', "M14.5 9.5 L6 18 L4 20 L6 20 L14.5 11.5")]),
    ("upload", &[('s', "M12 15 V4 M7 9 L12 4 L17 9"), ('s', "M4 15 V18 Q4 20 6 20 H18 Q20 20 20 18 V15")]),
    ("download", &[('s', "M12 4 V15 M7 10 L12 15 L17 10"), ('s', "M4 15 V18 Q4 20 6 20 H18 Q20 20 20 18 V15")]),
    ("clipboard", &[('s', "R5 4 14 17 2"), ('s', "R9 2 6 4 1")]),
    ("pin", &[('s', "M9 3 H15 M10 3 V9 L7 14 H17 L14 9 V3 M12 14 V21")]),
    ("pencil", &[('s', "M4 20 L4.6 16.4 L15.8 5.2 Q17.4 3.6 19 5.2 Q20.4 6.6 18.8 8.2 L7.6 19.4 Z"), ('s', "M14 7 L17 10")]),
    ("search", &[('s', "O11 11 6.5"), ('s', "M16 16 L20.5 20.5")]),
    ("gear", &[('s', "O12 12 3"), ('s', "O12 12 7"), ('s', "M12 2.5 V5 M12 19 V21.5 M2.5 12 H5 M19 12 H21.5 M5.3 5.3 L7 7 M17 17 L18.7 18.7 M5.3 18.7 L7 17 M17 7 L18.7 5.3")]),
    ("clock", &[('s', "O12 12 8.5"), ('s', "M12 7.5 V12 L15 14")]),
    ("keyboard", &[('s', "R2.5 6 19 12 2"), ('s', "M6.5 10 H6.6 M10 10 H10.1 M13.5 10 H13.6 M17 10 H17.1 M7 14 H17")]),
    ("folder", &[('s', "M3 7 Q3 5 5 5 H9 L11 7 H19 Q21 7 21 9 V17 Q21 19 19 19 H5 Q3 19 3 17 Z")]),
    ("close", &[('s', "M6 6 L18 18 M18 6 L6 18")]),
    ("check", &[('s', "M5 12.5 L10 17 L19 7")]),
    ("copy", &[('s', "R8.5 8.5 11.5 11.5 2"), ('s', "M15.5 8.5 V6 Q15.5 4 13.5 4 H6 Q4 4 4 6 V13.5 Q4 15.5 6 15.5 H8.5")]),
    ("link", &[('s', "M10 14 L14 10"), ('s', "M9 11 L7 13 Q4.5 15.5 7 18 Q9.5 20.5 12 18 L14 16"), ('s', "M15 13 L17 11 Q19.5 8.5 17 6 Q14.5 3.5 12 6 L10 8")]),
    ("trash", &[('s', "M4 7 H20 M9.5 7 V4.5 H14.5 V7 M6 7 L7 20 H17 L18 7"), ('s', "M10 11 V16 M14 11 V16")]),
    ("play", &[('f', "M7 4.5 L19.5 12 L7 19.5 Z")]),
    ("pause", &[('f', "R6 5 4 14 1"), ('f', "R14 5 4 14 1")]),
    ("stop", &[('f', "R6 6 12 12 2")]),
    ("heart", &[('s', "M12 20 Q4 14.5 4 9.2 Q4 5 8 5 Q10.6 5 12 7.6 Q13.4 5 16 5 Q20 5 20 9.2 Q20 14.5 12 20 Z")]),
    ("plus", &[('s', "M12 5 V19 M5 12 H19")]),
    ("minus", &[('s', "M5 12 H19")]),
    ("chevron_right", &[('s', "M9.5 6 L15.5 12 L9.5 18")]),
    ("chevron_down", &[('s', "M6 9.5 L12 15.5 L18 9.5")]),
    ("image", &[('s', "R3 4 18 16 2"), ('s', "O9 10 2"), ('s', "M21 15.5 L16 11 L5.5 20")]),
    ("file", &[('s', "M6 3 H14 L19 8 V21 H6 Z"), ('s', "M14 3 V8 H19")]),
    ("ruler", &[('s', "R2 8 20 8 1.5"), ('s', "M6.5 8 V11 M10.5 8 V12 M14.5 8 V11 M18.5 8 V12")]),
    ("qr", &[('s', "R4 4 6 6 1"), ('s', "R14 4 6 6 1"), ('s', "R4 14 6 6 1"), ('f', "R14 14 3 3 0.5"), ('f', "R17.5 17.5 2.5 2.5 0.5")]),
    ("hash", &[('s', "M9.5 4 L7.5 20 M16.5 4 L14.5 20 M4.5 9 H20 M4 15 H19.5")]),
    ("wand", &[('s', "M4 20 L15 9 M13 7 L17 11"), ('s', "M18 2.5 V6 M16.25 4.25 H19.75 M20.5 9 V12 M19 10.5 H22")]),
    ("sparkle", &[('s', "M12 3 Q13 10.5 20.5 12 Q13 13.5 12 21 Q11 13.5 3.5 12 Q11 10.5 12 3 Z")]),
    ("eye", &[('s', "M2.5 12 Q7 5 12 5 Q17 5 21.5 12 Q17 19 12 19 Q7 19 2.5 12 Z"), ('s', "O12 12 3")]),
    ("grid", &[('s', "R4 4 7 7 1.5"), ('s', "R13 4 7 7 1.5"), ('s', "R4 13 7 7 1.5"), ('s', "R13 13 7 7 1.5")]),
    ("split", &[('s', "R4 4 16 16 2"), ('s', "M12 4 V20 M4 12 H20")]),
    ("scissors", &[('s', "O6 7 2.6"), ('s', "O6 17 2.6"), ('s', "M8.3 8.4 L20 18 M8.3 15.6 L20 6")]),
    ("undo", &[('s', "M9 14 L4 9 L9 4"), ('s', "M4 9 H15 Q20 9 20 14 Q20 19 15 19 H11")]),
    ("redo", &[('s', "M15 14 L20 9 L15 4"), ('s', "M20 9 H9 Q4 9 4 14 Q4 19 9 19 H13")]),
    ("cursor", &[('s', "M5.5 3.5 V18.5 L9.6 14.8 L12.4 20.6 L14.8 19.5 L12 13.8 H17.5 Z")]),
    ("rect", &[('s', "R4 5 16 14 2")]),
    ("ellipse", &[('s', "E12 12 8.5 6.5")]),
    ("line", &[('s', "M5 19 L19 5")]),
    ("arrow", &[('s', "M5 19 L18 6 M10 5.5 H18.5 V14")]),
    ("pen", &[('s', "M3 17 Q6 11 9.5 14.5 Q13 18 15.5 12 Q17.5 7.5 21 7")]),
    ("pen_arrow", &[('s', "M3 18 Q8 9 12 14 Q15.5 18 18.5 8"), ('s', "M14.5 10 L18.5 7.5 L20.5 11.5")]),
    ("text_outline", &[('s', "M5 4.5 H19 V8.5 H14 V19.5 H10 V8.5 H5 Z")]),
    ("text_bg", &[('s', "R3 4 18 16 3"), ('s', "M8 9 H16 M12 9 V16")]),
    ("balloon", &[('s', "M4 5 Q4 4 5 4 H19 Q20 4 20 5 V15 Q20 16 19 16 H11 L7 20 V16 H5 Q4 16 4 15 Z")]),
    ("step", &[('s', "O12 12 8.5"), ('s', "M10.5 9.5 L12.8 8 V16.5")]),
    ("magnify", &[('s', "O10 10 6.5"), ('s', "M15 15 L20.5 20.5 M10 7 V13 M7 10 H13")]),
    ("smile", &[('s', "O12 12 8.5"), ('s', "M8.8 14 Q12 17.5 15.2 14"), ('f', "O9.3 10 1.1"), ('f', "O14.7 10 1.1")]),
    ("eraser", &[('s', "M8 20 H20 M4.5 15.5 L14 6 Q15 5 16 6 L19 9 Q20 10 19 11 L10 20 H8 Z"), ('s', "M9 10.5 L14.5 16")]),
    ("blur", &[('s', "M12 3 Q18 10 18 14.2 Q18 20 12 20 Q6 20 6 14.2 Q6 10 12 3 Z")]),
    ("pixelate", &[('f', "R4 4 5 5 0.6"), ('f', "R15 4 5 5 0.6"), ('f', "R9.5 9.5 5 5 0.6"), ('f', "R4 15 5 5 0.6"), ('f', "R15 15 5 5 0.6")]),
    ("highlight", &[('s', "M15 4 L20 9 L11 18 H7 V14 Z"), ('s', "M4 21 H20")]),
    ("spotlight", &[('s', "O12 12 4"), ('s', "M12 3 V5 M12 19 V21 M3 12 H5 M19 12 H21 M5.6 5.6 L7 7 M17 17 L18.4 18.4 M5.6 18.4 L7 17 M17 7 L18.4 5.6")]),
    ("crop", &[('s', "M6.5 2.5 V17.5 H21.5 M2.5 6.5 H17.5 V21.5")]),
    ("cutout", &[('s', "M4 5 H20 M4 19 H20"), ('s', "M3 12 H5.5 M8.5 12 H10.5 M13.5 12 H15.5 M18.5 12 H21")]),
    ("info", &[('s', "O12 12 8.5"), ('s', "M12 11 V16.5 M12 7.8 V7.9")]),
    ("warning", &[('s', "M12 3.5 L21.5 19.5 H2.5 Z"), ('s', "M12 10 V14 M12 16.8 V16.9")]),
    ("globe", &[('s', "O12 12 8.5"), ('s', "M3.5 12 H20.5 M12 3.5 Q16 7.5 16 12 Q16 16.5 12 20.5 Q8 16.5 8 12 Q8 7.5 12 3.5")]),
    ("bell", &[('s', "M6 16 V11 Q6 6 12 6 Q18 6 18 11 V16 L20 18 H4 Z"), ('s', "M10 21 H14 M12 3.5 V6")]),
    ("mic", &[('s', "R9 3 6 11 3"), ('s', "M5.5 11 Q5.5 18 12 18 Q18.5 18 18.5 11 M12 18 V21")]),
    ("speaker", &[('s', "M4 9 H8 L13 5 V19 L8 15 H4 Z"), ('s', "M16.5 9 Q18.5 12 16.5 15 M19 6.5 Q22.5 12 19 17.5")]),
    ("palette", &[('s', "M12 3 Q21 3 21 11 Q21 15 17 15 H15 Q12.6 15 13.8 17.6 Q15 21 12 21 Q3 21 3 12 Q3 3 12 3 Z"), ('f', "O7.8 11 1.3"), ('f', "O11 7 1.3"), ('f', "O16 8.5 1.3")]),
    ("more", &[('f', "O5.5 12 1.7"), ('f', "O12 12 1.7"), ('f', "O18.5 12 1.7")]),
    ("external", &[('s', "M14 4 H20 V10 M20 4 L11 13"), ('s', "M18 14 V18 Q18 20 16 20 H6 Q4 20 4 18 V8 Q4 6 6 6 H10")]),
    ("refresh", &[('s', "M20 12 Q20 20 12 20 Q4 20 4 12 Q4 4 12 4 Q16.5 4 19 7"), ('s', "M19.5 3 V7.5 H15")]),
    ("fit", &[('s', "M4 9 V4 H9 M15 4 H20 V9 M20 15 V20 H15 M9 20 H4 V15")]),
    ("rotate", &[('s', "M20 12 Q20 20 12 20 Q4 20 4 12 Q4 4 12 4 H17"), ('s', "M14 1 L17 4 L14 7")]),
    ("swap", &[('s', "M4 8 H18 M14 4 L18 8 L14 12 M20 16 H6 M10 12 L6 16 L10 20")]),
    ("list", &[('s', "M9 6 H20 M9 12 H20 M9 18 H20"), ('f', "O4.5 6 1.3"), ('f', "O4.5 12 1.3"), ('f', "O4.5 18 1.3")]),
    ("layers", &[('s', "R3 8 13 12 2"), ('s', "M8 8 V6 Q8 4 10 4 H19 Q21 4 21 6 V13 Q21 15 19 15 H16")]),
    ("replay", &[('s', "M4 12 Q4 4 12 4 Q20 4 20 12 Q20 20 12 20 Q7.5 20 5.3 16.5"), ('s', "M3 8 V12.5 H7.5"), ('f', "M10.5 9 L15 12 L10.5 15 Z")]),
    ("exit", &[('s', "M15 12 H4 M8.5 7.5 L4 12 L8.5 16.5"), ('s', "M12 4 H18 Q20 4 20 6 V18 Q20 20 18 20 H12")]),
    ("sun", &[('s', "O12 12 4"), ('s', "M12 2.5 V4.5 M12 19.5 V21.5 M2.5 12 H4.5 M19.5 12 H21.5 M5.3 5.3 L6.7 6.7 M17.3 17.3 L18.7 18.7 M5.3 18.7 L6.7 17.3 M17.3 6.7 L18.7 5.3")]),
    ("bolt", &[('s', "M13 3 L5 13.5 H11 L10 21 L19 10 H13 Z")]),
    ("command", &[('s', "R3.5 3.5 17 17 4"), ('s', "M8 10 L10.5 12 L8 14 M12.5 15 H16")]),
];

fn num(t: &mut std::iter::Peekable<std::vec::IntoIter<String>>) -> f32 {
    t.next().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn build(d: &str, k: f32) -> Option<Path> {
    let mut tokens: Vec<String> = Vec::new();
    let mut cur = String::new();
    for c in d.chars() {
        if c.is_ascii_alphabetic() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            tokens.push(c.to_string());
        } else if c == ' ' || c == ',' {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    let mut it = tokens.into_iter().peekable();
    let mut pb = PathBuilder::new();
    let (mut x, mut y) = (0.0f32, 0.0f32);
    let mut cmd = 'M';
    while let Some(tok) = it.peek().cloned() {
        if tok.chars().next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
            cmd = tok.chars().next().unwrap();
            it.next();
            if cmd == 'Z' {
                pb.close();
                continue;
            }
        }
        match cmd {
            'M' => {
                x = num(&mut it);
                y = num(&mut it);
                pb.move_to(x * k, y * k);
                cmd = 'L';
            }
            'L' => {
                x = num(&mut it);
                y = num(&mut it);
                pb.line_to(x * k, y * k);
            }
            'H' => {
                x = num(&mut it);
                pb.line_to(x * k, y * k);
            }
            'V' => {
                y = num(&mut it);
                pb.line_to(x * k, y * k);
            }
            'Q' => {
                let (x1, y1) = (num(&mut it), num(&mut it));
                x = num(&mut it);
                y = num(&mut it);
                pb.quad_to(x1 * k, y1 * k, x * k, y * k);
            }
            'C' => {
                let (x1, y1, x2, y2) = (num(&mut it), num(&mut it), num(&mut it), num(&mut it));
                x = num(&mut it);
                y = num(&mut it);
                pb.cubic_to(x1 * k, y1 * k, x2 * k, y2 * k, x * k, y * k);
            }
            'O' => {
                let (cx, cy, r) = (num(&mut it), num(&mut it), num(&mut it));
                pb.push_circle(cx * k, cy * k, r * k);
            }
            'E' => {
                let (cx, cy, rx, ry) = (num(&mut it), num(&mut it), num(&mut it), num(&mut it));
                if let Some(r) = Rect::from_xywh((cx - rx) * k, (cy - ry) * k, rx * 2.0 * k, ry * 2.0 * k) {
                    pb.push_oval(r);
                }
            }
            'R' => {
                let (rx, ry, w, h, r) = (num(&mut it) * k, num(&mut it) * k, num(&mut it) * k, num(&mut it) * k, num(&mut it) * k);
                let r = r.min(w / 2.0).min(h / 2.0);
                let c = 0.5523 * r;
                pb.move_to(rx + r, ry);
                pb.line_to(rx + w - r, ry);
                pb.cubic_to(rx + w - r + c, ry, rx + w, ry + r - c, rx + w, ry + r);
                pb.line_to(rx + w, ry + h - r);
                pb.cubic_to(rx + w, ry + h - r + c, rx + w - r + c, ry + h, rx + w - r, ry + h);
                pb.line_to(rx + r, ry + h);
                pb.cubic_to(rx + r - c, ry + h, rx, ry + h - r + c, rx, ry + h - r);
                pb.line_to(rx, ry + r);
                pb.cubic_to(rx, ry + r - c, rx + r - c, ry, rx + r, ry);
                pb.close();
            }
            _ => {
                it.next();
            }
        }
    }
    pb.finish()
}

fn main() {
    let size = 48u32;
    let k = size as f32 / 24.0;
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = root.join("assets").join("icons");
    std::fs::create_dir_all(&dir).unwrap();
    let mut code = String::from("//! Generated by `cargo run --example gen_icons` - do not edit by hand.\n\n#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]\n#[allow(dead_code)]\npub enum Ic {\n");
    let camel = |s: &str| s.split('_').map(|p| { let mut c = p.chars(); c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default() }).collect::<String>();
    for (name, _) in ICONS {
        code.push_str(&format!("    {},\n", camel(name)));
    }
    code.push_str("}\n\nimpl Ic {\n    pub fn png(self) -> &'static [u8] {\n        match self {\n");
    for (name, elems) in ICONS {
        let mut pm = Pixmap::new(size, size).unwrap();
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 255, 255, 255);
        paint.anti_alias = true;
        let stroke = Stroke { width: 1.9 * k, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        for (kind, d) in elems.iter() {
            if let Some(p) = build(d, k) {
                if *kind == 'f' {
                    pm.fill_path(&p, &paint, FillRule::Winding, Transform::identity(), None);
                } else {
                    pm.stroke_path(&p, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        pm.save_png(dir.join(format!("{name}.png"))).unwrap();
        code.push_str(&format!("            Ic::{} => include_bytes!(\"../../assets/icons/{name}.png\"),\n", camel(name)));
    }
    code.push_str("        }\n    }\n}\n");
    std::fs::write(root.join("src").join("app").join("icons_gen.rs"), code).unwrap();
    // contact sheets for review (1:1 pixels, dark and light)
    let cols = 12;
    let cell = 72u32;
    let rows = ICONS.len().div_ceil(cols) as u32;
    for (name, bg, fg) in [("dark", (27u8, 27u8, 26u8), (233u8, 231u8, 227u8)), ("light", (247, 246, 243), (47, 52, 55))] {
        let mut sheet = Pixmap::new(cols as u32 * cell, rows * cell).unwrap();
        sheet.fill(Color::from_rgba8(bg.0, bg.1, bg.2, 255));
        for (i, (icon_name, _)) in ICONS.iter().enumerate() {
            let mut icon = Pixmap::load_png(dir.join(format!("{icon_name}.png"))).unwrap();
            // tint white icon to the foreground colour
            for p in icon.pixels_mut() {
                let a = p.alpha();
                *p = PremultipliedColorU8::from_rgba((fg.0 as u16 * a as u16 / 255) as u8, (fg.1 as u16 * a as u16 / 255) as u8, (fg.2 as u16 * a as u16 / 255) as u8, a).unwrap();
            }
            let (x, y) = ((i % cols) as i32 * cell as i32 + 12, (i / cols) as i32 * cell as i32 + 12);
            sheet.draw_pixmap(x, y, icon.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        sheet.save_png(root.join("assets").join(format!("icons_sheet_{name}.png"))).unwrap();
    }
    // app mark for README / store pages
    for (size, name) in [(256u32, "icon.png"), (64, "icon_small.png")] {
        let rgba = emblem::emblem_rgba(size, false);
        let mut pm = Pixmap::new(size, size).unwrap();
        for (d, s) in pm.pixels_mut().iter_mut().zip(rgba.chunks_exact(4)) {
            let a = s[3] as u16;
            *d = PremultipliedColorU8::from_rgba((s[0] as u16 * a / 255) as u8, (s[1] as u16 * a / 255) as u8, (s[2] as u16 * a / 255) as u8, s[3]).unwrap();
        }
        pm.save_png(root.join("assets").join(name)).unwrap();
    }
    println!("{} icons written to {}", ICONS.len(), dir.display());
}
