//! Secondary windows: pins, toasts, dialogs, tool windows, viewers, recording bar.

use super::{overlay, tasks, App, Cmd, Toast, UiRequest};
use crate::config::{AfterCaptureTask, Config, FileExistAction, ToastClickAction};
use crate::i18n::{t, tf};
use crate::platform::{self, Rect};
use egui::{Color32, Vec2, ViewportBuilder, ViewportId};
use image::RgbaImage;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tex_from(ctx: &egui::Context, name: &str, img: &RgbaImage) -> egui::TextureHandle {
    let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)
}

fn primary_scale() -> f32 {
    platform::monitors().iter().find(|m| m.primary).map(|m| m.scale).unwrap_or(1.0)
}

fn dialog_builder(title: &str, w: f32, h: f32) -> ViewportBuilder {
    ViewportBuilder::default().with_title(title).with_inner_size([w, h]).with_always_on_top().with_resizable(true).with_icon(super::theme::icon_data())
}

// ------------------------------------------------------------------ pins

pub struct Pin {
    id: u64,
    img: Arc<RgbaImage>,
    tex: Option<egui::TextureHandle>,
    zoom: f32,
    opacity: f32,
    applied_opacity: f32,
    title: String,
    pos: [f32; 2],
    close: bool,
    resized: bool,
}

impl Pin {
    fn new(img: RgbaImage, opacity: f32) -> Self {
        let (cx, cy) = platform::cursor_pos();
        let s = primary_scale();
        let mon = platform::monitor_at(cx, cy).map(|m| m.work).unwrap_or(Rect::new(0, 0, 1920, 1080));
        let (w, h) = (img.width() as i32, img.height() as i32);
        let x = (cx - w / 2).clamp(mon.x, (mon.right() - w).max(mon.x));
        let y = (cy - h / 2).clamp(mon.y, (mon.bottom() - h).max(mon.y));
        let id = rand::random::<u64>();
        // large images start scaled down to fit the monitor
        let fit = (mon.w as f32 * 0.8 / w as f32).min(mon.h as f32 * 0.8 / h as f32).min(1.0);
        Pin { id, img: Arc::new(img), tex: None, zoom: fit, opacity, applied_opacity: 1.0, title: format!("BTShareX Pin {id}"), pos: [x as f32 / s, y as f32 / s], close: false, resized: false }
    }
}

// ------------------------------------------------------------------ toasts

pub struct ToastWin {
    id: u64,
    data: Toast,
    tex: Option<egui::TextureHandle>,
    created: Instant,
    hovered_until: Instant,
    duration: f32,
    title: String,
    placement: Option<(isize, u8)>,
}

// ------------------------------------------------------------------ text / input / dialogs

pub struct TextWin {
    pub id: u64,
    pub title: String,
    pub text: String,
    pub ocr: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    UploadText,
    UploadUrl,
    ShortenUrl,
}

pub struct InputWin {
    kind: InputKind,
    text: String,
}

impl InputWin {
    pub fn new(kind: InputKind) -> Self {
        let text = if kind != InputKind::UploadText { arboard::Clipboard::new().and_then(|mut c| c.get_text()).ok().filter(|s| s.starts_with("http")).unwrap_or_default() } else { String::new() };
        InputWin { kind, text }
    }
}

pub enum DialogState {
    AfterCapture { tex: Option<egui::TextureHandle>, thumb: RgbaImage, tasks: Vec<AfterCaptureTask>, reply: crossbeam_channel::Sender<Option<Vec<AfterCaptureTask>>> },
    QuickTask { reply: crossbeam_channel::Sender<Option<crate::config::QuickTask>> },
    BeforeUpload { name: String, kind: crate::upload::DestKind, current: String, reply: crossbeam_channel::Sender<Option<String>> },
    FileExists { path: PathBuf, new_name: String, reply: crossbeam_channel::Sender<Option<PathBuf>> },
    AfterUpload { result: crate::upload::UploadResult, file: Option<PathBuf>, qr: Option<egui::TextureHandle> },
}

pub struct Dialog {
    id: u64,
    state: Option<DialogState>,
    opened: Instant,
}

impl Dialog {
    pub fn new(_ctx: &egui::Context, req: UiRequest) -> Self {
        let state = match req {
            UiRequest::AfterCapture { thumb, tasks, reply } => DialogState::AfterCapture { tex: None, thumb, tasks, reply },
            UiRequest::QuickTask { reply } => DialogState::QuickTask { reply },
            UiRequest::BeforeUpload { name, kind, current, reply } => DialogState::BeforeUpload { name, kind, current, reply },
            UiRequest::FileExists { path, reply } => {
                let new_name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                DialogState::FileExists { path, new_name, reply }
            }
            UiRequest::AfterUpload { result, file } => DialogState::AfterUpload { result, file, qr: None },
            _ => DialogState::QuickTask { reply: crossbeam_channel::bounded(1).0 },
        };
        Dialog { id: rand::random(), state: Some(state), opened: Instant::now() }
    }
}

// ------------------------------------------------------------------ tool windows

pub enum ToolKind {
    Hash(Box<crate::tools::hash::HashCheckTool>),
    Indexer(Box<crate::tools::indexer::IndexerTool>),
    Metadata(Box<crate::tools::metadata::MetadataTool>),
    Combiner(Box<crate::tools::imagetools::CombinerTool>),
    Splitter(Box<crate::tools::imagetools::SplitterTool>),
    Thumbnailer(Box<crate::tools::imagetools::ThumbnailerTool>),
    Converter(Box<crate::tools::imagetools::ConverterTool>),
    Qr(Box<crate::tools::qr::QrTool>),
    Ai(Box<crate::tools::ai::AiTool>),
    VideoThumbnailer(Box<crate::tools::video::VideoThumbnailerTool>),
    VideoConverter(Box<crate::tools::video::VideoConverterTool>),
    ColorPicker(Box<ColorPickerTool>),
    Effects(Box<ImageWorkTool>),
    Beautifier(Box<ImageWorkTool>),
    Clipboard(Box<ClipboardTool>),
    Borderless(Box<BorderlessTool>),
    Inspect(Box<InspectTool>),
    Player(Box<PlayerTool>),
}

impl ToolKind {
    fn title(&self) -> &'static str {
        match self {
            ToolKind::Hash(_) => "Hash checker",
            ToolKind::Indexer(_) => "Directory indexer",
            ToolKind::Metadata(_) => "Metadata viewer",
            ToolKind::Combiner(_) => "Image combiner",
            ToolKind::Splitter(_) => "Image splitter",
            ToolKind::Thumbnailer(_) => "Image thumbnailer",
            ToolKind::Converter(_) => "Image converter / optimizer",
            ToolKind::Qr(_) => "QR code",
            ToolKind::Ai(_) => "Analyze image (AI)",
            ToolKind::VideoThumbnailer(_) => "Video thumbnailer",
            ToolKind::VideoConverter(_) => "Video converter",
            ToolKind::ColorPicker(_) => "Color picker",
            ToolKind::Effects(_) => "Image effects",
            ToolKind::Beautifier(_) => "Image beautifier",
            ToolKind::Clipboard(_) => "Clipboard viewer",
            ToolKind::Borderless(_) => "Borderless window",
            ToolKind::Inspect(_) => "Inspect window",
            ToolKind::Player(_) => "BTV player / exporter",
        }
    }
    fn size(&self) -> [f32; 2] {
        match self {
            ToolKind::Effects(_) | ToolKind::Beautifier(_) | ToolKind::Player(_) => [980.0, 680.0],
            ToolKind::Combiner(_) | ToolKind::Ai(_) | ToolKind::VideoThumbnailer(_) => [720.0, 620.0],
            ToolKind::ColorPicker(_) | ToolKind::Inspect(_) => [460.0, 560.0],
            _ => [640.0, 540.0],
        }
    }
    fn same_kind(&self, o: &ToolKind) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(o)
    }
}

pub struct ToolWin {
    id: u64,
    kind: ToolKind,
}

// ---- color picker

#[derive(Default)]
pub struct ColorPickerTool {
    color: [u8; 4],
    init: bool,
}

// ---- effects / beautifier

#[derive(Default)]
pub struct ImageWorkTool {
    src: Option<(PathBuf, RgbaImage)>,
    preview_src: Option<RgbaImage>,
    tex: Option<egui::TextureHandle>,
    dirty: bool,
    selected: usize,
    status: String,
}

impl ImageWorkTool {
    fn load(&mut self, p: PathBuf) {
        match crate::codec::load_image(&p) {
            Ok(img) => {
                self.preview_src = Some(tasks::make_thumb(&img, 900));
                self.src = Some((p, img));
                self.dirty = true;
            }
            Err(e) => self.status = e,
        }
    }
}

// ---- clipboard viewer

#[derive(Default)]
pub struct ClipboardTool {
    text: Option<String>,
    image: Option<RgbaImage>,
    files: Vec<PathBuf>,
    tex: Option<egui::TextureHandle>,
    loaded: bool,
}

// ---- borderless

#[derive(Default)]
pub struct BorderlessTool {
    list: Vec<platform::WinInfo>,
    filter: String,
}

// ---- inspect

#[derive(Default)]
pub struct InspectTool {
    frozen: bool,
    info: String,
}

// ---- BTV player

#[derive(Default)]
pub struct PlayerTool {
    reader: Option<crate::codec::btv::Reader>,
    path: Option<PathBuf>,
    frame: usize,
    playing: bool,
    t_start: Option<(Instant, u64)>,
    tex: Option<egui::TextureHandle>,
    shown: Option<usize>,
    export: Option<Arc<parking_lot::Mutex<(f32, String)>>>,
    error: String,
}

// ------------------------------------------------------------------ monitor test / scrolling

#[derive(Default)]
pub struct MonitorTest {
    pub tearing: bool,
    pub pattern: usize,
    pub placed: bool,
    pub start: Option<Instant>,
}

pub struct ScrollingCapture {
    rect: Rect,
    state: Arc<parking_lot::Mutex<ScrollState>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    tex: Option<egui::TextureHandle>,
    shown_h: u32,
}

#[derive(Default)]
struct ScrollState {
    result: Option<RgbaImage>,
    frames: u32,
    done: bool,
    message: String,
}

impl ScrollingCapture {
    pub fn new(rect: Rect, cfg: &Config) -> Self {
        let state = Arc::new(parking_lot::Mutex::new(ScrollState::default()));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let c = cfg.capture.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(c.scrolling_start_delay_ms as u64));
            platform::set_cursor_pos(rect.x + rect.w / 2, rect.y + rect.h / 2);
            let mut prev = match crate::capture::capture_rect(rect, false) {
                Ok(i) => i,
                Err(e) => {
                    let mut s = st.lock();
                    s.message = e;
                    s.done = true;
                    return;
                }
            };
            let mut result = prev.clone();
            st.lock().result = Some(result.clone());
            for i in 0..c.scrolling_max_scrolls.max(1) {
                if sp.load(Ordering::Relaxed) {
                    break;
                }
                platform::send_wheel(-c.scrolling_scroll_amount.max(1));
                std::thread::sleep(Duration::from_millis(c.scrolling_scroll_delay_ms.max(50) as u64));
                let Ok(cur) = crate::capture::capture_rect(rect, false) else { break };
                if cur.as_raw() == prev.as_raw() {
                    st.lock().message = t("Reached the end of the page").into();
                    break;
                }
                match find_scroll_offset(&prev, &cur) {
                    Some(d) if d > 0 => {
                        let add = image::imageops::crop_imm(&cur, 0, cur.height() - d, cur.width(), d).to_image();
                        let mut grown = RgbaImage::new(result.width(), result.height() + d);
                        image::imageops::replace(&mut grown, &result, 0, 0);
                        image::imageops::replace(&mut grown, &add, 0, result.height() as i64);
                        result = grown;
                    }
                    _ => {
                        st.lock().message = t("Could not match the scrolled content; stopping").into();
                        break;
                    }
                }
                prev = cur;
                let mut s = st.lock();
                s.frames = i + 1;
                s.result = Some(result.clone());
            }
            st.lock().done = true;
        });
        ScrollingCapture { rect, state, stop, tex: None, shown_h: 0 }
    }
}

/// Finds how many new rows appeared at the bottom of `cur` compared to `prev`.
fn find_scroll_offset(prev: &RgbaImage, cur: &RgbaImage) -> Option<u32> {
    let h = prev.height() as usize;
    let w = prev.width() as usize;
    let hash = |img: &RgbaImage| -> Vec<u64> {
        img.as_raw()
            .chunks(w * 4)
            .map(|row| {
                // ignore the right-most 24 px (scroll bars move)
                let n = row.len().saturating_sub(24 * 4).max(4);
                let mut hsh = 0xcbf29ce484222325u64;
                for b in &row[..n] {
                    hsh = (hsh ^ *b as u64).wrapping_mul(0x100000001b3);
                }
                hsh
            })
            .collect()
    };
    let (a, b) = (hash(prev), hash(cur));
    let mut best: Option<(u32, f32)> = None;
    for d in 1..h.saturating_sub(8) {
        let overlap = h - d;
        if overlap < 16 {
            break;
        }
        let matches = (0..overlap).step_by(2).filter(|&i| a[i + d] == b[i]).count();
        let score = matches as f32 / (overlap / 2).max(1) as f32;
        if score > 0.92 && best.map(|(_, s)| score > s + 0.02).unwrap_or(true) {
            best = Some((d as u32, score));
            if score > 0.995 {
                break;
            }
        }
    }
    best.map(|b| b.0)
}

// ------------------------------------------------------------------ Windows container

#[derive(Default)]
pub struct Windows {
    pub pins: Vec<Pin>,
    pub toasts: Vec<ToastWin>,
    pub texts: Vec<TextWin>,
    pub tools: Vec<ToolWin>,
    pub dialogs: Vec<Dialog>,
    pub input: Option<InputWin>,
    pub drop_window: bool,
    pub viewers: Vec<(u64, PathBuf, Option<egui::TextureHandle>, f32)>,
    pub monitor_test: Option<MonitorTest>,
    pub scrolling: Option<ScrollingCapture>,
}

impl Windows {
    pub fn add_toast(&mut self, cfg: &Config, t: Toast) {
        if !cfg.general.show_toast || (cfg.general.disable_toast_in_fullscreen && platform::foreground_is_fullscreen()) {
            return;
        }
        let id = rand::random();
        self.toasts.push(ToastWin { id, data: t, tex: None, created: Instant::now(), hovered_until: Instant::now(), duration: cfg.general.toast_duration_s.clamp(1.0, 30.0), title: format!("BTShareX Notification {id}"), placement: None });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn add_pin(&mut self, img: RgbaImage, cfg: &Config) {
        self.pins.push(Pin::new(img, cfg.tools.pin_opacity));
    }

    pub fn add_tool(&mut self, kind: ToolKind) {
        // only one instance of each simple tool; data-carrying ones (QR/AI with input) always open new
        let reusable = !matches!(kind, ToolKind::Qr(_) | ToolKind::Ai(_));
        if reusable && self.tools.iter().any(|t| t.kind.same_kind(&kind)) {
            return;
        }
        self.tools.push(ToolWin { id: rand::random(), kind });
    }

    pub fn add_viewer(&mut self, p: PathBuf) {
        self.viewers.push((rand::random(), p, None, 1.0));
    }

    pub fn merge(&mut self, o: Windows) {
        self.pins.extend(o.pins);
        self.toasts.extend(o.toasts);
        self.texts.extend(o.texts);
        self.tools.extend(o.tools);
        self.dialogs.extend(o.dialogs);
        if o.input.is_some() {
            self.input = o.input;
        }
        self.drop_window |= o.drop_window;
        self.viewers.extend(o.viewers);
        if o.monitor_test.is_some() {
            self.monitor_test = o.monitor_test;
        }
        if o.scrolling.is_some() {
            self.scrolling = o.scrolling;
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, app: &mut App) {
        self.show_pins(ctx, app);
        self.show_toasts(ctx, app);
        self.show_texts(ctx, app);
        self.show_dialogs(ctx, app);
        self.show_tools(ctx, app);
        self.show_input(ctx, app);
        self.show_drop(ctx, app);
        self.show_viewers(ctx);
        self.show_monitor_test(ctx);
        self.show_scrolling(ctx, app);
    }

    // ------------------------------------------------------------------ pins

    fn show_pins(&mut self, ctx: &egui::Context, app: &mut App) {
        if self.pins.is_empty() {
            return;
        }
        let s = primary_scale();
        let (top_most, border) = (app.cfg.tools.pin_top_most, app.cfg.tools.pin_border);
        for pin in &mut self.pins {
            let size = [(pin.img.width() as f32 * pin.zoom / s).max(16.0), (pin.img.height() as f32 * pin.zoom / s).max(16.0)];
            let builder = ViewportBuilder::default().with_title(pin.title.clone()).with_decorations(false).with_taskbar(false).with_resizable(false).with_position(pin.pos).with_inner_size(size).with_always_on_top();
            let builder = if top_most { builder } else { builder.with_window_level(egui::WindowLevel::Normal) };
            let mut action: Option<&str> = None;
            ctx.show_viewport_immediate(ViewportId::from_hash_of(&pin.title), builder, |ctx, _| {
                let tex = pin.tex.get_or_insert_with(|| tex_from(ctx, &pin.title, &pin.img)).clone();
                if pin.resized {
                    pin.resized = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.into()));
                }
                egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                    let r = ui.max_rect();
                    let resp = ui.allocate_rect(r, egui::Sense::click_and_drag());
                    ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
                    if border {
                        ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(1.0, super::theme::accent().gamma_multiply(if resp.hovered() { 1.0 } else { 0.5 })), egui::StrokeKind::Inside);
                    }
                    if resp.drag_started() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    if resp.double_clicked() || resp.middle_clicked() {
                        pin.close = true;
                    }
                    let (scroll, ctrl) = ui.input(|i| (i.raw_scroll_delta.y, i.modifiers.command));
                    if resp.hovered() && scroll != 0.0 {
                        if ctrl {
                            pin.opacity = (pin.opacity + scroll.signum() * 0.1).clamp(0.1, 1.0);
                        } else {
                            pin.zoom = (pin.zoom * if scroll > 0.0 { 1.1 } else { 1.0 / 1.1 }).clamp(0.05, 8.0);
                            pin.resized = true;
                        }
                    }
                    if resp.hovered() {
                        let txt = format!("{:.0}%", pin.zoom * 100.0);
                        ui.painter().text(r.right_bottom() - Vec2::new(6.0, 6.0), egui::Align2::RIGHT_BOTTOM, txt, egui::FontId::proportional(11.0), Color32::from_white_alpha(200));
                    }
                    resp.context_menu(|ui| {
                        for (k, label) in [("copy", "Copy"), ("save", "Save as..."), ("edit", "Edit"), ("upload", "Upload"), ("ocr", "Recognize text"), ("reset", "Reset zoom"), ("close", "Close")] {
                            if ui.button(t(label)).clicked() {
                                action = Some(k);
                                ui.close_menu();
                            }
                        }
                    });
                });
                if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
                    pin.close = true;
                }
                if let Some(p) = ctx.input(|i| i.viewport().outer_rect) {
                    pin.pos = [p.min.x, p.min.y];
                }
            });
            if (pin.applied_opacity - pin.opacity).abs() > 0.01 {
                if let Some(h) = platform::find_window_exact(&pin.title) {
                    platform::set_window_opacity(h, (pin.opacity * 255.0) as u8);
                    pin.applied_opacity = pin.opacity;
                }
            }
            match action {
                Some("copy") => {
                    let _ = tasks::copy_image_to_clipboard(&pin.img);
                }
                Some("save") => {
                    if let Some(p) = rfd::FileDialog::new().set_file_name("pin.png").add_filter("PNG", &["png"]).save_file() {
                        let _ = pin.img.save(p);
                    }
                }
                Some("edit") => app.open_editor((*pin.img).clone(), t("Pinned image"), None, None),
                Some("upload") => {
                    let mut ts = app.task_settings(None);
                    ts.after_capture = vec![AfterCaptureTask::SaveImageToFile, AfterCaptureTask::UploadImageToHost];
                    let job = tasks::JobCtx::new(app.ui.clone(), ts, app.history.clone(), t("Pinned image"));
                    let img = (*pin.img).clone();
                    std::thread::spawn(move || tasks::run_image_job(job, img, Default::default()));
                }
                Some("ocr") => {
                    let img = (*pin.img).clone();
                    let ui = app.ui.clone();
                    let lang = app.cfg.capture.ocr_language.clone();
                    std::thread::spawn(move || match crate::ocr::recognize(&img, &lang, false) {
                        Ok(text) => ui.send(Cmd::Ui(UiRequest::ShowText { title: t("OCR result").into(), text, ocr: true })),
                        Err(e) => ui.toast(Toast { title: "OCR".into(), text: e, ..Default::default() }),
                    });
                }
                Some("reset") => {
                    pin.zoom = 1.0;
                    pin.resized = true;
                }
                Some("close") => pin.close = true,
                _ => {}
            }
        }
        self.pins.retain(|p| !p.close);
    }

    // ------------------------------------------------------------------ toasts

    fn show_toasts(&mut self, ctx: &egui::Context, app: &mut App) {
        if self.toasts.is_empty() {
            return;
        }
        use super::icons::Ic;
        let tk = super::theme::tokens(ctx);
        let (work, s) = platform::monitors().into_iter().find(|m| m.primary).map(|m| (m.work, m.scale)).unwrap_or((Rect::new(0, 0, 1920, 1040), 1.0));
        let w = 372.0;
        let mut remove: Vec<u64> = Vec::new();
        let mut y_cursor = (work.bottom() as f32 / s) - 12.0;
        for toast in self.toasts.iter_mut().rev() {
            let has_img = toast.tex.is_some() || toast.data.thumb.is_some();
            let h = if has_img { 236.0 } else { 96.0 };
            y_cursor -= h;
            let (x, y) = ((work.right() as f32 / s) - w - 12.0, y_cursor);
            y_cursor -= 10.0;
            let builder = ViewportBuilder::default().with_title(toast.title.clone()).with_decorations(false).with_taskbar(false).with_always_on_top().with_resizable(false).with_active(false).with_position([x, y]).with_inner_size([w, h]);
            let mut click: Option<ToastClickAction> = None;
            let mut close = false;
            let age = toast.created.elapsed().as_secs_f32();
            let life = toast.duration;
            let mut hovering = toast.hovered_until > Instant::now();
            ctx.show_viewport_immediate(ViewportId::from_hash_of(&toast.title), builder, |ctx, _| {
                if let Some(th) = toast.data.thumb.take() {
                    toast.tex = Some(tex_from(ctx, &toast.title, &th));
                }
                egui::CentralPanel::default().frame(egui::Frame::default().fill(tk.surface).stroke(egui::Stroke::new(1.0, tk.border)).inner_margin(10)).show(ctx, |ui| {
                    let card = ui.interact(ui.max_rect(), egui::Id::new(("toast", toast.id)), egui::Sense::click());
                    if card.hovered() || ui.rect_contains_pointer(ui.max_rect()) {
                        toast.hovered_until = Instant::now() + Duration::from_millis(900);
                        hovering = true;
                    }
                    // header: status dot, title, close
                    ui.horizontal(|ui| {
                        let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 16.0), egui::Sense::hover());
                        ui.painter().circle_filled(dot.center(), 3.5, if toast.data.url.is_empty() { tk.green.1 } else { tk.blue.1 });
                        ui.label(egui::RichText::new(&toast.data.title).strong().color(tk.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if super::icons::button_sized(ui, Ic::Close, "", 22.0, false).clicked() {
                                close = true;
                            }
                        });
                    });
                    // big preview
                    if let Some(tex) = &toast.tex {
                        let avail = egui::vec2(ui.available_width(), 132.0);
                        let (rect, resp) = ui.allocate_exact_size(avail, egui::Sense::click());
                        ui.painter().rect_filled(rect, 6.0, tk.canvas);
                        let sz = tex.size_vec2();
                        let sc = (avail.x / sz.x).min(avail.y / sz.y);
                        let img = egui::Rect::from_center_size(rect.center(), sz * sc);
                        ui.painter().image(tex.id(), img, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                        ui.painter().rect_stroke(img, 4.0, egui::Stroke::new(1.0, tk.border), egui::StrokeKind::Outside);
                        if resp.clicked() {
                            click = Some(app.cfg.general.toast_click);
                        }
                    }
                    // detail line: file name, size, dimensions or link
                    let mut detail = Vec::new();
                    if let Some(f) = &toast.data.file {
                        detail.push(f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                        if let Ok(m) = std::fs::metadata(f) {
                            detail.push(crate::paths::human_size(m.len()));
                        }
                    }
                    if let Some(img) = &toast.data.image {
                        detail.push(format!("{} × {}", img.width(), img.height()));
                    }
                    if !toast.data.url.is_empty() {
                        detail.push(toast.data.url.clone());
                    }
                    if detail.is_empty() {
                        detail.push(toast.data.text.chars().take(120).collect());
                    }
                    ui.label(egui::RichText::new(detail.join("  ·  ")).small().color(tk.muted));
                    // quick actions
                    ui.horizontal(|ui| {
                        let has_img = toast.data.image.is_some() || toast.data.file.as_ref().map(|f| crate::codec::is_image_ext(f.extension().and_then(|e| e.to_str()).unwrap_or(""))).unwrap_or(false);
                        if has_img && super::icons::button_sized(ui, Ic::Copy, t("Copy image"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::CopyImageToClipboard);
                        }
                        if !toast.data.url.is_empty() && super::icons::button_sized(ui, Ic::Link, t("Copy link"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::CopyUrl);
                        }
                        if has_img && super::icons::button_sized(ui, Ic::Pencil, t("Edit"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::AnnotateImage);
                        }
                        if has_img && super::icons::button_sized(ui, Ic::Pin, t("Pin to screen"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::PinToScreen);
                        }
                        if toast.data.file.is_some() && toast.data.url.is_empty() && super::icons::button_sized(ui, Ic::Upload, t("Upload"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::Upload);
                        }
                        if toast.data.file.is_some() && super::icons::button_sized(ui, Ic::Folder, t("Show in folder"), 26.0, false).clicked() {
                            click = Some(ToastClickAction::OpenFolder);
                        }
                        // remaining time
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let left = if hovering { 1.0 } else { (1.0 - age / life).clamp(0.0, 1.0) };
                            let (r, _) = ui.allocate_exact_size(egui::vec2(36.0, 3.0), egui::Sense::hover());
                            ui.painter().rect_filled(r, 1.5, tk.border);
                            ui.painter().rect_filled(egui::Rect::from_min_size(r.min, egui::vec2(r.width() * left, r.height())), 1.5, tk.faint);
                        });
                    });
                    if card.secondary_clicked() {
                        click = Some(app.cfg.general.toast_right_click);
                    } else if card.middle_clicked() {
                        click = Some(app.cfg.general.toast_middle_click);
                    } else if card.clicked() && click.is_none() {
                        click = Some(app.cfg.general.toast_click);
                    }
                });
                // Fade the layered window and keep it out of captures.
                if let Some(hw) = platform::find_window_exact(&toast.title) {
                    if toast.placement.map(|(handle, _)| handle) != Some(hw) {
                        platform::set_exclude_from_capture(hw, true);
                    }
                    let fade_in = (age / 0.18).clamp(0.0, 1.0);
                    let fade_out = if hovering { 1.0 } else { ((life - age) / 0.35).clamp(0.0, 1.0) };
                    let opacity = (fade_in.min(fade_out) * 255.0) as u8;
                    if toast.placement != Some((hw, opacity)) {
                        platform::set_window_opacity(hw, opacity);
                        toast.placement = Some((hw, opacity));
                    }
                }
            });
            let alive = age < life || hovering;
            if let Some(a) = click {
                toast_action(app, &toast.data, a);
                if !matches!(a, ToastClickAction::CopyImageToClipboard | ToastClickAction::CopyUrl | ToastClickAction::CopyFile | ToastClickAction::CopyFilePath) {
                    remove.push(toast.id);
                }
            } else if !alive || close {
                remove.push(toast.id);
            }
        }
        self.toasts.retain(|t| !remove.contains(&t.id));
        if !remove.is_empty() {
            ctx.request_repaint();
        } else {
            let now = Instant::now();
            let next_repaint = self.toasts.iter().map(|t| {
                if now >= t.hovered_until || now.duration_since(t.created) < Duration::from_millis(180) {
                    Duration::from_millis(30)
                } else {
                    t.hovered_until.saturating_duration_since(now).min(Duration::from_millis(250))
                }
            }).min();
            if let Some(delay) = next_repaint {
                ctx.request_repaint_after(delay);
            }
        }
    }

    // ------------------------------------------------------------------ text results

    fn show_texts(&mut self, ctx: &egui::Context, app: &mut App) {
        let links = &app.cfg.tools.ocr_service_links;
        let mut close = Vec::new();
        for tw in &mut self.texts {
            ctx.show_viewport_immediate(ViewportId::from_hash_of(("text", tw.id)), dialog_builder(&format!("BTShareX - {}", tw.title), 560.0, 420.0), |ctx, _| {
                egui::TopBottomPanel::bottom("tb").show(ctx, |ui| {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(t("Copy")).clicked() {
                            tasks::copy_text(&tw.text);
                        }
                        if tw.ocr {
                            for (name, url) in links {
                                if ui.button(name).clicked() {
                                    platform::open_url(&url.replace("{0}", &urlencoding::encode(&tw.text)));
                                }
                            }
                        }
                        if tw.text.starts_with("http") && ui.button(t("Open")).clicked() {
                            platform::open_url(tw.text.lines().next().unwrap_or(""));
                        }
                        if ui.button(t("Close")).clicked() {
                            close.push(tw.id);
                        }
                    });
                    ui.add_space(4.0);
                });
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.add(egui::TextEdit::multiline(&mut tw.text).desired_width(f32::INFINITY).desired_rows(14));
                    });
                });
                if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) {
                    close.push(tw.id);
                }
            });
        }
        self.texts.retain(|t| !close.contains(&t.id));
    }

    // ------------------------------------------------------------------ dialogs

    fn show_dialogs(&mut self, ctx: &egui::Context, app: &mut App) {
        for d in &mut self.dialogs {
            let Some(state) = d.state.as_mut() else { continue };
            let (title, w, h) = match state {
                DialogState::AfterCapture { .. } => (t("After capture"), 520.0, 640.0),
                DialogState::QuickTask { .. } => (t("Quick task"), 340.0, 360.0),
                DialogState::BeforeUpload { .. } => (t("Before upload"), 420.0, 460.0),
                DialogState::FileExists { .. } => (t("File already exists"), 460.0, 220.0),
                DialogState::AfterUpload { .. } => (t("Upload completed"), 520.0, 420.0),
            };
            let mut done = false;
            ctx.show_viewport_immediate(ViewportId::from_hash_of(("dialog", d.id)), dialog_builder(&format!("BTShareX - {title}"), w, h), |ctx, _| {
                if d.opened.elapsed() < Duration::from_millis(300) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                let closing = ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape));
                egui::CentralPanel::default().show(ctx, |ui| match state {
                    DialogState::AfterCapture { tex, thumb, tasks: list, reply } => {
                        let tx = tex.get_or_insert_with(|| tex_from(ctx, "after_capture", thumb));
                        let sz = tx.size_vec2();
                        ui.vertical_centered(|ui| ui.image((tx.id(), sz * (220.0 / sz.y).min(480.0 / sz.x).min(1.0))));
                        ui.separator();
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            for task in AfterCaptureTask::ALL.iter().filter(|t| !matches!(t, AfterCaptureTask::ShowAfterCaptureWindow | AfterCaptureTask::ShowQuickTaskMenu)) {
                                let mut on = list.contains(task);
                                if ui.checkbox(&mut on, t(task.label())).changed() {
                                    if on {
                                        list.push(*task);
                                    } else {
                                        list.retain(|x| x != task);
                                    }
                                }
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(t("Continue")).clicked() {
                                let mut l = list.clone();
                                l.sort();
                                let _ = reply.send(Some(l));
                                done = true;
                            }
                            if ui.button(t("Cancel")).clicked() || closing {
                                let _ = reply.send(None);
                                done = true;
                            }
                        });
                    }
                    DialogState::QuickTask { reply } => {
                        ui.label(t("What do you want to do?"));
                        ui.add_space(6.0);
                        for q in app.cfg.quick_tasks.clone() {
                            if ui.add_sized([ui.available_width(), 30.0], egui::Button::new(&q.name)).clicked() {
                                let _ = reply.send(Some(q));
                                done = true;
                            }
                        }
                        ui.add_space(6.0);
                        if ui.button(t("Cancel")).clicked() || closing {
                            let _ = reply.send(None);
                            done = true;
                        }
                    }
                    DialogState::BeforeUpload { name, kind, current, reply } => {
                        ui.label(tf("Choose where to upload {0}:", &[name]));
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                            let mut list = crate::upload::destinations(*kind, &app.cfg.custom_uploaders);
                            if *kind != crate::upload::DestKind::File {
                                for d in crate::upload::destinations(crate::upload::DestKind::File, &app.cfg.custom_uploaders) {
                                    if !list.contains(&d) {
                                        list.push(d);
                                    }
                                }
                            }
                            for dname in list {
                                ui.radio_value(current, dname.clone(), dname);
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            if ui.button(t("Upload")).clicked() {
                                let _ = reply.send(Some(current.clone()));
                                done = true;
                            }
                            if ui.button(t("Cancel")).clicked() || closing {
                                let _ = reply.send(None);
                                done = true;
                            }
                        });
                    }
                    DialogState::FileExists { path, new_name, reply } => {
                        ui.label(tf("\"{0}\" already exists.", &[&path.display().to_string()]));
                        ui.horizontal(|ui| {
                            ui.label(t("New name:"));
                            ui.text_edit_singleline(new_name);
                        });
                        ui.horizontal(|ui| {
                            if ui.button(t("Overwrite")).clicked() {
                                let _ = reply.send(Some(path.clone()));
                                done = true;
                            }
                            if ui.button(t("Use new name")).clicked() {
                                let _ = reply.send(Some(path.with_file_name(crate::paths::sanitize_file_name(new_name))));
                                done = true;
                            }
                            if ui.button(t("Append number")).clicked() {
                                let _ = reply.send(Some(crate::paths::unique_path(path.clone())));
                                done = true;
                            }
                            if ui.button(t("Cancel")).clicked() || closing {
                                let _ = reply.send(None);
                                done = true;
                            }
                        });
                        let _ = FileExistAction::Ask;
                    }
                    DialogState::AfterUpload { result, file, qr } => {
                        let url = result.short_url.clone().unwrap_or_else(|| result.url.clone());
                        ui.horizontal(|ui| {
                            let q = qr.get_or_insert_with(|| {
                                let img = crate::tools::qr::qr_image(&url, 160).unwrap_or_else(|_| RgbaImage::new(1, 1));
                                tex_from(ctx, "after_upload_qr", &img)
                            });
                            ui.image((q.id(), Vec2::splat(150.0)));
                            ui.vertical(|ui| {
                                for (label, v) in [(t("URL"), result.url.clone()), (t("Short URL"), result.short_url.clone().unwrap_or_default()), (t("Thumbnail"), result.thumbnail_url.clone().unwrap_or_default()), (t("Deletion URL"), result.deletion_url.clone().unwrap_or_default())] {
                                    if v.is_empty() {
                                        continue;
                                    }
                                    ui.horizontal(|ui| {
                                        ui.label(egui::RichText::new(label).strong());
                                        if ui.small_button("📋").clicked() {
                                            tasks::copy_text(&v);
                                        }
                                        ui.hyperlink_to(v.chars().take(48).collect::<String>(), &v);
                                    });
                                }
                            });
                        });
                        ui.separator();
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(t("Open URL")).clicked() {
                                platform::open_url(&url);
                            }
                            if let Some(f) = file {
                                if ui.button(t("Open folder")).clicked() {
                                    platform::show_in_explorer(f);
                                }
                            }
                            if ui.button(t("Close")).clicked() || closing {
                                done = true;
                            }
                        });
                    }
                });
            });
            if done {
                d.state = None;
            }
        }
        self.dialogs.retain(|d| d.state.is_some());
    }

    // ------------------------------------------------------------------ tools

    fn show_tools(&mut self, ctx: &egui::Context, app: &mut App) {
        let mut close = Vec::new();
        let mut pick_color = false;
        for tw in &mut self.tools {
            let [w, h] = tw.kind.size();
            let title = format!("BTShareX - {}", t(tw.kind.title()));
            ctx.show_viewport_immediate(ViewportId::from_hash_of(("tool", tw.id)), ViewportBuilder::default().with_title(title).with_inner_size([w, h]).with_icon(super::theme::icon_data()), |ctx, _| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        let cfg = &mut app.cfg;
                        match &mut tw.kind {
                            ToolKind::Hash(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Indexer(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Metadata(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Combiner(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Splitter(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Thumbnailer(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Converter(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Qr(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::Ai(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::VideoThumbnailer(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::VideoConverter(x) => x.ui(ui, &mut cfg.tools),
                            ToolKind::ColorPicker(x) => pick_color |= color_picker_ui(ui, x, cfg),
                            ToolKind::Effects(x) => image_work_ui(ui, x, cfg, false),
                            ToolKind::Beautifier(x) => image_work_ui(ui, x, cfg, true),
                            ToolKind::Clipboard(x) => clipboard_ui(ui, x),
                            ToolKind::Borderless(x) => borderless_ui(ui, x),
                            ToolKind::Inspect(x) => inspect_ui(ui, x),
                            ToolKind::Player(x) => player_ui(ui, x, cfg),
                        }
                    });
                });
                if ctx.input(|i| i.viewport().close_requested()) {
                    close.push(tw.id);
                }
            });
        }
        if pick_color {
            app.open_overlay(ctx, overlay::Mode::ColorPicker, None);
        }
        if !self.tools.is_empty() {
            app.mark_dirty();
        }
        self.tools.retain(|t| !close.contains(&t.id));
    }

    fn show_input(&mut self, ctx: &egui::Context, app: &mut App) {
        let Some(inp) = &mut self.input else { return };
        let title = match inp.kind {
            InputKind::UploadText => t("Upload text"),
            InputKind::UploadUrl => t("Upload from URL"),
            InputKind::ShortenUrl => t("Shorten URL"),
        };
        let mut done: Option<bool> = None;
        ctx.show_viewport_immediate(ViewportId::from_hash_of("input"), dialog_builder(&format!("BTShareX - {title}"), 520.0, if inp.kind == InputKind::UploadText { 380.0 } else { 150.0 }), |ctx, _| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if inp.kind == InputKind::UploadText {
                    ui.add(egui::TextEdit::multiline(&mut inp.text).desired_rows(12).desired_width(f32::INFINITY).hint_text(t("Text to upload...")));
                } else {
                    ui.add(egui::TextEdit::singleline(&mut inp.text).desired_width(f32::INFINITY).hint_text("https://"));
                }
                ui.horizontal(|ui| {
                    if ui.button(t("Upload")).clicked() || (inp.kind != InputKind::UploadText && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        done = Some(true);
                    }
                    if ui.button(t("Cancel")).clicked() {
                        done = Some(false);
                    }
                });
            });
            if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) {
                done = Some(false);
            }
        });
        if let Some(go) = done {
            let text = inp.text.clone();
            let kind = inp.kind;
            self.input = None;
            if go && !text.trim().is_empty() {
                let job = app.job(None, &text.chars().take(40).collect::<String>());
                std::thread::spawn(move || match kind {
                    InputKind::UploadText => tasks::run_text_job(job, text),
                    InputKind::UploadUrl => tasks::run_url_upload_job(job, text.trim().to_string()),
                    InputKind::ShortenUrl => tasks::run_shorten_job(job, text.trim().to_string()),
                });
            }
        }
    }

    fn show_drop(&mut self, ctx: &egui::Context, app: &mut App) {
        if !self.drop_window {
            return;
        }
        let mut close = false;
        let b = ViewportBuilder::default().with_title("BTShareX - Drop").with_inner_size([220.0, 220.0]).with_always_on_top().with_resizable(false).with_icon(super::theme::icon_data()).with_drag_and_drop(true);
        ctx.show_viewport_immediate(ViewportId::from_hash_of("dropwin"), b, |ctx, _| {
            let files: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
            let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(40.0);
                    super::icons::icon(ui, super::icons::Ic::Upload, 56.0, if hovering { super::theme::accent() } else { ui.visuals().weak_text_color() });
                    ui.label(t("Drop files here to upload"));
                });
            });
            for f in files {
                let job = app.job(None, &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                std::thread::spawn(move || tasks::run_file_job(job, f, false));
            }
            close = ctx.input(|i| i.viewport().close_requested());
        });
        if close {
            self.drop_window = false;
        }
    }

    fn show_viewers(&mut self, ctx: &egui::Context) {
        let mut close = Vec::new();
        for (id, path, tex, zoom) in &mut self.viewers {
            let title = format!("BTShareX - {}", path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            ctx.show_viewport_immediate(ViewportId::from_hash_of(("viewer", *id)), ViewportBuilder::default().with_title(title).with_inner_size([960.0, 680.0]).with_icon(super::theme::icon_data()), |ctx, _| {
                if tex.is_none() {
                    if let Ok(img) = crate::codec::load_image(path) {
                        let img = if img.width().max(img.height()) > 8192 { tasks::make_thumb(&img, 8192) } else { img };
                        *tex = Some(tex_from(ctx, &path.display().to_string(), &img));
                    }
                }
                let (left, right) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
                if left || right {
                    if let Some(next) = neighbour_image(path, right) {
                        *path = next;
                        *tex = None;
                    }
                }
                egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_gray(18))).show(ctx, |ui| {
                    if let Some(tx) = tex.as_ref() {
                        let sz = tx.size_vec2();
                        let avail = ui.available_size();
                        let fit = (avail.x / sz.x).min(avail.y / sz.y).min(1.0);
                        let scroll = ui.input(|i| i.raw_scroll_delta.y);
                        if scroll != 0.0 {
                            *zoom = (*zoom * if scroll > 0.0 { 1.1 } else { 0.9 }).clamp(0.05, 20.0);
                        }
                        egui::ScrollArea::both().show(ui, |ui| {
                            ui.centered_and_justified(|ui| ui.image((tx.id(), sz * fit * *zoom)));
                        });
                    } else {
                        ui.label(t("Could not open image"));
                    }
                });
                if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) {
                    close.push(*id);
                }
            });
        }
        self.viewers.retain(|v| !close.contains(&v.0));
    }

    fn show_monitor_test(&mut self, ctx: &egui::Context) {
        let Some(mt) = &mut self.monitor_test else { return };
        let (cx, cy) = platform::cursor_pos();
        let mon = platform::monitor_at(cx, cy).map(|m| m.rect).unwrap_or(platform::virtual_screen());
        let mut close = false;
        let title = "BTShareX Monitor Test";
        ctx.show_viewport_immediate(ViewportId::from_hash_of(title), ViewportBuilder::default().with_title(title).with_decorations(false).with_always_on_top().with_taskbar(false), |ctx, _| {
            if !mt.placed {
                if let Some(h) = platform::find_window_exact(title) {
                    platform::set_window_rect(h, mon, true, true);
                    mt.placed = true;
                }
            }
            let start = *mt.start.get_or_insert_with(Instant::now);
            let (click, esc, next) = ctx.input(|i| (i.pointer.primary_clicked(), i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::Space)));
            if click || next {
                mt.pattern += 1;
            }
            close = esc || ctx.input(|i| i.pointer.secondary_clicked());
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
                let r = ui.max_rect();
                let p = ui.painter();
                if mt.tearing {
                    p.rect_filled(r, 0.0, Color32::BLACK);
                    let speed = 600.0;
                    let x = (start.elapsed().as_secs_f32() * speed) % (r.width() + 200.0) - 100.0;
                    for k in 0..6 {
                        let xx = r.min.x + (x + k as f32 * r.width() / 6.0) % r.width();
                        p.rect_filled(egui::Rect::from_min_size(egui::pos2(xx, r.min.y), egui::vec2(60.0, r.height())), 0.0, Color32::WHITE);
                    }
                    ctx.request_repaint();
                } else {
                    const COLORS: [Color32; 8] = [Color32::WHITE, Color32::BLACK, Color32::RED, Color32::GREEN, Color32::BLUE, Color32::from_rgb(255, 255, 0), Color32::from_rgb(0, 255, 255), Color32::from_rgb(255, 0, 255)];
                    let n = COLORS.len() + 3;
                    match mt.pattern % n {
                        i if i < COLORS.len() => {
                            p.rect_filled(r, 0.0, COLORS[i]);
                        }
                        i if i == COLORS.len() => {
                            let steps = 64;
                            for s in 0..steps {
                                let v = (s * 255 / (steps - 1)) as u8;
                                let w = r.width() / steps as f32;
                                p.rect_filled(egui::Rect::from_min_size(egui::pos2(r.min.x + s as f32 * w, r.min.y), egui::vec2(w + 1.0, r.height())), 0.0, Color32::from_gray(v));
                            }
                        }
                        i if i == COLORS.len() + 1 => {
                            let c = 32.0;
                            let mut y = r.min.y;
                            let mut row = 0;
                            while y < r.max.y {
                                let mut x = r.min.x;
                                let mut col = row;
                                while x < r.max.x {
                                    p.rect_filled(egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(c, c)), 0.0, if col % 2 == 0 { Color32::WHITE } else { Color32::BLACK });
                                    x += c;
                                    col += 1;
                                }
                                y += c;
                                row += 1;
                            }
                        }
                        _ => {
                            p.rect_filled(r, 0.0, Color32::from_gray(20));
                            for (k, size) in [10.0, 12.0, 14.0, 18.0, 24.0, 32.0, 48.0].iter().enumerate() {
                                p.text(egui::pos2(r.min.x + 40.0, r.min.y + 40.0 + k as f32 * 64.0), egui::Align2::LEFT_TOP, "The quick brown fox jumps over the lazy dog 0123456789", egui::FontId::proportional(*size), Color32::WHITE);
                            }
                        }
                    }
                }
                p.text(r.center_bottom() - egui::vec2(0.0, 24.0), egui::Align2::CENTER_CENTER, t("Click / → next pattern · Right click / Esc: exit"), egui::FontId::proportional(13.0), Color32::from_gray(128));
            });
        });
        if close {
            self.monitor_test = None;
        }
    }

    fn show_scrolling(&mut self, ctx: &egui::Context, app: &mut App) {
        let Some(sc) = &mut self.scrolling else { return };
        let mut finish: Option<bool> = None;
        let rect = sc.rect;
        let b = dialog_builder("BTShareX - Scrolling capture", 420.0, 640.0).with_position([(rect.right() + 16) as f32 / primary_scale(), rect.y as f32 / primary_scale()]);
        ctx.show_viewport_immediate(ViewportId::from_hash_of("scrolling"), b, |ctx, _| {
            let (img, frames, done, msg) = {
                let s = sc.state.lock();
                (s.result.clone(), s.frames, s.done, s.message.clone())
            };
            if let Some(img) = &img {
                if img.height() != sc.shown_h {
                    sc.shown_h = img.height();
                    let th = tasks::make_thumb(img, 2048);
                    sc.tex = Some(tex_from(ctx, "scrolling", &th));
                }
            }
            egui::TopBottomPanel::bottom("sb").show(ctx, |ui| {
                ui.add_space(4.0);
                ui.label(format!("{}: {frames}   {}", t("Scrolls"), img.as_ref().map(|i| format!("{} × {}", i.width(), i.height())).unwrap_or_default()));
                if !msg.is_empty() {
                    ui.label(egui::RichText::new(&msg).weak());
                }
                ui.horizontal(|ui| {
                    if !done && ui.button(t("Stop")).clicked() {
                        sc.stop.store(true, Ordering::Relaxed);
                    }
                    if done && ui.button(t("Done")).clicked() {
                        finish = Some(true);
                    }
                    if ui.button(t("Cancel")).clicked() {
                        sc.stop.store(true, Ordering::Relaxed);
                        finish = Some(false);
                    }
                });
                ui.add_space(4.0);
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(tx) = &sc.tex {
                    egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                        let sz = tx.size_vec2();
                        let s = (ui.available_width() / sz.x).min(1.0);
                        ui.image((tx.id(), sz * s));
                    });
                } else {
                    ui.spinner();
                }
            });
            if !done {
                ctx.request_repaint_after(Duration::from_millis(150));
            }
            if ctx.input(|i| i.viewport().close_requested()) {
                sc.stop.store(true, Ordering::Relaxed);
                finish = Some(false);
            }
        });
        if let Some(ok) = finish {
            let img = sc.state.lock().result.take();
            self.scrolling = None;
            if ok {
                if let Some(img) = img {
                    app.after_capture(img, Default::default(), None);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ toast actions

fn toast_action(app: &mut App, d: &Toast, a: ToastClickAction) {
    use ToastClickAction as A;
    match a {
        A::CloseNotification => {}
        A::AnnotateImage => {
            let img = d.image.as_ref().map(|i| (**i).clone()).or_else(|| d.file.as_ref().and_then(|f| crate::codec::load_image(f).ok()));
            if let Some(img) = img {
                app.open_editor(img, t("Image editor"), None, None);
            }
        }
        A::CopyImageToClipboard => {
            if let Some(img) = d.image.as_ref().map(|i| (**i).clone()).or_else(|| d.file.as_ref().and_then(|f| crate::codec::load_image(f).ok())) {
                let _ = tasks::copy_image_to_clipboard(&img);
            }
        }
        A::CopyFile => {
            if let Some(f) = &d.file {
                let _ = platform::clipboard_set_files(&[f.clone()]);
            }
        }
        A::CopyFilePath => {
            if let Some(f) = &d.file {
                tasks::copy_text(&f.display().to_string());
            }
        }
        A::CopyUrl => {
            if !d.url.is_empty() {
                tasks::copy_text(&d.url);
            }
        }
        A::OpenFile => {
            if let Some(f) = &d.file {
                platform::open_path(f);
            }
        }
        A::OpenFolder => {
            if let Some(f) = &d.file {
                platform::show_in_explorer(f);
            }
        }
        A::OpenUrl => {
            if !d.url.is_empty() {
                platform::open_url(&d.url);
            } else if let Some(f) = &d.file {
                platform::open_path(f);
            }
        }
        A::Upload => {
            if let Some(f) = d.file.clone() {
                let job = app.job(None, &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                std::thread::spawn(move || tasks::run_file_job(job, f, false));
            }
        }
        A::PinToScreen => {
            if let Some(img) = d.image.as_ref().map(|i| (**i).clone()).or_else(|| d.file.as_ref().and_then(|f| crate::codec::load_image(f).ok())) {
                app.wins.add_pin(img, &app.cfg);
            }
        }
        A::DeleteFile => {
            if let Some(f) = &d.file {
                let _ = std::fs::remove_file(f);
            }
        }
    }
}

fn neighbour_image(p: &std::path::Path, next: bool) -> Option<PathBuf> {
    let dir = p.parent()?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|f| crate::codec::is_image_ext(f.extension().and_then(|e| e.to_str()).unwrap_or(""))).collect();
    files.sort();
    let i = files.iter().position(|f| f == p)?;
    let j = if next { (i + 1) % files.len() } else { (i + files.len() - 1) % files.len() };
    files.get(j).cloned()
}

// ------------------------------------------------------------------ built-in tool panels

fn color_picker_ui(ui: &mut egui::Ui, x: &mut ColorPickerTool, cfg: &mut Config) -> bool {
    if !x.init {
        x.color = cfg.tools.recent_colors.first().copied().unwrap_or([242, 190, 66, 255]);
        x.init = true;
    }
    let mut pick = false;
    ui.heading(t("Color picker"));
    let mut c = Color32::from_rgba_unmultiplied(x.color[0], x.color[1], x.color[2], x.color[3]);
    egui::color_picker::color_picker_color32(ui, &mut c, egui::color_picker::Alpha::OnlyBlend);
    x.color = c.to_srgba_unmultiplied();
    ui.add_space(6.0);
    if ui.button(t("Pick from screen")).clicked() {
        pick = true;
    }
    ui.separator();
    let formats = cfg.tools.color_formats.clone();
    for f in formats.iter().chain(["$dec".to_string(), "cmyk".to_string()].iter()) {
        let s = if f == "cmyk" {
            let (r, g, b) = (x.color[0] as f32 / 255.0, x.color[1] as f32 / 255.0, x.color[2] as f32 / 255.0);
            let k = 1.0 - r.max(g).max(b);
            let d = (1.0 - k).max(1e-6);
            format!("cmyk({:.0}%, {:.0}%, {:.0}%, {:.0}%)", (1.0 - r - k) / d * 100.0, (1.0 - g - k) / d * 100.0, (1.0 - b - k) / d * 100.0, k * 100.0)
        } else {
            let (h, s, v) = overlay::rgb_to_hsv(x.color);
            f.replace("$hex", &format!("#{:02X}{:02X}{:02X}", x.color[0], x.color[1], x.color[2]))
                .replace("$r", &x.color[0].to_string())
                .replace("$g", &x.color[1].to_string())
                .replace("$b", &x.color[2].to_string())
                .replace("$h", &format!("{h:.0}"))
                .replace("$s", &format!("{s:.0}"))
                .replace("$v", &format!("{v:.0}"))
                .replace("$dec", &(((x.color[0] as u32) << 16) | ((x.color[1] as u32) << 8) | x.color[2] as u32).to_string())
        };
        ui.horizontal(|ui| {
            if ui.small_button("📋").clicked() {
                tasks::copy_text(&s);
            }
            ui.monospace(s);
        });
    }
    ui.separator();
    ui.label(t("Recent colors"));
    ui.horizontal_wrapped(|ui| {
        for rc in cfg.tools.recent_colors.clone() {
            let (r, p) = ui.allocate_painter(Vec2::splat(22.0), egui::Sense::click());
            p.rect_filled(r.rect, 4.0, Color32::from_rgba_unmultiplied(rc[0], rc[1], rc[2], rc[3]));
            if r.clicked() {
                x.color = rc;
            }
        }
    });
    pick
}

fn image_work_ui(ui: &mut egui::Ui, x: &mut ImageWorkTool, cfg: &mut Config, beautify: bool) {
    ui.horizontal(|ui| {
        if ui.button(t("Open image...")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "bmp", "gif", "webp", "bti", "tif"]).pick_file() {
                x.load(p);
            }
        }
        if ui.button(t("From clipboard")).clicked() {
            if let Ok(i) = arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
                if let Some(img) = RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()) {
                    x.preview_src = Some(tasks::make_thumb(&img, 900));
                    x.src = Some((crate::paths::temp_dir().join("clipboard.png"), img));
                    x.dirty = true;
                }
            }
        }
        let has = x.src.is_some();
        if ui.add_enabled(has, egui::Button::new(t("Save result"))).clicked() {
            if let Some((p, img)) = &x.src {
                let out = if beautify { crate::effects::beautify(img, &cfg.image.beautifier) } else { cfg.image.effect_presets.get(x.selected).map(|pr| crate::effects::apply_preset(img.clone(), pr)).unwrap_or_else(|| img.clone()) };
                let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "image".into());
                if let Some(dst) = rfd::FileDialog::new().set_file_name(format!("{stem}-{}.png", if beautify { "beautified" } else { "effects" })).add_filter("PNG", &["png"]).save_file() {
                    x.status = match out.save(&dst) {
                        Ok(()) => tf("Saved {0}", &[&dst.display().to_string()]),
                        Err(e) => e.to_string(),
                    };
                }
            }
        }
        if ui.add_enabled(has, egui::Button::new(t("Copy result"))).clicked() {
            if let Some((_, img)) = &x.src {
                let out = if beautify { crate::effects::beautify(img, &cfg.image.beautifier) } else { cfg.image.effect_presets.get(x.selected).map(|pr| crate::effects::apply_preset(img.clone(), pr)).unwrap_or_else(|| img.clone()) };
                let _ = tasks::copy_image_to_clipboard(&out);
                x.status = t("Copied").into();
            }
        }
        ui.label(egui::RichText::new(&x.status).weak());
    });
    ui.separator();
    let files: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
    if let Some(f) = files.into_iter().next() {
        x.load(f);
    }
    ui.columns(2, |cols| {
        let changed = if beautify { crate::effects::beautifier_ui(&mut cols[0], &mut cfg.image.beautifier) } else { crate::effects::presets_ui(&mut cols[0], &mut cfg.image.effect_presets, &mut x.selected) };
        if changed {
            x.dirty = true;
        }
        if x.dirty {
            x.dirty = false;
            if let Some(src) = &x.preview_src {
                let out = if beautify { crate::effects::beautify(src, &cfg.image.beautifier) } else { cfg.image.effect_presets.get(x.selected).map(|pr| crate::effects::apply_preset(src.clone(), pr)).unwrap_or_else(|| src.clone()) };
                x.tex = Some(tex_from(cols[1].ctx(), "effects_preview", &out));
            }
        }
        match &x.tex {
            Some(tx) => {
                let sz = tx.size_vec2();
                let s = (cols[1].available_width() / sz.x).min(1.0);
                cols[1].image((tx.id(), sz * s));
            }
            None => {
                cols[1].label(t("Open an image (or drop one here) to preview."));
            }
        }
    });
}

fn clipboard_ui(ui: &mut egui::Ui, x: &mut ClipboardTool) {
    if !x.loaded || ui.button(t("Refresh")).clicked() {
        x.loaded = true;
        let mut cb = arboard::Clipboard::new().ok();
        x.text = cb.as_mut().and_then(|c| c.get_text().ok());
        x.image = cb.as_mut().and_then(|c| c.get_image().ok()).and_then(|i| RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()));
        x.files = platform::clipboard_get_files();
        x.tex = x.image.as_ref().map(|i| tex_from(ui.ctx(), "clipboard_view", &tasks::make_thumb(i, 1200)));
    }
    if let Some(img) = &x.image {
        ui.label(egui::RichText::new(format!("{}: {} × {}", t("Image"), img.width(), img.height())).strong());
        if let Some(tx) = &x.tex {
            let sz = tx.size_vec2();
            let s = (ui.available_width() / sz.x).min(1.0);
            ui.image((tx.id(), sz * s));
        }
    }
    if !x.files.is_empty() {
        ui.label(egui::RichText::new(t("Files")).strong());
        for f in &x.files {
            ui.label(f.display().to_string());
        }
    }
    if let Some(txt) = &mut x.text {
        ui.label(egui::RichText::new(format!("{} ({} {})", t("Text"), txt.chars().count(), t("characters"))).strong());
        ui.add(egui::TextEdit::multiline(txt).desired_width(f32::INFINITY).desired_rows(10));
    }
    if x.image.is_none() && x.files.is_empty() && x.text.is_none() {
        ui.label(t("Clipboard is empty."));
    }
}

fn borderless_ui(ui: &mut egui::Ui, x: &mut BorderlessTool) {
    if x.list.is_empty() || ui.button(t("Refresh")).clicked() {
        x.list = platform::visible_windows();
    }
    ui.add(egui::TextEdit::singleline(&mut x.filter).hint_text(t("Filter...")));
    ui.separator();
    let f = x.filter.to_lowercase();
    for w in x.list.iter().filter(|w| !w.title.is_empty() && (f.is_empty() || w.title.to_lowercase().contains(&f) || w.process.to_lowercase().contains(&f))) {
        ui.horizontal(|ui| {
            if ui.button(t("Borderless")).clicked() {
                platform::make_borderless(w.hwnd);
            }
            if ui.button(t("Top most")).clicked() {
                platform::toggle_topmost(w.hwnd);
            }
            ui.label(format!("{}  ({})", w.title, w.process));
        });
    }
}

fn inspect_ui(ui: &mut egui::Ui, x: &mut InspectTool) {
    let f_pressed = ui.input(|i| i.key_pressed(egui::Key::F));
    if f_pressed {
        x.frozen = !x.frozen;
    }
    ui.checkbox(&mut x.frozen, t("Freeze (F)"));
    if !x.frozen {
        let (cx, cy) = platform::cursor_pos();
        let h = platform::window_at_point(cx, cy);
        let w = platform::window_info(h);
        let (st, ex) = platform::window_styles(h);
        x.info = format!(
            "{}: {}\n{}: {}\n{}: {:#x}\n{}: {}\n{}: {}\n{}: {}, {}  {} × {}\n{}: {}, {}  {} × {}\n{}: {:#010x}\n{}: {:#010x}\n{}: {}\n{}: {}, {}",
            t("Title"), w.title, t("Class"), w.class, t("Handle"), w.hwnd, t("Process"), w.process, t("Process ID"), w.pid,
            t("Window rect"), w.rect.x, w.rect.y, w.rect.w, w.rect.h, t("Client rect"), w.client.x, w.client.y, w.client.w, w.client.h,
            t("Style"), st, t("Extended style"), ex, t("Top most"), platform::is_topmost(h), t("Cursor"), cx, cy
        );
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
    ui.add(egui::TextEdit::multiline(&mut x.info.clone()).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).desired_rows(14));
    if ui.button(t("Copy")).clicked() {
        tasks::copy_text(&x.info);
    }
}

fn player_ui(ui: &mut egui::Ui, x: &mut PlayerTool, cfg: &mut Config) {
    ui.horizontal(|ui| {
        if ui.button(t("Open BTV recording...")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("BTShareX video", &["btv"]).pick_file() {
                match crate::codec::btv::Reader::open(&p) {
                    Ok(r) => {
                        x.reader = Some(r);
                        x.path = Some(p);
                        x.frame = 0;
                        x.shown = None;
                        x.error.clear();
                    }
                    Err(e) => x.error = e.to_string(),
                }
            }
        }
        if let Some(p) = x.path.clone() {
            let busy = x.export.is_some();
            if ui.add_enabled(!busy, egui::Button::new(t("Export MP4"))).clicked() {
                match crate::paths::find_ffmpeg(&cfg.general.ffmpeg_path) {
                    Some(ff) => {
                        let st = Arc::new(parking_lot::Mutex::new((0.0, t("Exporting...").to_string())));
                        let (s2, settings) = (st.clone(), cfg.record.clone());
                        let out = p.with_extension("mp4");
                        let src = p.clone();
                        std::thread::spawn(move || {
                            let r = crate::record::export_btv_to_video(&src, &out, &ff, &settings, &|f| s2.lock().0 = f);
                            *s2.lock() = (1.0, match r {
                                Ok(()) => tf("Saved {0}", &[&out.display().to_string()]),
                                Err(e) => e,
                            });
                        });
                        x.export = Some(st);
                    }
                    None => x.error = t("FFmpeg not found (Settings > Recording).").into(),
                }
            }
            if ui.add_enabled(!busy, egui::Button::new(t("Export GIF"))).clicked() {
                let st = Arc::new(parking_lot::Mutex::new((0.0, t("Exporting...").to_string())));
                let (s2, settings) = (st.clone(), cfg.record.clone());
                let out = p.with_extension("gif");
                std::thread::spawn(move || {
                    let r = crate::record::export_btv_to_gif(&p, &out, &settings, &|f| s2.lock().0 = f);
                    *s2.lock() = (1.0, match r {
                        Ok(()) => tf("Saved {0}", &[&out.display().to_string()]),
                        Err(e) => e,
                    });
                });
                x.export = Some(st);
            }
        }
    });
    if !x.error.is_empty() {
        ui.colored_label(Color32::LIGHT_RED, &x.error);
    }
    if let Some(st) = &x.export {
        let (p, msg) = st.lock().clone();
        ui.add(egui::ProgressBar::new(p).text(msg.clone()));
        if p >= 1.0 && !msg.starts_with(t("Exporting...")) {
            ui.label(msg);
            if ui.button(t("OK")).clicked() {
                x.export = None;
            }
        }
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    let Some(r) = &mut x.reader else {
        ui.label(t("BTV is BTShareX's own lossless screen video format. Open a recording to play it or convert it."));
        return;
    };
    let n = r.frames.len();
    if n == 0 {
        ui.label(t("This recording has no frames."));
        return;
    }
    let dur = r.duration_us();
    let size = x.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).map(|m| crate::paths::human_size(m.len())).unwrap_or_default();
    ui.label(format!("{} × {}   {} {}   {:.1} s   {}   {} {}", r.header.width, r.header.height, n, t("frames"), dur as f64 / 1e6, size, r.audio.len(), t("audio tracks")));
    if x.playing {
        let (t0, base) = *x.t_start.get_or_insert((Instant::now(), r.frames[x.frame].ts_us));
        let now = base + t0.elapsed().as_micros() as u64;
        if now > dur {
            x.playing = false;
            x.t_start = None;
        } else {
            x.frame = r.frame_at_time(now);
        }
        ui.ctx().request_repaint_after(Duration::from_millis(15));
    }
    if x.shown != Some(x.frame) {
        if let Ok(bgra) = r.frame(x.frame) {
            let mut rgba = bgra.to_vec();
            for p in rgba.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            let ci = egui::ColorImage::from_rgba_unmultiplied([r.header.width as usize, r.header.height as usize], &rgba);
            match &mut x.tex {
                Some(tx) => tx.set(ci, egui::TextureOptions::LINEAR),
                None => x.tex = Some(ui.ctx().load_texture("btv_player", ci, egui::TextureOptions::LINEAR)),
            }
            x.shown = Some(x.frame);
        }
    }
    ui.horizontal(|ui| {
        if super::icons::button(ui, if x.playing { super::icons::Ic::Pause } else { super::icons::Ic::Play }, t("Play / pause")).clicked() {
            x.playing = !x.playing;
            x.t_start = None;
        }
        let mut f = x.frame;
        if ui.add(egui::Slider::new(&mut f, 0..=n - 1).show_value(false)).changed() {
            x.frame = f;
            x.t_start = None;
        }
        ui.monospace(format!("{:.2}s", r.frames[x.frame].ts_us as f64 / 1e6));
    });
    if let Some(tx) = &x.tex {
        let sz = tx.size_vec2();
        let s = (ui.available_width() / sz.x).min(ui.available_height().max(200.0) / sz.y).min(1.0);
        ui.image((tx.id(), sz * s));
    }
}

// ------------------------------------------------------------------ recording UI

/// Floating control bar + region border while recording (both hidden from capture).
pub fn recording_ui(app: &mut App, ctx: &egui::Context) {
    let Some(rec) = &app.recording else { return };
    let ctl = rec.ctl.clone();
    let r = rec.region;
    let s = primary_scale();
    let started = rec.started;
    let countdown = rec.countdown_until;
    let output = rec.output;
    let bar_title = "BTShareX Recording";
    let (bw, bh) = (430.0, 44.0);
    let vs = platform::virtual_screen();
    let below = r.bottom() + 8 + (bh * s) as i32 <= vs.bottom();
    let bx = (r.x as f32 / s).max(vs.x as f32 / s);
    let by = if below { (r.bottom() + 8) as f32 / s } else { ((r.y - 8) as f32 / s - bh).max(vs.y as f32 / s) };
    let mut action: Option<&str> = None;
    ctx.show_viewport_immediate(ViewportId::from_hash_of(bar_title), ViewportBuilder::default().with_title(bar_title).with_decorations(false).with_always_on_top().with_taskbar(false).with_resizable(false).with_position([bx, by]).with_inner_size([bw, bh]), |ctx, _| {
        if let Some(h) = platform::find_window_exact(bar_title) {
            platform::set_exclude_from_capture(h, true);
        }
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_rgb(24, 24, 28)).inner_margin(6).stroke(egui::Stroke::new(1.0, Color32::from_rgb(220, 50, 50)))).show(ctx, |ui| {
            ui.horizontal_centered(|ui| {
                let finished_post = ctl.finished.load(Ordering::Relaxed);
                let status = ctl.status.lock().clone();
                if let Some(c) = countdown.filter(|c| *c > Instant::now()) {
                    let left = (c - Instant::now()).as_secs_f32().ceil();
                    ui.label(egui::RichText::new(tf("Starting in {0}...", &[&format!("{left:.0}")])).strong().color(super::theme::accent()));
                } else if ctl.stop.load(Ordering::Relaxed) && !finished_post {
                    let p = ctl.post_progress.load(Ordering::Relaxed) as f32 / 1000.0;
                    ui.add(egui::ProgressBar::new(p).desired_width(240.0).text(if status.is_empty() { t("Finishing...").to_string() } else { status }));
                } else {
                    let paused = ctl.pause.load(Ordering::Relaxed);
                    let dot = if paused || (started.elapsed().as_millis() / 500) % 2 == 0 { Color32::from_rgb(230, 50, 50) } else { Color32::from_rgb(120, 30, 30) };
                    super::icons::icon(ui, super::icons::Ic::Record, 16.0, dot);
                    let ms = ctl.elapsed_ms.load(Ordering::Relaxed);
                    ui.monospace(format!("{:02}:{:02}.{}", ms / 60000, (ms / 1000) % 60, (ms / 100) % 10));
                    ui.label(egui::RichText::new(format!("{} · {}×{} · {}f", output.label(), r.w, r.h, ctl.frames.load(Ordering::Relaxed))).small().weak());
                    if super::icons::button(ui, if paused { super::icons::Ic::Play } else { super::icons::Ic::Pause }, t("Pause / resume")).clicked() {
                        action = Some("pause");
                    }
                    if super::icons::button(ui, super::icons::Ic::Stop, t("Stop")).clicked() {
                        action = Some("stop");
                    }
                    if super::icons::button(ui, super::icons::Ic::Close, t("Discard")).clicked() {
                        action = Some("abort");
                    }
                }
            });
        });
    });
    // border (4 thin windows just outside the recorded area)
    if app.cfg.record.show_region_border {
        let edges = [Rect::new(r.x - 2, r.y - 2, r.w + 4, 2), Rect::new(r.x - 2, r.bottom(), r.w + 4, 2), Rect::new(r.x - 2, r.y, 2, r.h), Rect::new(r.right(), r.y, 2, r.h)];
        for (i, e) in edges.iter().enumerate() {
            let title = format!("BTShareX Border {i}");
            ctx.show_viewport_immediate(ViewportId::from_hash_of(&title), ViewportBuilder::default().with_title(title.clone()).with_decorations(false).with_always_on_top().with_taskbar(false).with_resizable(false).with_position([e.x as f32 / s, e.y as f32 / s]).with_inner_size([(e.w as f32 / s).max(1.0), (e.h as f32 / s).max(1.0)]).with_mouse_passthrough(true), |ctx, _| {
                if let Some(h) = platform::find_window_exact(&title) {
                    if platform::window_rect(h) != *e {
                        platform::set_window_rect(h, *e, true, true);
                        platform::set_exclude_from_capture(h, true);
                    }
                }
                egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_rgb(230, 50, 50))).show(ctx, |_| {});
            });
        }
    }
    match action {
        Some("pause") => {
            let p = !ctl.pause.load(Ordering::Relaxed);
            ctl.pause.store(p, Ordering::Relaxed);
        }
        Some("stop") => ctl.stop.store(true, Ordering::Relaxed),
        Some("abort") => {
            let confirm = !app.cfg.record.confirm_abort || rfd::MessageDialog::new().set_title("BTShareX").set_description(t("Discard this recording?")).set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes;
            if confirm {
                ctl.abort.store(true, Ordering::Relaxed);
            }
        }
        _ => {}
    }
}
