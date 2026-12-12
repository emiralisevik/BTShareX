//! Annotation data model of the image editor. Coordinates are in image pixels.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArrowHeads {
    None,
    End,
    Start,
    Both,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Style {
    pub stroke: [u8; 4],
    pub fill: [u8; 4],
    pub width: f32,
    pub dashed: bool,
    pub shadow: bool,
    pub corner_radius: f32,
    pub arrow_heads: ArrowHeads,
    pub font_family: String,
    pub font_size: f32,
    pub bold: bool,
    pub italic: bool,
    pub text_color: [u8; 4],
    pub blur_radius: f32,
    pub pixel_size: f32,
    pub magnify: f32,
    pub highlight: [u8; 4],
    pub spotlight_dim: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            stroke: [242, 60, 60, 255],
            fill: [0, 0, 0, 0],
            width: 4.0,
            dashed: false,
            shadow: true,
            corner_radius: 4.0,
            arrow_heads: ArrowHeads::End,
            font_family: "Segoe UI".into(),
            font_size: 28.0,
            bold: true,
            italic: false,
            text_color: [255, 255, 255, 255],
            blur_radius: 12.0,
            pixel_size: 12.0,
            magnify: 2.0,
            highlight: [255, 235, 59, 255],
            spotlight_dim: 0.6,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Freehand,
    FreehandArrow,
    /// text box [p0, p1]; text colour = text_color, box = fill/stroke
    Text { text: String },
    TextOutline { text: String },
    TextBackground { text: String },
    /// [p0, p1, tail]
    SpeechBalloon { text: String },
    /// [centre]
    Step { number: u32 },
    Magnify,
    /// image file stretched into [p0, p1]
    Image { path: String },
    /// sticker file (png/gif/tgs/webm) into [p0, p1]; may be animated
    Sticker { path: String },
    /// [hotspot]
    Cursor,
    SmartEraser { color: [u8; 4] },
    Blur,
    Pixelate,
    Highlight,
    Spotlight,
}

impl ShapeKind {
    pub fn is_effect(&self) -> bool {
        matches!(self, ShapeKind::Blur | ShapeKind::Pixelate | ShapeKind::Highlight | ShapeKind::Spotlight | ShapeKind::Magnify)
    }
    pub fn text(&self) -> Option<&str> {
        match self {
            ShapeKind::Text { text } | ShapeKind::TextOutline { text } | ShapeKind::TextBackground { text } | ShapeKind::SpeechBalloon { text } => Some(text),
            _ => None,
        }
    }
    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            ShapeKind::Text { text } | ShapeKind::TextOutline { text } | ShapeKind::TextBackground { text } | ShapeKind::SpeechBalloon { text } => Some(text),
            _ => None,
        }
    }
    pub fn is_line_like(&self) -> bool {
        matches!(self, ShapeKind::Line | ShapeKind::Arrow)
    }
    pub fn is_freehand(&self) -> bool {
        matches!(self, ShapeKind::Freehand | ShapeKind::FreehandArrow)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Shape {
    pub id: u64,
    pub kind: ShapeKind,
    pub points: Vec<[f32; 2]>,
    pub style: Style,
}

impl Shape {
    pub fn new(kind: ShapeKind, points: Vec<[f32; 2]>, style: Style) -> Self {
        Shape { id: rand::random(), kind, points, style }
    }

    pub fn rect(&self) -> [f32; 4] {
        let a = self.points.first().copied().unwrap_or([0.0, 0.0]);
        let b = self.points.get(1).copied().unwrap_or(a);
        [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
    }

    pub fn bounds(&self) -> [f32; 4] {
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in &self.points {
            b[0] = b[0].min(p[0]);
            b[1] = b[1].min(p[1]);
            b[2] = b[2].max(p[0]);
            b[3] = b[3].max(p[1]);
        }
        let pad = self.style.width / 2.0 + 2.0;
        match self.kind {
            ShapeKind::Step { .. } => {
                let r = step_radius(&self.style);
                [b[0] - r, b[1] - r, b[2] + r, b[3] + r]
            }
            ShapeKind::Cursor => [b[0], b[1], b[0] + 22.0, b[1] + 34.0],
            _ => [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad],
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        for p in &mut self.points {
            p[0] += dx;
            p[1] += dy;
        }
    }

    /// Hit test in image coordinates with a tolerance in pixels.
    pub fn hit(&self, x: f32, y: f32, tol: f32) -> bool {
        let b = self.bounds();
        if x < b[0] - tol || y < b[1] - tol || x > b[2] + tol || y > b[3] + tol {
            return false;
        }
        match self.kind {
            ShapeKind::Line | ShapeKind::Arrow | ShapeKind::Freehand | ShapeKind::FreehandArrow => {
                let t = tol + self.style.width;
                self.points.windows(2).any(|w| seg_dist(w[0], w[1], [x, y]) <= t)
            }
            _ => true,
        }
    }
}

pub fn step_radius(s: &Style) -> f32 {
    (s.font_size * 0.75).max(10.0)
}

fn seg_dist(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = dx * dx + dy * dy;
    let t = if l <= 0.0 { 0.0 } else { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / l).clamp(0.0, 1.0) };
    let (cx, cy) = (a[0] + t * dx, a[1] + t * dy);
    ((p[0] - cx).powi(2) + (p[1] - cy).powi(2)).sqrt()
}
