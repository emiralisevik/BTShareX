//! Image editor (annotation tool), shown in its own window.

pub mod render;
pub mod shapes;

use crate::config::EditorTool;
use crate::i18n::t;
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};
use image::RgbaImage;
use shapes::*;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorAction {
    Done,
    Cancel,
    Save,
    SaveAs,
    Copy,
    Upload,
    Pin,
    Print,
}

/// Result handed back to the app when the user finishes.
pub struct EditorOutput {
    pub action: EditorAction,
    pub image: RgbaImage,
    /// Encoded animated GIF when animated stickers are present.
    pub animated_gif: Option<Vec<u8>>,
}

#[derive(Clone)]
struct Snapshot {
    base: Arc<RgbaImage>,
    shapes: Vec<Shape>,
}

enum Drag {
    Create { start: [f32; 2] },
    Move { idx: usize, last: [f32; 2], moved: bool },
    Handle { idx: usize, point: usize },
    Pan { last: Pos2 },
    Region { start: [f32; 2], cur: [f32; 2], tool: EditorTool },
}

struct Sprite {
    tex: egui::TextureHandle,
    origin: [f32; 2],
    size: [f32; 2],
}

pub struct Editor {
    pub id: u64,
    pub title: String,
    base: Arc<RgbaImage>,
    shapes: Vec<Shape>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    pub tool: EditorTool,
    pub style: Style,
    selected: Option<usize>,
    drag: Option<Drag>,
    editing_text: Option<usize>,
    tex: Option<egui::TextureHandle>,
    tex_scale: f32,
    dirty: bool,
    excluded: Vec<u64>,
    sprites: std::collections::HashMap<u64, Sprite>,
    anim_tex: std::collections::HashMap<u64, egui::TextureHandle>,
    zoom: f32,
    pan: Vec2,
    fit: bool,
    step: u32,
    t0: Instant,
    pub sticker_path: Option<String>,
    pub image_path: Option<String>,
    show_stickers: bool,
    sticker_thumbs: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    packs: Option<Vec<crate::stickers::InstalledPack>>,
    pack_sel: usize,
    resize_dlg: Option<(u32, u32, bool)>,
    canvas_dlg: Option<[i32; 4]>,
    pub output: Option<EditorOutput>,
    pub effect_presets: Vec<String>,
    pub pending_preset: Option<String>,
    pub pending_beautify: bool,
    pub status: String,
}

impl Editor {
    pub fn new(img: RgbaImage, title: &str) -> Self {
        Editor {
            id: rand::random(),
            title: title.to_string(),
            base: Arc::new(img),
            shapes: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            tool: EditorTool::Rectangle,
            style: Style::default(),
            selected: None,
            drag: None,
            editing_text: None,
            tex: None,
            tex_scale: 1.0,
            dirty: true,
            excluded: Vec::new(),
            sprites: Default::default(),
            anim_tex: Default::default(),
            zoom: 1.0,
            pan: Vec2::ZERO,
            fit: true,
            step: 1,
            t0: Instant::now(),
            sticker_path: None,
            image_path: None,
            show_stickers: false,
            sticker_thumbs: Default::default(),
            packs: None,
            pack_sel: 0,
            resize_dlg: None,
            canvas_dlg: None,
            output: None,
            effect_presets: Vec::new(),
            pending_preset: None,
            pending_beautify: false,
            status: String::new(),
        }
    }

    pub fn image_size(&self) -> (u32, u32) {
        (self.base.width(), self.base.height())
    }

    fn snapshot(&mut self) {
        self.undo.push(Snapshot { base: self.base.clone(), shapes: self.shapes.clone() });
        if self.undo.len() > 60 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn undo(&mut self) {
        if let Some(s) = self.undo.pop() {
            self.redo.push(Snapshot { base: self.base.clone(), shapes: self.shapes.clone() });
            self.base = s.base;
            self.shapes = s.shapes;
            self.selected = None;
            self.editing_text = None;
            self.dirty = true;
        }
    }

    fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.undo.push(Snapshot { base: self.base.clone(), shapes: self.shapes.clone() });
            self.base = s.base;
            self.shapes = s.shapes;
            self.selected = None;
            self.dirty = true;
        }
    }

    /// Replaces the base image (effects / beautify / resize) keeping undo.
    pub fn apply_to_image(&mut self, f: impl FnOnce(RgbaImage) -> RgbaImage) {
        self.snapshot();
        let flat = self.flatten(0);
        self.base = Arc::new(f(flat));
        self.shapes.clear();
        self.selected = None;
        self.dirty = true;
    }

    /// Final image with all annotations at animation time `t_ms`.
    pub fn flatten(&self, t_ms: u32) -> RgbaImage {
        render::render(&self.base, &self.shapes, t_ms)
    }

    /// Renders the animated GIF if animated stickers are present.
    pub fn encode_animation(&self) -> Option<Vec<u8>> {
        let (dur, step) = render::animation_info(&self.shapes)?;
        let path = crate::paths::temp_dir().join(format!("edit-{}.gif", rand::random::<u32>()));
        let (w, h) = self.image_size();
        let mut gw = crate::codec::gifenc::GifWriter::create(&path, w, h, 8, true).ok()?;
        let mut t = 0;
        while t < dur {
            let frame = self.flatten(t);
            gw.add_frame(frame.as_raw(), (step / 10).max(2) as u16).ok()?;
            t += step;
        }
        drop(gw);
        let data = std::fs::read(&path).ok();
        let _ = std::fs::remove_file(path);
        data
    }

    fn finish(&mut self, action: EditorAction) {
        if action == EditorAction::Cancel {
            self.output = Some(EditorOutput { action, image: (*self.base).clone(), animated_gif: None });
            return;
        }
        self.editing_text = None;
        let anim = self.encode_animation();
        self.output = Some(EditorOutput { action, image: self.flatten(0), animated_gif: anim });
    }

    // ------------------------------------------------------------------ rendering cache

    fn is_animated_sticker(s: &Shape) -> bool {
        matches!(&s.kind, ShapeKind::Sticker { path } if render::sticker(path).map(|a| a.is_animated()).unwrap_or(false))
    }

    fn refresh_texture(&mut self, ctx: &egui::Context) {
        if !self.dirty && self.tex.is_some() {
            return;
        }
        self.dirty = false;
        // shapes drawn live on top: those being dragged, and animated stickers (when nothing is layered above them)
        let anim_ids: Vec<u64> = self.shapes.iter().filter(|s| Self::is_animated_sticker(s)).map(|s| s.id).collect();
        let last_anim = self.shapes.iter().rposition(|s| anim_ids.contains(&s.id));
        let effects_after = last_anim.map(|i| self.shapes[i + 1..].iter().any(|s| s.kind.is_effect())).unwrap_or(false);
        let mut skip: Vec<u64> = self.excluded.clone();
        if !effects_after {
            skip.extend(anim_ids.iter().copied());
        }
        if self.editing_text.is_some() {
            if let Some(s) = self.editing_text.and_then(|i| self.shapes.get(i)) {
                skip.retain(|id| *id != s.id);
            }
        }
        let visible: Vec<Shape> = self.shapes.iter().filter(|s| !skip.contains(&s.id)).cloned().collect();
        let img = render::render(&self.base, &visible, 0);
        let max = ctx.input(|i| i.max_texture_side).max(1024) as u32;
        let (w, h) = (img.width(), img.height());
        let scale = if w > max || h > max { max as f32 / w.max(h) as f32 } else { 1.0 };
        let shown = if scale < 1.0 { image::imageops::resize(&img, (w as f32 * scale) as u32, (h as f32 * scale) as u32, image::imageops::FilterType::Triangle) } else { img };
        let ci = egui::ColorImage::from_rgba_unmultiplied([shown.width() as usize, shown.height() as usize], shown.as_raw());
        self.tex_scale = scale;
        match &mut self.tex {
            Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
            None => self.tex = Some(ctx.load_texture(format!("editor-{}", self.id), ci, egui::TextureOptions::LINEAR)),
        }
        self.anim_tex.retain(|id, _| anim_ids.contains(id));
        if effects_after {
            self.anim_tex.clear();
        }
    }

    fn make_sprite(&mut self, ctx: &egui::Context, idx: usize) {
        let s = &self.shapes[idx];
        if s.kind.is_effect() {
            return;
        }
        let b = s.bounds();
        let pad = 6.0;
        let (ox, oy) = ((b[0] - pad).floor(), (b[1] - pad).floor());
        let (w, h) = (((b[2] - b[0]) + pad * 2.0).ceil().clamp(1.0, 4096.0) as u32, ((b[3] - b[1]) + pad * 2.0).ceil().clamp(1.0, 4096.0) as u32);
        let mut local = s.clone();
        local.translate(-ox, -oy);
        let img = render::render(&RgbaImage::new(w, h), &[local], 0);
        let ci = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw());
        let tex = ctx.load_texture(format!("sprite-{}", s.id), ci, egui::TextureOptions::LINEAR);
        self.sprites.insert(s.id, Sprite { tex, origin: [ox, oy], size: [w as f32, h as f32] });
    }

    // ------------------------------------------------------------------ UI

    /// Draws the editor into `ctx` (its own viewport). Returns true while open.
    pub fn show(&mut self, ctx: &egui::Context) {
        self.handle_keys(ctx);
        egui::TopBottomPanel::top("ed_tools").show(ctx, |ui| self.toolbar(ui));
        egui::TopBottomPanel::bottom("ed_actions").show(ctx, |ui| self.action_bar(ui));
        egui::SidePanel::right("ed_props").resizable(false).exact_width(230.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| self.properties(ui));
        });
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_gray(24))).show(ctx, |ui| self.canvas(ui));
        if self.show_stickers {
            self.sticker_window(ctx);
        }
        self.dialogs(ctx);
    }

    fn tool_button(&mut self, ui: &mut egui::Ui, tool: EditorTool) {
        let sel = self.tool == tool;
        let r = crate::app::icons::button_sized(ui, crate::app::icons::tool_icon(tool), t(tool.label()), 30.0, sel);
        if r.clicked() {
            self.tool = tool;
            self.selected = None;
            self.editing_text = None;
            if tool == EditorTool::Sticker {
                self.show_stickers = true;
            }
            if tool == EditorTool::Image && self.image_path.is_none() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "gif", "bmp", "webp", "bti"]).pick_file() {
                    self.image_path = Some(p.display().to_string());
                }
            }
        }
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        use EditorTool as T;
        ui.add_space(3.0);
        ui.horizontal_wrapped(|ui| {
            for tool in [T::Select, T::Rectangle, T::Ellipse, T::Freehand, T::FreehandArrow, T::Line, T::Arrow, T::Text, T::TextOutline, T::TextBackground, T::SpeechBalloon, T::Step, T::Magnify, T::Image, T::Sticker, T::Cursor, T::SmartEraser, T::Blur, T::Pixelate, T::Highlight, T::Spotlight, T::Crop, T::CutOut] {
                self.tool_button(ui, tool);
            }
            ui.separator();
            if crate::app::icons::button(ui, crate::app::icons::Ic::Undo, t("Undo (Ctrl+Z)")).clicked() && !self.undo.is_empty() {
                self.undo();
            }
            if crate::app::icons::button(ui, crate::app::icons::Ic::Redo, t("Redo (Ctrl+Y)")).clicked() && !self.redo.is_empty() {
                self.redo();
            }
            ui.menu_button(t("Image"), |ui| {
                if ui.button(t("Rotate 90° clockwise")).clicked() {
                    self.apply_to_image(|i| image::imageops::rotate90(&i));
                    ui.close_menu();
                }
                if ui.button(t("Rotate 90° counter-clockwise")).clicked() {
                    self.apply_to_image(|i| image::imageops::rotate270(&i));
                    ui.close_menu();
                }
                if ui.button(t("Flip horizontal")).clicked() {
                    self.apply_to_image(|i| image::imageops::flip_horizontal(&i));
                    ui.close_menu();
                }
                if ui.button(t("Flip vertical")).clicked() {
                    self.apply_to_image(|i| image::imageops::flip_vertical(&i));
                    ui.close_menu();
                }
                if ui.button(t("Resize image...")).clicked() {
                    let (w, h) = self.image_size();
                    self.resize_dlg = Some((w, h, true));
                    ui.close_menu();
                }
                if ui.button(t("Canvas size...")).clicked() {
                    self.canvas_dlg = Some([0, 0, 0, 0]);
                    ui.close_menu();
                }
                if ui.button(t("Auto crop")).clicked() {
                    self.apply_to_image(auto_crop);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button(t("Beautify")).clicked() {
                    self.pending_beautify = true;
                    ui.close_menu();
                }
                ui.menu_button(t("Apply effect preset"), |ui| {
                    for p in self.effect_presets.clone() {
                        if ui.button(&p).clicked() {
                            self.pending_preset = Some(p);
                            ui.close_menu();
                        }
                    }
                });
            });
        });
        ui.add_space(3.0);
    }

    fn action_bar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (w, h) = self.image_size();
            ui.label(egui::RichText::new(format!("{w} × {h}   {:.0}%", self.zoom * 100.0)).weak());
            if render::animation_info(&self.shapes).is_some() {
                ui.label(egui::RichText::new(t("Animated: exports as a looping GIF")).color(crate::app::theme::tokens(ui.ctx()).amber.1));
            }
            if !self.status.is_empty() {
                ui.label(egui::RichText::new(&self.status).weak());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(egui::Button::new(egui::RichText::new(t("Done")).strong()).min_size(Vec2::new(90.0, 28.0))).on_hover_text(t("Continue with after capture tasks (Enter)")).clicked() {
                    self.finish(EditorAction::Done);
                }
                for (a, label) in [(EditorAction::Upload, "Upload"), (EditorAction::Pin, "Pin"), (EditorAction::Print, "Print"), (EditorAction::Copy, "Copy"), (EditorAction::SaveAs, "Save as..."), (EditorAction::Save, "Save")] {
                    if ui.button(t(label)).clicked() {
                        self.finish(a);
                    }
                }
                if ui.button(t("Cancel")).clicked() {
                    self.finish(EditorAction::Cancel);
                }
                if ui.button(t("Fit")).clicked() {
                    self.fit = true;
                }
                if ui.button("100%").clicked() {
                    self.fit = false;
                    self.zoom = 1.0;
                    self.pan = Vec2::ZERO;
                }
            });
        });
        ui.add_space(4.0);
    }

    fn color_row(ui: &mut egui::Ui, label: &str, c: &mut [u8; 4]) -> bool {
        let mut col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
        let ch = ui
            .horizontal(|ui| {
                let r = ui.color_edit_button_srgba(&mut col);
                ui.label(label);
                r.changed()
            })
            .inner;
        if ch {
            let a = col.to_srgba_unmultiplied();
            *c = a;
        }
        ch
    }

    fn properties(&mut self, ui: &mut egui::Ui) {
        // edit selected shape's style, or the current style for new shapes
        let target_idx = self.selected.or(self.editing_text);
        let mut st = target_idx.and_then(|i| self.shapes.get(i)).map(|s| s.style.clone()).unwrap_or_else(|| self.style.clone());
        let before = st.clone();
        ui.add_space(6.0);
        ui.heading(t(self.tool.label()));
        ui.add_space(4.0);
        const PALETTE: [[u8; 4]; 10] = [[242, 60, 60, 255], [255, 152, 0, 255], [255, 235, 59, 255], [76, 175, 80, 255], [33, 150, 243, 255], [156, 39, 176, 255], [255, 255, 255, 255], [158, 158, 158, 255], [33, 33, 33, 255], [0, 0, 0, 0]];
        ui.horizontal_wrapped(|ui| {
            for c in PALETTE {
                let (r, p) = ui.allocate_painter(Vec2::splat(18.0), Sense::click());
                let col = Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3].max(40));
                p.rect_filled(r.rect, 4.0, col);
                if c[3] == 0 {
                    p.line_segment([r.rect.left_bottom(), r.rect.right_top()], Stroke::new(1.5, Color32::RED));
                }
                if r.hovered() {
                    p.rect_stroke(r.rect, 4.0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Inside);
                }
                if r.clicked() {
                    st.stroke = c;
                }
                if r.secondary_clicked() {
                    st.fill = c;
                }
            }
        });
        ui.label(egui::RichText::new(t("Left click: outline, right click: fill")).small().weak());
        Self::color_row(ui, t("Outline"), &mut st.stroke);
        Self::color_row(ui, t("Fill"), &mut st.fill);
        ui.add(egui::Slider::new(&mut st.width, 0.0..=40.0).text(t("Thickness")));
        ui.add(egui::Slider::new(&mut st.corner_radius, 0.0..=60.0).text(t("Corner radius")));
        ui.checkbox(&mut st.shadow, t("Shadow"));
        ui.checkbox(&mut st.dashed, t("Dashed"));
        egui::ComboBox::from_label(t("Arrow heads")).selected_text(format!("{:?}", st.arrow_heads)).show_ui(ui, |ui| {
            for a in [ArrowHeads::End, ArrowHeads::Start, ArrowHeads::Both, ArrowHeads::None] {
                ui.selectable_value(&mut st.arrow_heads, a, format!("{a:?}"));
            }
        });
        ui.separator();
        ui.label(egui::RichText::new(t("Text")).strong());
        egui::ComboBox::from_id_salt("font_family").selected_text(st.font_family.clone()).show_ui(ui, |ui| {
            for f in render::FONT_FAMILIES {
                ui.selectable_value(&mut st.font_family, f.to_string(), *f);
            }
        });
        ui.add(egui::Slider::new(&mut st.font_size, 8.0..=160.0).text(t("Size")));
        ui.horizontal(|ui| {
            ui.toggle_value(&mut st.bold, egui::RichText::new("B").strong());
            ui.toggle_value(&mut st.italic, egui::RichText::new("I").italics());
        });
        Self::color_row(ui, t("Text color"), &mut st.text_color);
        ui.separator();
        ui.label(egui::RichText::new(t("Effects")).strong());
        ui.add(egui::Slider::new(&mut st.blur_radius, 2.0..=60.0).text(t("Blur strength")));
        ui.add(egui::Slider::new(&mut st.pixel_size, 2.0..=60.0).text(t("Pixel size")));
        ui.add(egui::Slider::new(&mut st.magnify, 1.2..=8.0).text(t("Magnify")));
        Self::color_row(ui, t("Highlight color"), &mut st.highlight);
        ui.add(egui::Slider::new(&mut st.spotlight_dim, 0.1..=0.95).text(t("Spotlight dim")));
        if self.tool == EditorTool::Step {
            ui.separator();
            ui.add(egui::DragValue::new(&mut self.step).range(1..=999).prefix(t("Next number: ")));
        }
        if st != before {
            match target_idx {
                Some(i) => {
                    if i < self.shapes.len() {
                        self.snapshot();
                        self.shapes[i].style = st.clone();
                        self.dirty = true;
                    }
                    self.style = st;
                }
                None => self.style = st,
            }
        }
        if let Some(i) = self.selected {
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(t("Front")).clicked() && i + 1 < self.shapes.len() {
                    self.snapshot();
                    let s = self.shapes.remove(i);
                    self.shapes.push(s);
                    self.selected = Some(self.shapes.len() - 1);
                    self.dirty = true;
                }
                if ui.button(t("Back")).clicked() && i > 0 {
                    self.snapshot();
                    let s = self.shapes.remove(i);
                    self.shapes.insert(0, s);
                    self.selected = Some(0);
                    self.dirty = true;
                }
                if ui.button(t("Delete")).clicked() {
                    self.delete_selected();
                }
            });
        }
    }

    fn delete_selected(&mut self) {
        if let Some(i) = self.selected.take() {
            if i < self.shapes.len() {
                self.snapshot();
                self.shapes.remove(i);
                self.editing_text = None;
                self.dirty = true;
            }
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.editing_text.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.editing_text = None;
                self.dirty = true;
            }
            return;
        }
        let (undo, redo, del, esc, enter, copy, save) = ctx.input(|i| {
            let c = i.modifiers.command;
            (
                c && i.key_pressed(egui::Key::Z),
                c && i.key_pressed(egui::Key::Y),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Escape),
                i.key_pressed(egui::Key::Enter),
                c && i.key_pressed(egui::Key::C),
                c && i.key_pressed(egui::Key::S),
            )
        });
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if del {
            self.delete_selected();
        }
        if esc {
            if self.selected.is_some() {
                self.selected = None;
            } else {
                self.finish(EditorAction::Cancel);
            }
        }
        if enter {
            self.finish(EditorAction::Done);
        }
        if copy {
            self.finish(EditorAction::Copy);
        }
        if save {
            self.finish(EditorAction::Save);
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.refresh_texture(&ctx);
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let area = resp.rect;
        let (iw, ih) = (self.base.width() as f32, self.base.height() as f32);
        if self.fit {
            self.zoom = ((area.width() - 24.0) / iw).min((area.height() - 24.0) / ih).min(1.0).max(0.02);
            self.pan = Vec2::ZERO;
        }
        // zoom with ctrl+wheel around the cursor, pan with wheel / middle drag
        if resp.hovered() {
            let (scroll, ctrl, pos) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.command, i.pointer.hover_pos()));
            if ctrl && scroll.y != 0.0 {
                let old = self.zoom;
                self.zoom = (self.zoom * (1.0 + scroll.y * 0.0015)).clamp(0.02, 16.0);
                if let Some(p) = pos {
                    let c = area.center() + self.pan;
                    let rel = p - c;
                    self.pan += rel - rel * (self.zoom / old);
                }
                self.fit = false;
            } else if scroll != Vec2::ZERO {
                self.pan += scroll;
                self.fit = false;
            }
        }
        let size = Vec2::new(iw, ih) * self.zoom;
        let img_rect = Rect::from_center_size(area.center() + self.pan, size);
        let z = self.zoom;
        let to_screen = |p: [f32; 2]| Pos2::new(img_rect.min.x + p[0] * z, img_rect.min.y + p[1] * z);
        let to_img = |p: Pos2| [(p.x - img_rect.min.x) / z, (p.y - img_rect.min.y) / z];
        record_mapping(img_rect.min, z);

        // checkerboard for transparency + image
        painter.rect_filled(img_rect, 0.0, Color32::from_gray(60));
        if let Some(tex) = &self.tex {
            painter.image(tex.id(), img_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        // animated stickers played live
        let anim: Vec<(usize, u64)> = self.shapes.iter().enumerate().filter(|(_, s)| Self::is_animated_sticker(s)).map(|(i, s)| (i, s.id)).collect();
        if !anim.is_empty() && !self.anim_tex.is_empty() || !anim.is_empty() {
            let t = self.t0.elapsed().as_millis() as u32;
            for (i, id) in anim {
                let s = self.shapes[i].clone();
                if self.excluded.contains(&id) {
                    continue;
                }
                if let ShapeKind::Sticker { path } = &s.kind {
                    if let Some(a) = render::sticker(path) {
                        let r = s.rect();
                        let disp = ((r[2] - r[0]) * z).clamp(16.0, 384.0) as u32;
                        let ar = a.aspect();
                        let frame = a.frame_at(t, disp, ((disp as f32 / ar.max(0.05)) as u32).max(1));
                        let ci = egui::ColorImage::from_rgba_unmultiplied([frame.width() as usize, frame.height() as usize], frame.as_raw());
                        let tex = self.anim_tex.entry(id).or_insert_with(|| ctx.load_texture(format!("anim-{id}"), ci.clone(), egui::TextureOptions::LINEAR));
                        tex.set(ci, egui::TextureOptions::LINEAR);
                        painter.image(tex.id(), Rect::from_two_pos(to_screen([r[0], r[1]]), to_screen([r[2], r[3]])), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                    }
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
        // dragged shapes as sprites
        for id in &self.excluded {
            if let (Some(sp), Some(s)) = (self.sprites.get(id), self.shapes.iter().find(|s| s.id == *id)) {
                let b = s.bounds();
                let origin = [b[0] - 6.0, b[1] - 6.0];
                let _ = sp.origin;
                let r = Rect::from_min_size(to_screen([origin[0].floor(), origin[1].floor()]), Vec2::new(sp.size[0], sp.size[1]) * z);
                painter.image(sp.tex.id(), r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            } else if let Some(s) = self.shapes.iter().find(|s| s.id == *id) {
                let b = s.rect();
                painter.rect_stroke(Rect::from_two_pos(to_screen([b[0], b[1]]), to_screen([b[2], b[3]])), 0.0, Stroke::new(1.5, Color32::YELLOW), egui::StrokeKind::Inside);
            }
        }

        let pointer = ui.input(|i| i.pointer.interact_pos());
        let ptr_img = pointer.map(to_img);

        // ---------------- interaction
        if resp.drag_started_by(egui::PointerButton::Middle) || (resp.drag_started_by(egui::PointerButton::Primary) && ui.input(|i| i.key_down(egui::Key::Space))) {
            if let Some(p) = pointer {
                self.drag = Some(Drag::Pan { last: p });
            }
        } else if resp.drag_started_by(egui::PointerButton::Primary) {
            if let Some(p) = ptr_img {
                self.begin_drag(&ctx, p);
            }
        }
        if resp.clicked() {
            if let Some(p) = ptr_img {
                self.click(p);
            }
        }
        if resp.double_clicked() {
            if let Some(p) = ptr_img {
                if let Some(i) = self.shapes.iter().rposition(|s| s.kind.text().is_some() && s.hit(p[0], p[1], 4.0 / z)) {
                    self.editing_text = Some(i);
                    self.selected = Some(i);
                    self.dirty = true;
                }
            }
        }
        if resp.dragged() {
            if let Some(p) = pointer {
                self.update_drag(p, to_img(p));
            }
        }
        if resp.drag_stopped() {
            self.end_drag(&ctx);
        }

        // ---------------- overlays: creation preview, selection, handles
        if let Some(Drag::Create { start }) = &self.drag {
            if let Some(p) = ptr_img {
                let r = Rect::from_two_pos(to_screen(*start), to_screen(p));
                let col = Color32::from_rgba_unmultiplied(self.style.stroke[0], self.style.stroke[1], self.style.stroke[2], 255);
                match self.tool {
                    EditorTool::Ellipse | EditorTool::Spotlight => {
                        painter.add(egui::Shape::closed_line(ellipse_points(r), Stroke::new((self.style.width * z).max(1.0), col)));
                    }
                    EditorTool::Line | EditorTool::Arrow => {
                        painter.line_segment([to_screen(*start), to_screen(p)], Stroke::new((self.style.width * z).max(1.0), col));
                    }
                    _ => {
                        painter.rect_stroke(r, 0.0, Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Inside);
                        painter.rect_stroke(r.expand(1.0), 0.0, Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Inside);
                    }
                }
            }
        }
        if let Some(Drag::Region { start, cur, tool }) = &self.drag {
            let r = Rect::from_two_pos(to_screen(*start), to_screen(*cur));
            let col = if *tool == EditorTool::Crop { Color32::from_rgb(64, 156, 255) } else { Color32::from_rgb(255, 80, 80) };
            painter.rect_filled(r, 0.0, col.gamma_multiply(0.15));
            painter.rect_stroke(r, 0.0, Stroke::new(1.5, col), egui::StrokeKind::Inside);
        }
        // freehand in progress
        if matches!(self.drag, Some(Drag::Create { .. })) && matches!(self.tool, EditorTool::Freehand | EditorTool::FreehandArrow) {
            if let Some(s) = self.shapes.last() {
                let pts: Vec<Pos2> = s.points.iter().map(|p| to_screen(*p)).collect();
                let c = s.style.stroke;
                painter.add(egui::Shape::line(pts, Stroke::new((s.style.width * z).max(1.0), Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]))));
            }
        }
        if let Some(i) = self.selected {
            if let Some(s) = self.shapes.get(i) {
                let b = s.bounds();
                let r = Rect::from_two_pos(to_screen([b[0], b[1]]), to_screen([b[2], b[3]]));
                painter.rect_stroke(r.expand(3.0), 2.0, Stroke::new(1.0, Color32::from_rgb(64, 156, 255)), egui::StrokeKind::Outside);
                if !s.kind.is_freehand() {
                    for p in &s.points {
                        let sp = to_screen(*p);
                        painter.circle_filled(sp, 5.0, Color32::WHITE);
                        painter.circle_stroke(sp, 5.0, Stroke::new(1.5, Color32::from_rgb(64, 156, 255)));
                    }
                }
            }
        }
        // text editing overlay
        if let Some(i) = self.editing_text {
            if i < self.shapes.len() {
                let r = self.shapes[i].rect();
                let rect = Rect::from_two_pos(to_screen([r[0], r[1]]), to_screen([r[2], r[3]])).expand(2.0);
                let mut text = self.shapes[i].kind.text().unwrap_or_default().to_string();
                let mut changed = false;
                egui::Area::new(egui::Id::new(("textedit", self.id))).fixed_pos(Pos2::new(rect.min.x, rect.max.y + 4.0)).order(egui::Order::Foreground).show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        let r = ui.add(egui::TextEdit::multiline(&mut text).desired_width(rect.width().max(220.0)).desired_rows(2).hint_text(t("Type text...")));
                        r.request_focus();
                        changed = r.changed();
                        ui.label(egui::RichText::new(t("Esc or click outside to finish")).small().weak());
                    });
                });
                if changed {
                    if let Some(tm) = self.shapes[i].kind.text_mut() {
                        *tm = text.clone();
                    }
                    // grow the box to fit the text
                    let st = self.shapes[i].style.clone();
                    let (tw, th) = render::measure(&st, &text, 0.0);
                    let pad = (st.font_size * 0.25).max(4.0) * 2.0;
                    let r = self.shapes[i].rect();
                    if !matches!(self.shapes[i].kind, ShapeKind::SpeechBalloon { .. }) && r[2] - r[0] < tw + pad {
                        self.shapes[i].points[1] = [r[0] + tw + pad + 2.0, r[3].max(r[1] + th + pad)];
                        self.shapes[i].points[0] = [r[0], r[1]];
                    }
                    self.dirty = true;
                }
            }
        }
        // cursor hint: crosshair for drawing tools
        if resp.hovered() && self.tool != EditorTool::Select {
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        }
    }

    fn new_shape_kind(&mut self, p: [f32; 2]) -> Option<ShapeKind> {
        use EditorTool as T;
        Some(match self.tool {
            T::Rectangle => ShapeKind::Rectangle,
            T::Ellipse => ShapeKind::Ellipse,
            T::Freehand => ShapeKind::Freehand,
            T::FreehandArrow => ShapeKind::FreehandArrow,
            T::Line => ShapeKind::Line,
            T::Arrow => ShapeKind::Arrow,
            T::Text => ShapeKind::Text { text: String::new() },
            T::TextOutline => ShapeKind::TextOutline { text: String::new() },
            T::TextBackground => ShapeKind::TextBackground { text: String::new() },
            T::SpeechBalloon => ShapeKind::SpeechBalloon { text: String::new() },
            T::Magnify => ShapeKind::Magnify,
            T::Image => ShapeKind::Image { path: self.image_path.clone()? },
            T::Sticker => ShapeKind::Sticker { path: self.sticker_path.clone()? },
            T::SmartEraser => {
                let (x, y) = (p[0].clamp(0.0, self.base.width() as f32 - 1.0) as u32, p[1].clamp(0.0, self.base.height() as f32 - 1.0) as u32);
                ShapeKind::SmartEraser { color: self.base.get_pixel(x, y).0 }
            }
            T::Blur => ShapeKind::Blur,
            T::Pixelate => ShapeKind::Pixelate,
            T::Highlight => ShapeKind::Highlight,
            T::Spotlight => ShapeKind::Spotlight,
            _ => return None,
        })
    }

    fn click(&mut self, p: [f32; 2]) {
        use EditorTool as T;
        if self.editing_text.is_some() {
            self.editing_text = None;
            self.dirty = true;
            return;
        }
        match self.tool {
            T::Select => {
                self.selected = self.shapes.iter().rposition(|s| s.hit(p[0], p[1], 6.0 / self.zoom));
            }
            T::Step => {
                self.snapshot();
                self.shapes.push(Shape::new(ShapeKind::Step { number: self.step }, vec![p], self.style.clone()));
                self.step += 1;
                self.dirty = true;
            }
            T::Cursor => {
                self.snapshot();
                self.shapes.push(Shape::new(ShapeKind::Cursor, vec![p], self.style.clone()));
                self.dirty = true;
            }
            T::Text | T::TextOutline | T::TextBackground | T::SpeechBalloon => {
                // click on existing text edits it, else creates a new box
                if let Some(i) = self.shapes.iter().rposition(|s| s.kind.text().is_some() && s.hit(p[0], p[1], 4.0)) {
                    self.editing_text = Some(i);
                    self.selected = Some(i);
                } else if let Some(kind) = self.new_shape_kind(p) {
                    self.snapshot();
                    let fs = self.style.font_size;
                    let mut pts = vec![p, [p[0] + fs * 6.0, p[1] + fs * 1.6]];
                    if matches!(kind, ShapeKind::SpeechBalloon { .. }) {
                        pts[1] = [p[0] + fs * 7.0, p[1] + fs * 2.8];
                        pts.push([p[0] + fs * 1.5, p[1] + fs * 4.4]);
                    }
                    self.shapes.push(Shape::new(kind, pts, self.style.clone()));
                    self.editing_text = Some(self.shapes.len() - 1);
                    self.selected = Some(self.shapes.len() - 1);
                }
                self.dirty = true;
            }
            T::Sticker | T::Image => {
                if let Some(kind) = self.new_shape_kind(p) {
                    let ar = match &kind {
                        ShapeKind::Sticker { path } | ShapeKind::Image { path } => render::sticker(path).map(|a| a.aspect()).unwrap_or(1.0),
                        _ => 1.0,
                    };
                    let w = if matches!(kind, ShapeKind::Image { .. }) {
                        render::sticker(self.image_path.as_deref().unwrap_or("")).and_then(|a| match a {
                            crate::stickers::StickerAnim::Static(i) => Some(i.width() as f32),
                            _ => None,
                        })
                        .unwrap_or(256.0)
                        .min(self.base.width() as f32 * 0.8)
                    } else {
                        (self.base.width().min(self.base.height()) as f32 * 0.22).clamp(96.0, 320.0)
                    };
                    self.snapshot();
                    let h = w / ar.max(0.05);
                    self.shapes.push(Shape::new(kind, vec![[p[0] - w / 2.0, p[1] - h / 2.0], [p[0] + w / 2.0, p[1] + h / 2.0]], self.style.clone()));
                    self.selected = Some(self.shapes.len() - 1);
                    self.dirty = true;
                } else if self.tool == T::Sticker {
                    self.show_stickers = true;
                }
            }
            _ => {
                self.selected = None;
            }
        }
    }

    fn begin_drag(&mut self, ctx: &egui::Context, p: [f32; 2]) {
        use EditorTool as T;
        self.editing_text = None;
        // handles of the selected shape take priority
        if let Some(i) = self.selected {
            if let Some(s) = self.shapes.get(i) {
                if !s.kind.is_freehand() {
                    let tol = 8.0 / self.zoom;
                    if let Some(pi) = s.points.iter().position(|q| (q[0] - p[0]).abs() < tol && (q[1] - p[1]).abs() < tol) {
                        self.snapshot();
                        self.drag = Some(Drag::Handle { idx: i, point: pi });
                        return;
                    }
                }
            }
        }
        // move existing shape when in select mode (or dragging a selected shape)
        let hit = self.shapes.iter().rposition(|s| s.hit(p[0], p[1], 5.0 / self.zoom));
        if self.tool == T::Select || (hit.is_some() && hit == self.selected) {
            if let Some(i) = hit {
                self.snapshot();
                self.selected = Some(i);
                self.excluded = vec![self.shapes[i].id];
                self.make_sprite(ctx, i);
                self.dirty = true;
                self.drag = Some(Drag::Move { idx: i, last: p, moved: false });
            } else {
                self.selected = None;
            }
            return;
        }
        match self.tool {
            T::Crop | T::CutOut => self.drag = Some(Drag::Region { start: p, cur: p, tool: self.tool }),
            T::Step | T::Cursor => {}
            T::Freehand | T::FreehandArrow => {
                if let Some(kind) = self.new_shape_kind(p) {
                    self.snapshot();
                    self.shapes.push(Shape::new(kind, vec![p], self.style.clone()));
                    self.excluded = vec![self.shapes.last().map(|s| s.id).unwrap_or(0)];
                    self.drag = Some(Drag::Create { start: p });
                }
            }
            _ => self.drag = Some(Drag::Create { start: p }),
        }
    }

    fn update_drag(&mut self, screen: Pos2, p: [f32; 2]) {
        match &mut self.drag {
            Some(Drag::Pan { last }) => {
                self.pan += screen - *last;
                *last = screen;
                self.fit = false;
            }
            Some(Drag::Move { idx, last, moved }) => {
                let (dx, dy) = (p[0] - last[0], p[1] - last[1]);
                if let Some(s) = self.shapes.get_mut(*idx) {
                    s.translate(dx, dy);
                }
                *last = p;
                *moved = true;
            }
            Some(Drag::Handle { idx, point }) => {
                if let Some(s) = self.shapes.get_mut(*idx) {
                    if let Some(q) = s.points.get_mut(*point) {
                        *q = p;
                    }
                }
                self.dirty = true;
            }
            Some(Drag::Region { cur, .. }) => *cur = p,
            Some(Drag::Create { .. }) => {
                if matches!(self.tool, EditorTool::Freehand | EditorTool::FreehandArrow) {
                    if let Some(s) = self.shapes.last_mut() {
                        let l = *s.points.last().unwrap_or(&p);
                        if (l[0] - p[0]).abs() + (l[1] - p[1]).abs() > 1.5 / self.zoom {
                            s.points.push(p);
                        }
                    }
                }
            }
            None => {}
        }
    }

    fn end_drag(&mut self, ctx: &egui::Context) {
        let ptr = ctx.input(|i| i.pointer.interact_pos());
        let drag = self.drag.take();
        match drag {
            Some(Drag::Move { moved, .. }) => {
                if !moved {
                    self.undo.pop();
                }
                self.excluded.clear();
                self.sprites.clear();
                self.dirty = true;
            }
            Some(Drag::Handle { .. }) => self.dirty = true,
            Some(Drag::Region { start, cur, tool }) => {
                let r = [start[0].min(cur[0]), start[1].min(cur[1]), start[0].max(cur[0]), start[1].max(cur[1])];
                if r[2] - r[0] >= 2.0 && r[3] - r[1] >= 2.0 {
                    if tool == EditorTool::Crop {
                        self.apply_to_image(|img| {
                            let (w, h) = (img.width() as f32, img.height() as f32);
                            let (l, t) = (r[0].clamp(0.0, w - 1.0) as u32, r[1].clamp(0.0, h - 1.0) as u32);
                            let (rr, b) = (r[2].clamp(1.0, w) as u32, r[3].clamp(1.0, h) as u32);
                            image::imageops::crop_imm(&img, l, t, (rr - l).max(1), (b - t).max(1)).to_image()
                        });
                    } else {
                        self.apply_to_image(|img| cut_out(img, r));
                    }
                }
            }
            Some(Drag::Create { start }) => {
                self.excluded.clear();
                let end = ptr.map(|_| self.last_img_pos(ctx)).unwrap_or(start);
                if matches!(self.tool, EditorTool::Freehand | EditorTool::FreehandArrow) {
                    self.dirty = true;
                    return;
                }
                let (dx, dy) = ((end[0] - start[0]).abs(), (end[1] - start[1]).abs());
                if dx < 3.0 && dy < 3.0 {
                    // treat as click
                    self.click(start);
                    return;
                }
                if let Some(kind) = self.new_shape_kind(start) {
                    self.snapshot();
                    let is_text = kind.text().is_some();
                    let mut pts = vec![start, end];
                    if matches!(kind, ShapeKind::SpeechBalloon { .. }) {
                        pts.push([start[0] + (end[0] - start[0]) * 0.2, end[1] + (end[1] - start[1]).abs() * 0.6 + 20.0]);
                    }
                    if let ShapeKind::Sticker { path } = &kind {
                        // keep aspect ratio
                        let ar = render::sticker(path).map(|a| a.aspect()).unwrap_or(1.0);
                        let w = (end[0] - start[0]).abs().max((end[1] - start[1]).abs() * ar);
                        pts = vec![start, [start[0] + w * (end[0] - start[0]).signum(), start[1] + w / ar * (end[1] - start[1]).signum()]];
                    }
                    self.shapes.push(Shape::new(kind, pts, self.style.clone()));
                    if is_text {
                        self.editing_text = Some(self.shapes.len() - 1);
                    }
                    self.selected = Some(self.shapes.len() - 1);
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn last_img_pos(&self, ctx: &egui::Context) -> [f32; 2] {
        // recomputed from the latest pointer and current view (same math as canvas())
        let p = ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default();
        let area = ctx.available_rect();
        let _ = area;
        LAST_MAP.with(|m| {
            let (min, z) = *m.borrow();
            [(p.x - min.x) / z, (p.y - min.y) / z]
        })
    }

    fn sticker_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_stickers;
        if self.packs.is_none() {
            self.packs = Some(crate::stickers::installed_packs());
        }
        let packs = self.packs.clone().unwrap_or_default();
        egui::Window::new(t("Stickers")).open(&mut open).default_size([420.0, 460.0]).show(ctx, |ui| {
            if packs.is_empty() {
                ui.label(t("No sticker packs installed. Install packs in Settings > Stickers."));
                return;
            }
            ui.horizontal_wrapped(|ui| {
                for (i, p) in packs.iter().enumerate() {
                    if ui.selectable_label(self.pack_sel == i, &p.manifest.name).clicked() {
                        self.pack_sel = i;
                    }
                }
            });
            ui.separator();
            let Some(pack) = packs.get(self.pack_sel.min(packs.len() - 1)) else { return };
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (path, entry) in pack.files() {
                        let key = path.display().to_string();
                        let tex = self.sticker_thumbs.entry(key.clone()).or_insert_with(|| {
                            crate::stickers::load_sticker(&path).ok().map(|a| {
                                let f = a.frame_at(0, 72, ((72.0 / a.aspect().max(0.05)) as u32).max(1));
                                ctx.load_texture(format!("st-{key}"), egui::ColorImage::from_rgba_unmultiplied([f.width() as usize, f.height() as usize], f.as_raw()), egui::TextureOptions::LINEAR)
                            })
                        });
                        let resp = match tex {
                            Some(t) => ui.add(egui::ImageButton::new((t.id(), Vec2::splat(64.0))).selected(self.sticker_path.as_deref() == Some(&key))),
                            None => ui.button(if entry.emoji.is_empty() { "?" } else { &entry.emoji }),
                        };
                        if resp.clicked() {
                            self.sticker_path = Some(key.clone());
                            self.tool = EditorTool::Sticker;
                        }
                    }
                });
            });
            ui.label(egui::RichText::new(t("Pick a sticker, then click or drag on the image. Animated stickers export as GIF.")).small().weak());
        });
        self.show_stickers = open;
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some((mut w, mut h, mut keep)) = self.resize_dlg {
            let mut open = true;
            let mut apply = false;
            let (ow, oh) = self.image_size();
            egui::Window::new(t("Resize image")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.checkbox(&mut keep, t("Keep aspect ratio"));
                let rw = ui.add(egui::DragValue::new(&mut w).range(1..=30000).prefix("W: "));
                if rw.changed() && keep {
                    h = (w as f32 * oh as f32 / ow as f32).round().max(1.0) as u32;
                }
                let rh = ui.add(egui::DragValue::new(&mut h).range(1..=30000).prefix("H: "));
                if rh.changed() && keep {
                    w = (h as f32 * ow as f32 / oh as f32).round().max(1.0) as u32;
                }
                apply = ui.button(t("Apply")).clicked();
            });
            self.resize_dlg = if open && !apply { Some((w, h, keep)) } else { None };
            if apply {
                self.apply_to_image(|i| image::imageops::resize(&i, w, h, image::imageops::FilterType::Lanczos3));
            }
        }
        if let Some(mut m) = self.canvas_dlg {
            let mut open = true;
            let mut apply = false;
            egui::Window::new(t("Canvas size")).open(&mut open).collapsible(false).show(ctx, |ui| {
                ui.label(t("Add (or remove with negative values) pixels on each side:"));
                for (i, l) in ["Left", "Top", "Right", "Bottom"].iter().enumerate() {
                    ui.add(egui::DragValue::new(&mut m[i]).range(-5000..=5000).prefix(format!("{}: ", t(l))));
                }
                apply = ui.button(t("Apply")).clicked();
            });
            self.canvas_dlg = if open && !apply { Some(m) } else { None };
            if apply {
                self.apply_to_image(|i| {
                    let nw = (i.width() as i32 + m[0] + m[2]).max(1) as u32;
                    let nh = (i.height() as i32 + m[1] + m[3]).max(1) as u32;
                    let mut out = RgbaImage::new(nw, nh);
                    image::imageops::overlay(&mut out, &i, m[0] as i64, m[1] as i64);
                    out
                });
            }
        }
    }
}

thread_local! {
    static LAST_MAP: std::cell::RefCell<(Pos2, f32)> = const { std::cell::RefCell::new((Pos2::ZERO, 1.0)) };
}

/// Records the current image->screen mapping (used when the drag ends).
pub fn record_mapping(min: Pos2, zoom: f32) {
    LAST_MAP.with(|m| *m.borrow_mut() = (min, zoom));
}

fn ellipse_points(r: Rect) -> Vec<Pos2> {
    (0..48)
        .map(|i| {
            let a = i as f32 / 48.0 * std::f32::consts::TAU;
            Pos2::new(r.center().x + a.cos() * r.width() / 2.0, r.center().y + a.sin() * r.height() / 2.0)
        })
        .collect()
}

/// Removes rows or columns: a strip wider than tall removes rows, otherwise columns.
fn cut_out(img: RgbaImage, r: [f32; 4]) -> RgbaImage {
    let (w, h) = (img.width(), img.height());
    let horizontal = (r[2] - r[0]) >= (r[3] - r[1]);
    if horizontal {
        let (t, b) = (r[1].clamp(0.0, h as f32) as u32, r[3].clamp(0.0, h as f32) as u32);
        if b <= t || b - t >= h {
            return img;
        }
        let mut out = RgbaImage::new(w, h - (b - t));
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&img, 0, 0, w, t).to_image(), 0, 0);
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&img, 0, b, w, h - b).to_image(), 0, t as i64);
        out
    } else {
        let (l, rr) = (r[0].clamp(0.0, w as f32) as u32, r[2].clamp(0.0, w as f32) as u32);
        if rr <= l || rr - l >= w {
            return img;
        }
        let mut out = RgbaImage::new(w - (rr - l), h);
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&img, 0, 0, l, h).to_image(), 0, 0);
        image::imageops::replace(&mut out, &image::imageops::crop_imm(&img, rr, 0, w - rr, h).to_image(), l as i64, 0);
        out
    }
}

/// Trims uniform borders (same colour as the top-left pixel).
pub fn auto_crop(img: RgbaImage) -> RgbaImage {
    let (w, h) = (img.width(), img.height());
    if w < 3 || h < 3 {
        return img;
    }
    let bg = *img.get_pixel(0, 0);
    let same = |p: &image::Rgba<u8>| p.0.iter().zip(bg.0.iter()).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 8);
    let row_empty = |y: u32| (0..w).all(|x| same(img.get_pixel(x, y)));
    let col_empty = |x: u32| (0..h).all(|y| same(img.get_pixel(x, y)));
    let mut t = 0;
    while t < h - 1 && row_empty(t) {
        t += 1;
    }
    let mut b = h - 1;
    while b > t && row_empty(b) {
        b -= 1;
    }
    let mut l = 0;
    while l < w - 1 && col_empty(l) {
        l += 1;
    }
    let mut r = w - 1;
    while r > l && col_empty(r) {
        r -= 1;
    }
    image::imageops::crop_imm(&img, l, t, r - l + 1, b - t + 1).to_image()
}
