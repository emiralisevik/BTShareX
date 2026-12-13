//! Full-screen region selection overlay (frozen screenshot), used for region capture,
//! recording area selection, OCR / QR / pin regions, screen colour picker and ruler.

use crate::config::{Config, RecordOutput};
use crate::i18n::t;
use crate::platform::{self, Rect, WinInfo};
use egui::{Color32, Pos2, Stroke, Vec2};
use image::RgbaImage;
use std::sync::Arc;
use crate::editor::shapes::{ArrowHeads, Shape, ShapeKind, Style};
use super::icons::{self, Ic};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawTool {
    Region,
    Rect,
    Arrow,
    Line,
    Pen,
    Text,
    Step,
    Marker,
    Blur,
    Pixelate,
}

const COLORS: [[u8; 4]; 6] = [[235, 64, 52, 255], [255, 196, 0, 255], [52, 199, 89, 255], [10, 132, 255, 255], [255, 255, 255, 255], [24, 24, 24, 255]];
const SIZES: [f32; 3] = [3.0, 5.0, 9.0];
const FONT_SIZES: [f32; 3] = [20.0, 28.0, 40.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Capture,
    CaptureLight,
    CaptureTransparent,
    Ocr,
    Qr,
    Pin,
    Scrolling,
    AutoCapture,
    Record(RecordOutput),
    ColorPicker,
    Ruler,
}

impl Mode {
    pub fn is_capture(self) -> bool {
        matches!(self, Mode::Capture | Mode::CaptureLight | Mode::CaptureTransparent)
    }
    fn wants_image(self) -> bool {
        matches!(self, Mode::Capture | Mode::CaptureLight | Mode::CaptureTransparent | Mode::Ocr | Mode::Qr | Mode::Pin)
    }
    fn hint(self) -> &'static str {
        match self {
            Mode::Record(_) => "Select the area to record",
            Mode::Ocr => "Select text to recognize",
            Mode::Qr => "Select the QR code",
            Mode::Pin => "Select the area to pin",
            Mode::Scrolling => "Select the scrolling area",
            Mode::AutoCapture => "Select the area for auto capture",
            Mode::ColorPicker => "Click to pick a color",
            Mode::Ruler => "Drag to measure",
            _ => "Drag to select · click a window · Tab: shape · F: fullscreen · 1-9: monitor · Esc: cancel",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuickAction {
    Capture,
    Edit,
    Pin,
    Ocr,
    Copy,
    Save,
    Upload,
    Qr,
    Ai,
}

pub enum OverlayResult {
    Cancel,
    Image { img: RgbaImage, rect: Rect, mode: Mode, wf: Option<u64>, action: Option<QuickAction> },
    Region { rect: Rect, mode: Mode, wf: Option<u64> },
    Color { rgba: [u8; 4], text: String },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegionShape {
    Rect,
    Ellipse,
    Freehand,
}

pub struct Overlay {
    pub mode: Mode,
    wf: Option<u64>,
    shot: Arc<RgbaImage>,
    vs: Rect,
    tiles: Vec<(egui::TextureHandle, Rect)>,
    monitors: Vec<platform::Monitor>,
    windows: Vec<WinInfo>,
    children: Vec<Rect>,
    sel: Option<Rect>,
    drag_start: Option<(i32, i32)>,
    moving: Option<(i32, i32, Rect)>,
    resizing: Option<(u8, Rect)>,
    freehand: Vec<(i32, i32)>,
    shape: RegionShape,
    magnifier: bool,
    positioned: u32,
    title: String,
    pub result: Option<OverlayResult>,
    quick_crop: bool,
    opened: std::time::Instant,
    // mini editor
    annot: Vec<Shape>,
    annot_undo: Vec<Vec<Shape>>,
    composite: Option<Arc<RgbaImage>>,
    annot_dirty: bool,
    pub tool: DrawTool,
    color: usize,
    size: usize,
    drawing: Option<Shape>,
    editing: Option<usize>,
    step: u32,
    toolbar_mon: Rect,
}

const HANDLE: f32 = 6.0;

fn tile_image(img: &RgbaImage, r: Rect) -> egui::ColorImage {
    let (w, h) = (r.w as usize, r.h as usize);
    let mut pixels = Vec::with_capacity(w * h);
    let x = r.x as usize * 4;
    let stride = img.width() as usize * 4;
    for row in img.as_raw().chunks_exact(stride).skip(r.y as usize).take(h) {
        pixels.extend(row[x..x + w * 4].chunks_exact(4).map(|p| {
            Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3])
        }));
    }
    egui::ColorImage { size: [w, h], pixels }
}

impl Overlay {
    pub fn new(ctx: &egui::Context, mode: Mode, wf: Option<u64>, cfg: &Config, cursor: bool) -> Result<Self, String> {
        let (shot, vs) = crate::capture::capture_fullscreen(cursor)?;
        let windows = if cfg.region.snap_to_windows { platform::visible_windows() } else { vec![] };
        let max = ctx.input(|i| i.max_texture_side).clamp(1024, 8192) as u32;
        let tile = max.min(4096);
        let mut tiles = Vec::new();
        let opts = egui::TextureOptions { magnification: egui::TextureFilter::Nearest, minification: egui::TextureFilter::Linear, ..Default::default() };
        let mut y = 0;
        while y < shot.height() {
            let mut x = 0;
            let h = tile.min(shot.height() - y);
            while x < shot.width() {
                let w = tile.min(shot.width() - x);
                let r = Rect::new(x as i32, y as i32, w as i32, h as i32);
                let tex = ctx.load_texture(format!("overlay-{x}-{y}"), tile_image(&shot, r), opts);
                tiles.push((tex, r));
                x += tile;
            }
            y += tile;
        }
        let monitors = platform::monitors();
        let (x, y) = platform::cursor_pos();
        let toolbar_mon = monitors.iter().find(|m| m.rect.contains(x, y)).or(monitors.first()).map_or(vs, |m| m.rect);
        Ok(Overlay {
            mode,
            wf,
            shot: Arc::new(shot),
            vs,
            tiles,
            monitors,
            windows,
            children: Vec::new(),
            sel: None,
            drag_start: None,
            moving: None,
            resizing: None,
            freehand: Vec::new(),
            shape: RegionShape::Rect,
            magnifier: cfg.region.show_magnifier && mode != Mode::CaptureLight,
            positioned: 0,
            title: format!("BTShareX Region {}", rand::random::<u32>()),
            result: None,
            quick_crop: cfg.region.quick_crop,
            opened: std::time::Instant::now(),
            annot: Vec::new(),
            annot_undo: Vec::new(),
            composite: None,
            annot_dirty: false,
            tool: DrawTool::Region,
            color: 0,
            size: 1,
            drawing: None,
            editing: None,
            step: 1,
            toolbar_mon,
        })
    }

    fn monitor_rect_at(&self, x: i32, y: i32) -> Option<Rect> {
        self.monitors.iter().find(|m| m.rect.contains(x, y)).or(self.monitors.first()).map(|m| m.rect)
    }

    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let (lx, ly) = (x - self.vs.x, y - self.vs.y);
        if lx < 0 || ly < 0 || lx >= self.shot.width() as i32 || ly >= self.shot.height() as i32 {
            return [0, 0, 0, 255];
        }
        self.shot.get_pixel(lx as u32, ly as u32).0
    }

    fn finish_rect(&mut self, r: Rect, action: Option<QuickAction>) {
        let r = r.intersect(&self.vs);
        if r.w < 2 || r.h < 2 {
            return;
        }
        if !self.mode.wants_image() {
            self.result = Some(OverlayResult::Region { rect: r, mode: self.mode, wf: self.wf });
            return;
        }
        let mut img = if self.mode == Mode::CaptureTransparent {
            // live capture of the region (overlay is hidden first by the caller's frame)
            crate::capture::capture_rect(r, false).unwrap_or_else(|_| self.crop(r))
        } else {
            self.crop(r)
        };
        match self.shape {
            RegionShape::Ellipse => {
                let (cx, cy, rx, ry) = (img.width() as f32 / 2.0, img.height() as f32 / 2.0, img.width() as f32 / 2.0, img.height() as f32 / 2.0);
                for (x, y, p) in img.enumerate_pixels_mut() {
                    let d = ((x as f32 + 0.5 - cx) / rx).powi(2) + ((y as f32 + 0.5 - cy) / ry).powi(2);
                    if d > 1.0 {
                        p[3] = 0;
                    }
                }
            }
            RegionShape::Freehand if self.freehand.len() > 2 => {
                let poly: Vec<(f32, f32)> = self.freehand.iter().map(|&(x, y)| ((x - r.x) as f32, (y - r.y) as f32)).collect();
                for (x, y, p) in img.enumerate_pixels_mut() {
                    if !point_in_poly(x as f32 + 0.5, y as f32 + 0.5, &poly) {
                        p[3] = 0;
                    }
                }
            }
            _ => {}
        }
        self.result = Some(OverlayResult::Image { img, rect: r, mode: self.mode, wf: self.wf, action });
    }

    fn crop(&self, r: Rect) -> RgbaImage {
        let base = self.composite.as_ref().unwrap_or(&self.shot);
        image::imageops::crop_imm(&**base, (r.x - self.vs.x) as u32, (r.y - self.vs.y) as u32, r.w as u32, r.h as u32).to_image()
    }

    fn can_draw(&self) -> bool {
        matches!(self.mode, Mode::Capture | Mode::CaptureLight | Mode::Pin)
    }

    fn style(&self) -> Style {
        let c = COLORS[self.color];
        let dark = c[0] as u32 + c[1] as u32 + c[2] as u32 > 380;
        // text: fill uses the picked colour, outline is black for light colours, white for dark ones
        let outline = if dark { [0, 0, 0, 255] } else { [255, 255, 255, 255] };
        Style {
            stroke: if self.tool == DrawTool::Text { outline } else { c },
            fill: [0, 0, 0, 0],
            width: SIZES[self.size],
            shadow: true,
            corner_radius: 3.0,
            arrow_heads: ArrowHeads::End,
            font_size: FONT_SIZES[self.size],
            bold: true,
            text_color: c,
            highlight: c,
            blur_radius: 14.0 + self.size as f32 * 8.0,
            pixel_size: 10.0 + self.size as f32 * 6.0,
            // text outline contrasts with the text colour
            ..Style { stroke: if dark { [20, 20, 20, 255] } else { [255, 255, 255, 255] }, ..Default::default() }
        }
    }

    /// Re-renders the annotated screen and refreshes the tiles.
    fn rebuild(&mut self) {
        self.annot_dirty = false;
        self.composite = if self.annot.is_empty() { None } else { Some(Arc::new(crate::editor::render::render(&self.shot, &self.annot, 0))) };
        let base = self.composite.clone().unwrap_or_else(|| self.shot.clone());
        let opts = egui::TextureOptions { magnification: egui::TextureFilter::Nearest, minification: egui::TextureFilter::Linear, ..Default::default() };
        for (tex, r) in &mut self.tiles {
            tex.set(tile_image(&base, *r), opts);
        }
    }

    fn commit(&mut self, shape: Shape) {
        self.annot_undo.push(self.annot.clone());
        self.annot.push(shape);
        self.annot_dirty = true;
    }

    fn undo(&mut self) {
        if let Some(prev) = self.annot_undo.pop() {
            self.annot = prev;
            self.editing = None;
            self.annot_dirty = true;
        }
    }

    /// Mini editor tool strip at the top of the monitor.
    fn toolbar(&mut self, ctx: &egui::Context, to_pt: &dyn Fn(i32, i32) -> egui::Pos2) -> Option<QuickAction> {
        let tk = super::theme::DARK;
        let top = to_pt(self.toolbar_mon.x + self.toolbar_mon.w / 2, self.toolbar_mon.y);
        let mut act = None;
        egui::Area::new(egui::Id::new("overlay_tools")).fixed_pos(egui::pos2(top.x, top.y + 12.0)).pivot(egui::Align2::CENTER_TOP).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::default().fill(tk.panel).stroke(egui::Stroke::new(1.0, tk.border)).corner_radius(10).inner_margin(egui::Margin::symmetric(8, 6)).show(ui, |ui| {
                ui.visuals_mut().override_text_color = Some(tk.text);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let tools = [
                        (DrawTool::Region, Ic::Region, "Select area"),
                        (DrawTool::Rect, Ic::Rect, "Rectangle"),
                        (DrawTool::Arrow, Ic::Arrow, "Arrow"),
                        (DrawTool::Line, Ic::Line, "Line"),
                        (DrawTool::Pen, Ic::Pen, "Pen"),
                        (DrawTool::Text, Ic::Text, "Text"),
                        (DrawTool::Step, Ic::Step, "Numbered step"),
                        (DrawTool::Marker, Ic::Highlight, "Marker"),
                        (DrawTool::Blur, Ic::Blur, "Blur"),
                        (DrawTool::Pixelate, Ic::Pixelate, "Pixelate"),
                    ];
                    for (tool, ic, tip) in tools {
                        if dark_button(ui, ic, t(tip), self.tool == tool).clicked() {
                            self.tool = tool;
                            self.editing = None;
                        }
                    }
                    ui.add_space(6.0);
                    for (i, c) in COLORS.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
                        let col = Color32::from_rgb(c[0], c[1], c[2]);
                        ui.painter().circle_filled(r.center(), 7.0, col);
                        ui.painter().circle_stroke(r.center(), 7.0, egui::Stroke::new(1.0, Color32::from_white_alpha(60)));
                        if self.color == i {
                            ui.painter().circle_stroke(r.center(), 10.0, egui::Stroke::new(1.5, tk.text));
                        }
                        if resp.clicked() {
                            self.color = i;
                        }
                    }
                    ui.add_space(4.0);
                    for i in 0..3 {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(22.0), egui::Sense::click());
                        if self.size == i {
                            ui.painter().rect_filled(r, 6.0, tk.hover);
                        }
                        ui.painter().circle_filled(r.center(), 2.0 + i as f32 * 2.0, if self.size == i { tk.text } else { tk.muted });
                        if resp.on_hover_text(t("Size")).clicked() {
                            self.size = i;
                        }
                    }
                    ui.add_space(6.0);
                    if dark_button(ui, Ic::Undo, t("Undo (Ctrl+Z)"), false).clicked() {
                        self.undo();
                    }
                    if dark_button(ui, Ic::Pencil, t("Open in the full editor"), false).clicked() {
                        act = Some(QuickAction::Edit);
                    }
                    if dark_button(ui, Ic::Check, t("Capture (Enter)"), false).clicked() {
                        act = Some(QuickAction::Capture);
                    }
                    if dark_button(ui, Ic::Close, t("Cancel (Esc)"), false).clicked() {
                        self.result = Some(OverlayResult::Cancel);
                    }
                });
            });
        });
        act
    }

    fn color_text(fmt: &str, c: [u8; 4]) -> String {
        let (h, s, v) = rgb_to_hsv(c);
        fmt.replace("$hex", &format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
            .replace("$r", &c[0].to_string())
            .replace("$g", &c[1].to_string())
            .replace("$b", &c[2].to_string())
            .replace("$a", &c[3].to_string())
            .replace("$h", &format!("{h:.0}"))
            .replace("$s", &format!("{s:.0}"))
            .replace("$v", &format!("{v:.0}"))
            .replace("$dec", &(((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32).to_string())
    }

    pub fn show(&mut self, ctx: &egui::Context, cfg: &Config) {
        let vid = egui::ViewportId::from_hash_of(&self.title);
        let scale = self.monitors.iter().find(|m| m.primary).map_or(1.0, |m| m.scale);
        let builder = egui::ViewportBuilder::default()
            .with_title(self.title.clone())
            .with_decorations(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_resizable(false)
            .with_position([self.vs.x as f32 / scale, self.vs.y as f32 / scale])
            .with_inner_size([self.vs.w as f32 / scale, self.vs.h as f32 / scale]);
        ctx.show_viewport_immediate(vid, builder, |ctx, _| self.ui(ctx, cfg));
    }

    fn ui(&mut self, ctx: &egui::Context, cfg: &Config) {
        // pin the window exactly over the virtual screen in physical pixels (mixed DPI safe)
        if self.positioned < 30 {
            if let Some(h) = platform::find_window_exact(&self.title) {
                if platform::window_rect(h) != self.vs || self.positioned == 0 {
                    platform::set_window_rect(h, self.vs, true, true);
                    platform::activate_window(h);
                } else {
                    self.positioned = 30;
                }
            }
            if self.positioned < 30 {
                self.positioned += 1;
                ctx.request_repaint();
            }
        }
        if self.annot_dirty {
            self.rebuild();
        }
        let ppp = ctx.pixels_per_point();
        let vs0 = self.vs;
        let to_pt = move |x: i32, y: i32| Pos2::new((x - vs0.x) as f32 / ppp, (y - vs0.y) as f32 / ppp);
        let rect_pt = move |r: Rect| egui::Rect::from_min_max(to_pt(r.x, r.y), to_pt(r.right(), r.bottom()));
        let (cx, cy) = platform::cursor_pos();
        let mouse = (cx, cy);

        // ---------------- input
        let (esc, enter, tab, f_key, m_key, space, ctrl_c, arrows, num) = ctx.input(|i| {
            let mut num = None;
            for (k, n) in [(egui::Key::Num1, 1), (egui::Key::Num2, 2), (egui::Key::Num3, 3), (egui::Key::Num4, 4), (egui::Key::Num5, 5), (egui::Key::Num6, 6), (egui::Key::Num7, 7), (egui::Key::Num8, 8), (egui::Key::Num9, 9)] {
                if i.key_pressed(k) {
                    num = Some(n);
                }
            }
            let step = if i.modifiers.shift { 10 } else { 1 };
            let mut arrows = (0, 0);
            if i.key_pressed(egui::Key::ArrowLeft) {
                arrows.0 -= step;
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                arrows.0 += step;
            }
            if i.key_pressed(egui::Key::ArrowUp) {
                arrows.1 -= step;
            }
            if i.key_pressed(egui::Key::ArrowDown) {
                arrows.1 += step;
            }
            (
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Tab),
                i.key_pressed(egui::Key::F),
                i.key_pressed(egui::Key::M),
                i.key_pressed(egui::Key::Space),
                i.modifiers.command && i.key_pressed(egui::Key::C),
                arrows,
                num,
            )
        });
        let typing = self.editing.is_some();
        let (esc, enter, tab, f_key, m_key, space, ctrl_c, arrows, num) = if typing { (esc, false, false, false, false, false, false, (0, 0), None) } else { (esc, enter, tab, f_key, m_key, space, ctrl_c, arrows, num) };
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) && !typing {
            self.undo();
        }
        if esc && typing {
            self.editing = None;
            self.annot_dirty = true;
        } else if esc {
            if self.sel.is_some() && !self.quick_crop {
                self.sel = None;
            } else {
                self.result = Some(OverlayResult::Cancel);
                return;
            }
        }
        if arrows != (0, 0) {
            platform::set_cursor_pos(cx + arrows.0, cy + arrows.1);
        }
        if tab {
            self.shape = match self.shape {
                RegionShape::Rect => RegionShape::Ellipse,
                RegionShape::Ellipse => RegionShape::Freehand,
                RegionShape::Freehand => RegionShape::Rect,
            };
        }
        if m_key {
            self.magnifier = !self.magnifier;
        }
        if f_key || space {
            let vs = self.vs;
            return self.finish_rect(vs, None);
        }
        if let Some(n) = num {
            if let Some(m) = self.monitors.get(n - 1) {
                let r = m.rect;
                return self.finish_rect(r, None);
            }
        }
        if ctrl_c || (self.mode == Mode::ColorPicker && ctx.input(|i| i.pointer.primary_released()) && self.opened.elapsed().as_millis() > 150) {
            let c = self.pixel(cx, cy);
            self.result = Some(OverlayResult::Color { rgba: c, text: Self::color_text(&cfg.region.color_picker_format, c) });
            return;
        }
        if enter {
            if let Some(r) = self.sel {
                return self.finish_rect(r, None);
            }
            if let Some(r) = self.monitor_rect_at(cx, cy) {
                return self.finish_rect(r, None);
            }
        }

        // window under cursor (for snapping)
        let hover_win = self.windows.iter().find(|w| w.rect.contains(cx, cy)).map(|w| w.rect.intersect(&self.vs));
        let hover_rect = if cfg.region.snap_to_controls {
            self.children.iter().filter(|r| r.contains(cx, cy)).min_by_key(|r| r.area()).copied().or(hover_win)
        } else {
            hover_win
        };

        let (pressed, released, down, secondary) = ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down(), i.pointer.secondary_clicked()));
        if secondary {
            if self.sel.is_some() {
                self.sel = None;
                self.drag_start = None;
            } else {
                self.result = Some(OverlayResult::Cancel);
                return;
            }
        }
        let over_toolbar = ctx.is_pointer_over_area();
        let drawing_mode = self.can_draw() && self.tool != DrawTool::Region;
        let p_img = [(cx - self.vs.x) as f32, (cy - self.vs.y) as f32];
        if drawing_mode {
            if pressed && !over_toolbar {
                if self.editing.is_some() {
                    self.editing = None;
                    self.annot_dirty = true;
                }
                let st = self.style();
                match self.tool {
                    DrawTool::Step => {
                        let n = self.step;
                        self.step += 1;
                        self.commit(Shape::new(ShapeKind::Step { number: n }, vec![p_img], Style { fill: COLORS[self.color], text_color: if self.color == 4 { [20, 20, 20, 255] } else { [255, 255, 255, 255] }, font_size: FONT_SIZES[self.size] * 0.8, ..st }));
                    }
                    DrawTool::Text => {
                        let fs = FONT_SIZES[self.size];
                        self.commit(Shape::new(ShapeKind::TextOutline { text: String::new() }, vec![p_img, [p_img[0] + fs * 10.0, p_img[1] + fs * 1.7]], st));
                        self.editing = Some(self.annot.len() - 1);
                    }
                    tool => {
                        let kind = match tool {
                            DrawTool::Rect => ShapeKind::Rectangle,
                            DrawTool::Arrow => ShapeKind::Arrow,
                            DrawTool::Line => ShapeKind::Line,
                            DrawTool::Pen => ShapeKind::Freehand,
                            DrawTool::Marker => ShapeKind::Highlight,
                            DrawTool::Blur => ShapeKind::Blur,
                            _ => ShapeKind::Pixelate,
                        };
                        self.drawing = Some(Shape::new(kind, vec![p_img, p_img], st));
                    }
                }
            }
            if down {
                if let Some(d) = &mut self.drawing {
                    if matches!(d.kind, ShapeKind::Freehand) {
                        if d.points.last().map(|l| (l[0] - p_img[0]).abs() + (l[1] - p_img[1]).abs() > 1.5).unwrap_or(true) {
                            d.points.push(p_img);
                        }
                    } else if d.points.len() >= 2 {
                        d.points[1] = p_img;
                    }
                }
            }
            if released {
                if let Some(d) = self.drawing.take() {
                    let b = d.rect();
                    let big = (b[2] - b[0]).abs() > 3.0 || (b[3] - b[1]).abs() > 3.0 || d.points.len() > 3;
                    if big {
                        let d = if matches!(d.kind, ShapeKind::Freehand) { d } else { Shape { points: d.points[..2].to_vec(), ..d } };
                        self.commit(d);
                    }
                }
            }
        }
        if pressed && !over_toolbar && !drawing_mode && self.mode != Mode::ColorPicker {
            // existing selection: resize handles / move
            let handle = self.sel.and_then(|s| handle_at(s, cx, cy, (HANDLE * ppp) as i32 + 2));
            if let (Some(h), Some(s)) = (handle, self.sel) {
                self.resizing = Some((h, s));
            } else if let Some(s) = self.sel.filter(|s| s.contains(cx, cy) && !self.quick_crop) {
                self.moving = Some((cx, cy, s));
            } else {
                self.drag_start = Some(mouse);
                self.freehand = vec![mouse];
                self.sel = None;
            }
        }
        if down && !drawing_mode {
            if let Some((h, orig)) = self.resizing {
                self.sel = Some(resize(orig, h, cx, cy));
            } else if let Some((mx, my, orig)) = self.moving {
                self.sel = Some(Rect::new(orig.x + cx - mx, orig.y + cy - my, orig.w, orig.h));
            } else if let Some((sx, sy)) = self.drag_start {
                if self.shape == RegionShape::Freehand {
                    if self.freehand.last() != Some(&mouse) {
                        self.freehand.push(mouse);
                    }
                    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                    for &(x, y) in &self.freehand {
                        l = l.min(x);
                        t = t.min(y);
                        r = r.max(x + 1);
                        b = b.max(y + 1);
                    }
                    self.sel = Some(Rect::from_ltrb(l, t, r, b));
                } else if (cx - sx).abs() > 2 || (cy - sy).abs() > 2 {
                    let mut r = Rect::from_ltrb(sx.min(cx), sy.min(cy), sx.max(cx) + 1, sy.max(cy) + 1);
                    if ctx.input(|i| i.modifiers.shift) {
                        let s = r.w.max(r.h);
                        r = Rect::new(if cx < sx { sx - s } else { sx }, if cy < sy { sy - s } else { sy }, s, s);
                    }
                    self.sel = Some(r);
                }
            }
        }
        if released && !drawing_mode {
            let was_drag = self.drag_start.is_some();
            let was_edit = self.resizing.is_some() || self.moving.is_some();
            self.resizing = None;
            self.moving = None;
            if let Some((sx, sy)) = self.drag_start.take() {
                let clicked = (cx - sx).abs() <= 2 && (cy - sy).abs() <= 2 && self.shape != RegionShape::Freehand;
                if clicked {
                    // click = snap to window / monitor under cursor
                    let r = hover_rect.or_else(|| self.monitor_rect_at(cx, cy)).unwrap_or(self.vs);
                    if self.mode == Mode::Ruler {
                        self.sel = None;
                    } else if self.quick_crop || cfg.region.instant_on_click {
                        return self.finish_rect(r, None);
                    } else {
                        self.sel = Some(r);
                    }
                } else if was_drag && self.mode != Mode::Ruler {
                    if let Some(r) = self.sel {
                        if self.quick_crop {
                            return self.finish_rect(r, None);
                        }
                    }
                }
            }
            let _ = was_edit;
        }

        // ---------------- drawing
        let light = self.mode == Mode::CaptureLight;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let painter = ui.painter();
            for (tex, r) in &self.tiles {
                let rr = egui::Rect::from_min_size(Pos2::new(r.x as f32 / ppp, r.y as f32 / ppp), Vec2::new(r.w as f32 / ppp, r.h as f32 / ppp));
                painter.image(tex.id(), rr, egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            let full = ui.max_rect();
            let dim = Color32::from_black_alpha((cfg.region.dim_opacity.clamp(0.0, 0.9) * 255.0) as u8);
            let accent = Color32::from_rgb(cfg.region.border_color[0], cfg.region.border_color[1], cfg.region.border_color[2]);
            let focus = self.sel.or(if self.drag_start.is_none() && self.mode != Mode::ColorPicker && self.mode != Mode::Ruler { hover_rect } else { None });
            match focus {
                Some(r) if !light => {
                    let s = rect_pt(r);
                    painter.rect_filled(egui::Rect::from_min_max(full.min, Pos2::new(full.max.x, s.min.y)), 0.0, dim);
                    painter.rect_filled(egui::Rect::from_min_max(Pos2::new(full.min.x, s.max.y), full.max), 0.0, dim);
                    painter.rect_filled(egui::Rect::from_min_max(Pos2::new(full.min.x, s.min.y), Pos2::new(s.min.x, s.max.y)), 0.0, dim);
                    painter.rect_filled(egui::Rect::from_min_max(Pos2::new(s.max.x, s.min.y), Pos2::new(full.max.x, s.max.y)), 0.0, dim);
                }
                _ if !light && self.mode != Mode::ColorPicker => {
                    painter.rect_filled(full, 0.0, dim);
                }
                _ => {}
            }
            if let Some(r) = focus {
                let s = rect_pt(r);
                let stroke_w = if self.sel.is_some() { 2.0 } else { 1.5 };
                match self.shape {
                    RegionShape::Ellipse if self.sel.is_some() => {
                        painter.add(egui::Shape::closed_line(ellipse(s), Stroke::new(stroke_w, accent)));
                        painter.rect_stroke(s, 0.0, Stroke::new(1.0, accent.gamma_multiply(0.4)), egui::StrokeKind::Outside);
                    }
                    RegionShape::Freehand if self.freehand.len() > 1 => {
                        let pts: Vec<Pos2> = self.freehand.iter().map(|&(x, y)| to_pt(x, y)).collect();
                        painter.add(egui::Shape::closed_line(pts, Stroke::new(stroke_w, accent)));
                    }
                    _ => {
                        painter.rect_stroke(s, 0.0, Stroke::new(stroke_w, accent), egui::StrokeKind::Outside);
                    }
                }
                // size label
                if cfg.region.show_info {
                    let label = format!("{} × {}", r.w, r.h);
                    let pos = Pos2::new(s.min.x, (s.min.y - 24.0).max(4.0));
                    let galley = painter.layout_no_wrap(label, egui::FontId::proportional(13.0), Color32::WHITE);
                    painter.rect_filled(egui::Rect::from_min_size(pos, galley.size() + Vec2::new(10.0, 6.0)), 4.0, Color32::from_black_alpha(190));
                    painter.galley(pos + Vec2::new(5.0, 3.0), galley, Color32::WHITE);
                }
                if self.sel.is_some() && !self.quick_crop {
                    for h in handles(s) {
                        painter.rect_filled(egui::Rect::from_center_size(h, Vec2::splat(HANDLE * 1.6)), 2.0, Color32::WHITE);
                        painter.rect_stroke(egui::Rect::from_center_size(h, Vec2::splat(HANDLE * 1.6)), 2.0, Stroke::new(1.0, accent), egui::StrokeKind::Inside);
                    }
                }
            }
            // ruler measurements
            if self.mode == Mode::Ruler {
                if let Some(r) = self.sel {
                    let s = rect_pt(r);
                    painter.line_segment([s.min, s.max], Stroke::new(1.0, accent));
                    let diag = ((r.w * r.w + r.h * r.h) as f64).sqrt();
                    let angle = (r.h as f64).atan2(r.w as f64).to_degrees();
                    let txt = format!("X: {}  Y: {}\n{} × {} px\n{}: {:.1} px\n{}: {:.1}°\n{}: {} px²", r.x, r.y, r.w, r.h, t("Diagonal"), diag, t("Angle"), angle, t("Area"), r.w as i64 * r.h as i64);
                    let galley = painter.layout_no_wrap(txt, egui::FontId::proportional(13.0), Color32::WHITE);
                    let pos = s.max + Vec2::new(8.0, 8.0);
                    painter.rect_filled(egui::Rect::from_min_size(pos, galley.size() + Vec2::new(12.0, 8.0)), 6.0, Color32::from_black_alpha(210));
                    painter.galley(pos + Vec2::new(6.0, 4.0), galley, Color32::WHITE);
                }
            }
            // crosshair
            let cur = to_pt(cx, cy);
            if cfg.region.show_crosshair || self.mode == Mode::Ruler {
                painter.line_segment([Pos2::new(full.min.x, cur.y), Pos2::new(full.max.x, cur.y)], Stroke::new(1.0, accent.gamma_multiply(0.6)));
                painter.line_segment([Pos2::new(cur.x, full.min.y), Pos2::new(cur.x, full.max.y)], Stroke::new(1.0, accent.gamma_multiply(0.6)));
            }
            // magnifier with pixel grid + colour readout
            if self.magnifier || self.mode == Mode::ColorPicker {
                let n = cfg.region.magnifier_pixels.clamp(5, 41) as i32 | 1;
                let zoom = cfg.region.magnifier_zoom.clamp(4, 20) as f32;
                let size = n as f32 * zoom / ppp;
                let mut pos = cur + Vec2::new(24.0, 24.0);
                if pos.x + size > full.max.x {
                    pos.x = cur.x - 24.0 - size;
                }
                if pos.y + size + 44.0 > full.max.y {
                    pos.y = cur.y - 24.0 - size - 44.0;
                }
                let mr = egui::Rect::from_min_size(pos, Vec2::splat(size));
                painter.rect_filled(mr.expand(2.0), 6.0, Color32::from_black_alpha(220));
                let cell = zoom / ppp;
                for dy in 0..n {
                    for dx in 0..n {
                        let c = self.pixel(cx + dx - n / 2, cy + dy - n / 2);
                        let r = egui::Rect::from_min_size(pos + Vec2::new(dx as f32 * cell, dy as f32 * cell), Vec2::splat(cell));
                        painter.rect_filled(r, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
                    }
                }
                let center = egui::Rect::from_min_size(pos + Vec2::splat((n / 2) as f32 * cell), Vec2::splat(cell));
                painter.rect_stroke(center, 0.0, Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Outside);
                painter.rect_stroke(center.expand(1.0), 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
                let c = self.pixel(cx, cy);
                let info = format!("{}, {}   #{:02X}{:02X}{:02X}", cx, cy, c[0], c[1], c[2]);
                let ir = egui::Rect::from_min_size(Pos2::new(pos.x - 2.0, mr.max.y + 4.0), Vec2::new(size + 4.0, 22.0));
                painter.rect_filled(ir, 4.0, Color32::from_black_alpha(220));
                painter.rect_filled(egui::Rect::from_min_size(ir.min + Vec2::new(4.0, 4.0), Vec2::splat(14.0)), 3.0, Color32::from_rgb(c[0], c[1], c[2]));
                painter.text(ir.min + Vec2::new(22.0, 11.0), egui::Align2::LEFT_CENTER, info, egui::FontId::monospace(11.5), Color32::WHITE);
            }
            // hint bar
            if self.sel.is_none() && self.drag_start.is_none() {
                if let Some(r) = self.monitor_rect_at(cx, cy) {
                    let top = to_pt(r.x + r.w / 2, r.y);
                    let shape = match self.shape {
                        RegionShape::Rect => t("Rectangle"),
                        RegionShape::Ellipse => t("Ellipse"),
                        RegionShape::Freehand => t("Freehand"),
                    };
                    let txt = format!("{}   [{}]", t(self.mode.hint()), shape);
                    let galley = painter.layout_no_wrap(txt, egui::FontId::proportional(13.5), Color32::WHITE);
                    let r = egui::Rect::from_center_size(Pos2::new(top.x, top.y + 30.0), galley.size() + Vec2::new(24.0, 12.0));
                    painter.rect_filled(r, 8.0, Color32::from_black_alpha(200));
                    painter.galley(r.min + Vec2::new(12.0, 6.0), galley, Color32::WHITE);
                }
            }
        });

        // ---------------- mini editor: live preview of the shape being drawn
        if let Some(d) = &self.drawing {
            let c = d.style.stroke;
            let col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], 255);
            let w = (d.style.width / ppp).max(1.0);
            let pts: Vec<egui::Pos2> = d.points.iter().map(|p| to_pt(p[0] as i32 + self.vs.x, p[1] as i32 + self.vs.y)).collect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("draw_preview")));
            match d.kind {
                ShapeKind::Freehand => {
                    painter.add(egui::Shape::line(pts, egui::Stroke::new(w, col)));
                }
                ShapeKind::Line | ShapeKind::Arrow if pts.len() >= 2 => {
                    painter.line_segment([pts[0], pts[1]], egui::Stroke::new(w, col));
                    if matches!(d.kind, ShapeKind::Arrow) {
                        let dir = (pts[1] - pts[0]).normalized();
                        let n = egui::vec2(-dir.y, dir.x);
                        let size = (w * 3.0 + 8.0 / ppp).max(8.0);
                        let base = pts[1] - dir * size;
                        painter.add(egui::Shape::convex_polygon(vec![pts[1], base + n * size * 0.6, base - n * size * 0.6], col, egui::Stroke::NONE));
                    }
                }
                ShapeKind::Highlight if pts.len() >= 2 => {
                    painter.rect_filled(egui::Rect::from_two_pos(pts[0], pts[1]), 0.0, col.gamma_multiply(0.35));
                }
                ShapeKind::Blur | ShapeKind::Pixelate if pts.len() >= 2 => {
                    let r = egui::Rect::from_two_pos(pts[0], pts[1]);
                    painter.rect_filled(r, 0.0, Color32::from_white_alpha(30));
                    painter.rect_stroke(r, 0.0, egui::Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
                }
                _ if pts.len() >= 2 => {
                    painter.rect_stroke(egui::Rect::from_two_pos(pts[0], pts[1]), 3.0, egui::Stroke::new(w, col), egui::StrokeKind::Middle);
                }
                _ => {}
            }
        }
        // text being typed
        if let Some(i) = self.editing {
            if i < self.annot.len() {
                let r = self.annot[i].rect();
                let pos = to_pt(r[0] as i32 + self.vs.x, r[3] as i32 + self.vs.y + 6);
                let mut text = self.annot[i].kind.text().unwrap_or_default().to_string();
                let mut changed = false;
                egui::Area::new(egui::Id::new("overlay_text")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        let r = ui.add(egui::TextEdit::multiline(&mut text).desired_rows(2).desired_width(260.0).hint_text(t("Type, then click anywhere")));
                        r.request_focus();
                        changed = r.changed();
                    });
                });
                if changed {
                    if let Some(tx) = self.annot[i].kind.text_mut() {
                        *tx = text.clone();
                    }
                    let (tw, th) = crate::editor::render::measure(&self.annot[i].style, &text, 0.0);
                    let pad = self.annot[i].style.font_size * 0.5;
                    let r = self.annot[i].rect();
                    self.annot[i].points = vec![[r[0], r[1]], [r[0] + (tw + pad * 2.0).max(40.0), r[1] + th + pad * 2.0]];
                    self.annot_dirty = true;
                }
            }
        }
        if self.can_draw() {
            if let Some(a) = self.toolbar(ctx, &to_pt) {
                let r = self.sel.or_else(|| self.monitor_rect_at(cx, cy)).unwrap_or(self.vs);
                self.editing = None;
                if self.annot_dirty {
                    self.rebuild();
                }
                return self.finish_rect(r, if a == QuickAction::Capture { None } else { Some(a) });
            }
        }

        // ---------------- quick action toolbar (when not in quick-crop mode)
        if let Some(r) = self.sel.filter(|_| !self.quick_crop && self.drag_start.is_none() && self.resizing.is_none() && self.moving.is_none()) {
            let s = rect_pt(r);
            let screen_bottom = ctx.screen_rect().max.y;
            let pos = if s.max.y + 52.0 < screen_bottom { Pos2::new(s.min.x, s.max.y + 8.0) } else { Pos2::new(s.min.x, (s.min.y - 48.0).max(4.0)) };
            let mut act: Option<QuickAction> = None;
            egui::Area::new(egui::Id::new("overlay_toolbar")).fixed_pos(pos).order(egui::Order::Foreground).show(ctx, |ui| {
                egui::Frame::default().fill(super::theme::DARK.panel).stroke(egui::Stroke::new(1.0, super::theme::DARK.border)).corner_radius(10).inner_margin(6).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let buttons: Vec<(QuickAction, Ic, &str)> = if self.mode.wants_image() && self.mode.is_capture() {
                            vec![
                                (QuickAction::Capture, Ic::Check, "Capture (Enter)"),
                                (QuickAction::Edit, Ic::Pencil, "Open in the full editor"),
                                (QuickAction::Copy, Ic::Copy, "Copy"),
                                (QuickAction::Save, Ic::Download, "Save"),
                                (QuickAction::Upload, Ic::Upload, "Upload"),
                                (QuickAction::Pin, Ic::Pin, "Pin to screen"),
                                (QuickAction::Ocr, Ic::Ocr, "Recognise text"),
                                (QuickAction::Qr, Ic::Qr, "Scan QR code"),
                                (QuickAction::Ai, Ic::Sparkle, "Describe with AI"),
                            ]
                        } else {
                            vec![(QuickAction::Capture, Ic::Check, "Confirm (Enter)")]
                        };
                        for (a, ic, tip) in buttons {
                            if dark_button(ui, ic, t(tip), false).clicked() {
                                act = Some(a);
                            }
                        }
                        if dark_button(ui, Ic::Close, t("Cancel (Esc)"), false).clicked() {
                            self.result = Some(OverlayResult::Cancel);
                        }
                    });
                });
            });
            if let Some(a) = act {
                return self.finish_rect(r, if a == QuickAction::Capture { None } else { Some(a) });
            }
        }
        ctx.set_cursor_icon(if self.can_draw() && self.tool == DrawTool::Text { egui::CursorIcon::Text } else { egui::CursorIcon::Crosshair });
        if self.annot_dirty {
            ctx.request_repaint();
        }
    }
}

fn handles(s: egui::Rect) -> [Pos2; 8] {
    let (l, t, r, b, cx, cy) = (s.min.x, s.min.y, s.max.x, s.max.y, s.center().x, s.center().y);
    [Pos2::new(l, t), Pos2::new(cx, t), Pos2::new(r, t), Pos2::new(r, cy), Pos2::new(r, b), Pos2::new(cx, b), Pos2::new(l, b), Pos2::new(l, cy)]
}

fn handle_at(s: Rect, x: i32, y: i32, tol: i32) -> Option<u8> {
    let pts = [(s.x, s.y), (s.x + s.w / 2, s.y), (s.right(), s.y), (s.right(), s.y + s.h / 2), (s.right(), s.bottom()), (s.x + s.w / 2, s.bottom()), (s.x, s.bottom()), (s.x, s.y + s.h / 2)];
    pts.iter().position(|&(px, py)| (px - x).abs() <= tol && (py - y).abs() <= tol).map(|i| i as u8)
}

fn resize(o: Rect, h: u8, x: i32, y: i32) -> Rect {
    let (mut l, mut t, mut r, mut b) = (o.x, o.y, o.right(), o.bottom());
    match h {
        0 => {
            l = x;
            t = y
        }
        1 => t = y,
        2 => {
            r = x;
            t = y
        }
        3 => r = x,
        4 => {
            r = x;
            b = y
        }
        5 => b = y,
        6 => {
            l = x;
            b = y
        }
        _ => l = x,
    }
    Rect::from_ltrb(l.min(r - 1), t.min(b - 1), r.max(l + 1), b.max(t + 1))
}

fn ellipse(r: egui::Rect) -> Vec<Pos2> {
    (0..64)
        .map(|i| {
            let a = i as f32 / 64.0 * std::f32::consts::TAU;
            Pos2::new(r.center().x + a.cos() * r.width() / 2.0, r.center().y + a.sin() * r.height() / 2.0)
        })
        .collect()
}

fn point_in_poly(x: f32, y: f32, poly: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (xi, yi) = poly[i];
        let (xj, yj) = poly[j];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

pub fn rgb_to_hsv(c: [u8; 4]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max == 0.0 { 0.0 } else { d / max };
    (h, s * 100.0, max * 100.0)
}

/// Icon button styled for the dark overlay chrome (always dark, independent of app theme).
fn dark_button(ui: &mut egui::Ui, ic: Ic, tip: &str, selected: bool) -> egui::Response {
    let tk = super::theme::DARK;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), egui::Sense::click());
    if selected {
        ui.painter().rect_filled(rect, 6.0, tk.selected_bg);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, tk.hover);
    }
    let col = if selected { tk.selected_fg } else if resp.hovered() { tk.text } else { tk.muted };
    icons::paint(ui, rect.shrink(6.0), ic, col);
    resp.on_hover_text(tip)
}
