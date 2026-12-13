//! Main window. Keyboard-first: three tabs (Captures, Hotkeys, Settings) and a command
//! palette (Ctrl+K) that runs any action. Support and About are secondary pages.

use super::icons::{self, Ic};
use super::theme::{self, heading, tokens};
use super::video_preview::{Audio as PreviewAudio, Command as VideoCommand, VideoPreview};
use super::{tasks, App, TaskStatus};
use crate::config::{Action, Hotkey, Workflow};
use crate::history::HistoryItem;
use crate::i18n::{t, tf};
use crate::platform;
use egui::{Color32, RichText, Sense, Vec2};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

pub const AUTHOR: &str = "Emir Ali Sevik";
pub const IBAN: &str = "TR77 0082 9000 0949 1640 5602 51";
pub const RECIPIENT: &str = "EMIR ALI SEVIK";
/// Set this to your GitHub repository URL before publishing.
pub const REPO_URL: &str = "https://github.com/emiralisevik/BTShareX";
pub const SHAREX_URL: &str = "https://github.com/ShareX/ShareX";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Welcome,
    Captures,
    Hotkeys,
    Settings,
    Support,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Images,
    Videos,
    Uploads,
}

pub struct PagesState {
    pub search: String,
    filter: Filter,
    history: Option<(u64, Arc<[Arc<HistoryItem>]>)>,
    thumbnails: HashMap<String, Thumbnail>,
    loader: Option<ThumbnailLoader>,
    pub recording_hotkey: Option<u64>,
    donate: Option<(String, Option<crate::stickers::StickerAnim>, Instant)>,
    donate_tex: Option<egui::TextureHandle>,
    last_page: Option<Page>,
    pub expanded_workflow: Option<u64>,
    palette: Option<(String, usize)>,
    new_action: Action,
    lightbox: Option<Lightbox>,
}

struct Thumbnail {
    state: ThumbnailState,
    last_used: Instant,
}

enum ThumbnailState {
    Requested,
    Decoded(image::RgbaImage),
    Cached(Option<egui::TextureHandle>),
}

struct ThumbnailLoader {
    requests: crossbeam_channel::Sender<(String, bool)>,
    results: crossbeam_channel::Receiver<(String, Option<image::RgbaImage>)>,
}

impl ThumbnailLoader {
    fn start(ctx: &egui::Context) -> Option<Self> {
        let (requests, jobs) = crossbeam_channel::bounded::<(String, bool)>(8);
        let (done, results) = crossbeam_channel::bounded(8);
        let ctx = ctx.clone();
        std::thread::Builder::new().name("thumbs".into()).spawn(move || {
            // Keep a small compressed second tier for revisits after GPU texture eviction.
            let mut previews = std::collections::VecDeque::new();
            for (path, video) in jobs {
                let file = std::path::Path::new(&path);
                let img = if video {
                    video_thumbnail(file, &mut previews)
                } else {
                    crate::codec::load_image(file).ok().map(|img| tasks::make_thumb(&img, 160))
                };
                if done.send((path, img)).is_err() {
                    break;
                }
                ctx.request_repaint_of(egui::ViewportId::ROOT);
            }
        }).ok()?;
        Some(Self { requests, results })
    }
}

struct VideoThumbnail {
    path: PathBuf,
    modified: std::time::SystemTime,
    bytes: Vec<u8>,
}

fn video_thumbnail(path: &std::path::Path, cache: &mut std::collections::VecDeque<VideoThumbnail>) -> Option<image::RgbaImage> {
    let modified = path.metadata().ok().and_then(|meta| meta.modified().ok());
    if let Some(entry) = cache.iter().find(|entry| entry.path == path && Some(entry.modified) == modified) {
        return crate::codec::bti::decode(&entry.bytes).ok();
    }
    let image = super::video_preview::first_frame(path)?;
    if let Some(modified) = modified {
        if cache.len() >= 128 {
            cache.pop_front();
        }
        cache.push_back(VideoThumbnail { path: path.into(), modified, bytes: crate::codec::bti::encode(&image) });
    }
    Some(image)
}

/// Gallery preview: the capture zooms from its row to the middle of the window.
pub struct Lightbox {
    item: HistoryItem,
    from: egui::Rect,
    opened: Instant,
    closing: Option<Instant>,
    media: LightboxMedia,
}

enum LightboxMedia {
    Image {
        thumb: Option<egui::TextureHandle>,
        full: Arc<Mutex<Option<image::RgbaImage>>>,
        tex: Option<egui::TextureHandle>,
    },
    Video(VideoPreview),
}

impl Default for PagesState {
    fn default() -> Self {
        PagesState {
            search: String::new(),
            filter: Filter::All,
            history: None,
            thumbnails: HashMap::new(),
            loader: None,
            recording_hotkey: None,
            donate: None,
            donate_tex: None,
            last_page: None,
            expanded_workflow: None,
            palette: None,
            new_action: Action::RectangleRegion,
            lightbox: None,
        }
    }
}

impl PagesState {
    /// Frees everything that is only needed while the window is visible.
    pub fn release_memory(&mut self) {
        self.loader = None;
        self.thumbnails = HashMap::new();
        self.donate = None;
        self.donate_tex = None;
        self.lightbox = None;
        self.history = None;
    }

    fn receive_thumbnails(&mut self) {
        if let Some(loader) = &self.loader {
            for (path, image) in loader.results.try_iter() {
                if let Some(thumb) = self.thumbnails.get_mut(&path) {
                    thumb.state = image.map_or(ThumbnailState::Cached(None), ThumbnailState::Decoded);
                }
            }
        }
    }

    fn thumb(&mut self, ctx: &egui::Context, path: &str, video: bool) -> Option<egui::TextureHandle> {
        let now = Instant::now();
        if let Some(thumb) = self.thumbnails.get_mut(path) {
            thumb.last_used = now;
            if let ThumbnailState::Decoded(img) = &thumb.state {
                let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                let texture = ctx.load_texture(format!("thumb-{path}"), ci, egui::TextureOptions::LINEAR);
                thumb.state = ThumbnailState::Cached(Some(texture));
            }
            return match &thumb.state {
                ThumbnailState::Cached(texture) => texture.clone(),
                _ => None,
            };
        }
        if self.loader.is_none() {
            self.loader = ThumbnailLoader::start(ctx);
        }
        if self.loader.as_ref()?.requests.try_send((path.to_string(), video)).is_ok() {
            self.thumbnails.insert(path.to_string(), Thumbnail { state: ThumbnailState::Requested, last_used: now });
        }
        None
    }

    fn trim_thumbnail_cache(&mut self, visible_rows: usize) {
        let limit = 96.max(visible_rows);
        if self.thumbnails.len() <= limit {
            return;
        }
        let mut candidates: Vec<_> = self.thumbnails.iter()
            .filter(|(_, thumb)| !matches!(thumb.state, ThumbnailState::Requested))
            .map(|(path, thumb)| (thumb.last_used, path.clone()))
            .collect();
        let excess = candidates.len().saturating_sub(limit);
        if excess == 0 {
            return;
        }
        candidates.sort_unstable_by_key(|(last_used, _)| *last_used);
        for (_, path) in candidates.into_iter().take(excess) {
            self.thumbnails.remove(&path);
        }
    }
}

// ------------------------------------------------------------------ shell

fn tab(ui: &mut egui::Ui, active: bool, label: &str) -> egui::Response {
    let tk = tokens(ui.ctx());
    let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(13.5), if active { tk.text } else { tk.muted });
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 46.0), Sense::click());
    let col = if active { tk.text } else if resp.hovered() { tk.text } else { tk.muted };
    ui.painter().galley(egui::pos2(rect.min.x + 10.0, rect.center().y - galley.size().y / 2.0), galley, col);
    if active {
        ui.painter().hline(rect.min.x + 10.0..=rect.max.x - 10.0, rect.max.y - 1.5, egui::Stroke::new(2.0, tk.text));
    }
    resp
}

pub fn main_ui(app: &mut App, ctx: &egui::Context) {
    let tk = tokens(ctx);
    // drag & drop onto the window uploads files
    let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
    for f in dropped {
        let job = app.job(None, &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
        std::thread::spawn(move || tasks::run_file_job(job, f, false));
    }
    // window shortcuts
    if !app.settings_state.developer_warning {
        let (pal, k1, k2, k3) = ctx.input(|i| (i.modifiers.command && i.key_pressed(egui::Key::K), i.modifiers.command && i.key_pressed(egui::Key::Num1), i.modifiers.command && i.key_pressed(egui::Key::Num2), i.modifiers.command && i.key_pressed(egui::Key::Num3)));
        if pal {
            app.pages_state.palette = Some((String::new(), 0));
        }
        if k1 {
            app.page = Page::Captures;
        }
        if k2 {
            app.page = Page::Hotkeys;
        }
        if k3 {
            app.page = Page::Settings;
        }
    }

    egui::TopBottomPanel::top("header").exact_height(46.0).frame(egui::Frame::default().fill(tk.panel).inner_margin(egui::Margin::symmetric(14, 0)).stroke(egui::Stroke::new(1.0, tk.border))).show(ctx, |ui| {
        ui.horizontal_centered(|ui| {
            let logo = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("logo_tex")));
            let logo = logo.unwrap_or_else(|| {
                let tx = ui.ctx().load_texture("logo", egui::ColorImage::from_rgba_unmultiplied([64, 64], &crate::icon::emblem_rgba(64, false)), egui::TextureOptions::LINEAR);
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("logo_tex"), tx.clone()));
                tx
            });
            let emblem = ui.image((logo.id(), Vec2::splat(20.0)));
            // wordmark centred on the icon's vertical centre
            let g = ui.painter().layout_no_wrap("BTShareX".into(), egui::FontId::new(17.0, theme::serif()), tk.text);
            let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x + 4.0, 20.0), egui::Sense::hover());
            ui.painter().galley(egui::pos2(r.min.x + 4.0, emblem.rect.center().y - g.mesh_bounds.center().y), g, tk.text);
            ui.add_space(14.0);
            ui.spacing_mut().item_spacing.x = 0.0;
            for (p, label) in [(Page::Captures, t("Captures")), (Page::Hotkeys, t("Hotkeys")), (Page::Settings, t("Settings"))] {
                if tab(ui, app.page == p, label).clicked() {
                    app.page = p;
                }
            }
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if icons::button(ui, Ic::Heart, t("Support BTShareX")).clicked() {
                    app.page = Page::Support;
                }
                // command palette launcher
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(210.0, 28.0), Sense::click());
                ui.painter().rect(rect, 6.0, if resp.hovered() { tk.hover } else { tk.surface }, egui::Stroke::new(1.0, tk.border), egui::StrokeKind::Inside);
                icons::paint(ui, egui::Rect::from_min_size(rect.min + Vec2::new(8.0, 6.0), Vec2::splat(16.0)), Ic::Search, tk.muted);
                ui.painter().text(rect.min + Vec2::new(30.0, 14.0), egui::Align2::LEFT_CENTER, t("Run an action"), egui::FontId::proportional(12.5), tk.muted);
                ui.painter().text(rect.right_center() - Vec2::new(8.0, 0.0), egui::Align2::RIGHT_CENTER, "Ctrl K", egui::FontId::monospace(10.5), tk.faint);
                if resp.clicked() {
                    app.pages_state.palette = Some((String::new(), 0));
                }
                if let Some(ms) = app.recording.as_ref().map(|r| r.ctl.elapsed_ms.load(std::sync::atomic::Ordering::Relaxed)) {
                    ui.add_space(6.0);
                    if icons::button(ui, Ic::Stop, t("Stop recording")).clicked() {
                        app.stop_recording();
                    }
                    theme::tag(ui, &format!("{} {:02}:{:02}", t("Rec"), ms / 60000, (ms / 1000) % 60), tk.red);
                }
            });
        });
    });
    egui::CentralPanel::default().frame(egui::Frame::default().fill(tk.canvas).inner_margin(egui::Margin::symmetric(22, 16))).show(ctx, |ui| {
        let entering = app.pages_state.last_page != Some(app.page);
        app.pages_state.last_page = Some(app.page);
        match app.page {
            Page::Welcome => welcome(app, ui),
            Page::Captures => captures(app, ui),
            Page::Hotkeys => hotkeys(app, ui),
            Page::Settings => super::settings::settings_ui(app, ui),
            Page::Support => support(app, ui, entering),
        }
    });
    super::settings::draw_debug_hud(app, ctx);
    if app.page == Page::Captures {
        lightbox(app, ctx);
    } else {
        app.pages_state.lightbox = None;
    }
    palette(app, ctx);
    super::settings::show_developer_warning(app, ctx);
}

// ------------------------------------------------------------------ command palette

fn palette(app: &mut App, ctx: &egui::Context) {
    let Some((mut query, mut sel)) = app.pages_state.palette.take() else { return };
    let tk = tokens(ctx);
    let (up, down, enter, esc) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowUp), i.key_pressed(egui::Key::ArrowDown), i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
    let mut run: Option<Action> = None;
    let mut developer = false;
    let mut close = esc;
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new("palette_dim")).fixed_pos(screen.min).order(egui::Order::Middle).show(ctx, |ui| {
        let r = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(if tk.dark { 110 } else { 50 }));
        if r.clicked() {
            close = true;
        }
    });
    egui::Area::new(egui::Id::new("palette")).fixed_pos(egui::pos2(screen.center().x - 230.0, screen.min.y + 70.0)).order(egui::Order::Foreground).show(ctx, |ui| {
        egui::Frame::default().fill(tk.surface).stroke(egui::Stroke::new(1.0, tk.border)).corner_radius(10).inner_margin(8).shadow(ctx.style().visuals.popup_shadow).show(ui, |ui| {
            ui.set_width(460.0);
            ui.horizontal(|ui| {
                icons::icon(ui, Ic::Search, 18.0, tk.muted);
                let r = ui.add(egui::TextEdit::singleline(&mut query).frame(false).hint_text(t("Type an action, e.g. \"record\" or \"color\"")).desired_width(f32::INFINITY).font(egui::FontId::proportional(14.0)));
                r.request_focus();
                if r.changed() {
                    sel = 0;
                }
            });
            if query.trim() == "DEV" {
                developer = true;
                return;
            }
            let q = query.to_lowercase();
            let matches: Vec<Action> = Action::ALL.iter().skip(1).copied()
                .filter(|a| q.is_empty() || t(a.label()).to_lowercase().contains(&q) || a.label().to_lowercase().contains(&q) || t(a.category()).to_lowercase().contains(&q))
                .take(9)
                .collect();
            sel = sel.min(matches.len().saturating_sub(1));
            if down {
                sel = (sel + 1).min(matches.len().saturating_sub(1));
            }
            if up {
                sel = sel.saturating_sub(1);
            }
            theme::divider(ui);
            for (i, a) in matches.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::click());
                if i == sel || resp.hovered() {
                    ui.painter().rect_filled(rect, 6.0, tk.hover);
                }
                icons::paint(ui, egui::Rect::from_min_size(rect.min + Vec2::new(8.0, 8.0), Vec2::splat(16.0)), action_icon(*a), tk.muted);
                ui.painter().text(rect.min + Vec2::new(34.0, 16.0), egui::Align2::LEFT_CENTER, t(a.label()), egui::FontId::proportional(13.0), tk.text);
                let hk = app.cfg.workflows.iter().find(|w| w.action == *a && w.hotkey.is_set()).map(|w| w.hotkey.to_string()).unwrap_or_else(|| t(a.category()).to_string());
                ui.painter().text(rect.right_center() - Vec2::new(10.0, 0.0), egui::Align2::RIGHT_CENTER, hk, egui::FontId::monospace(10.5), tk.faint);
                if resp.clicked() {
                    run = Some(*a);
                }
            }
            if matches.is_empty() {
                ui.label(RichText::new(t("No matching action")).color(tk.muted));
            }
            if enter {
                run = matches.get(sel).copied();
            }
        });
    });
    if close {
        return;
    }
    if developer {
        super::settings::open_developer_options(app, ctx);
    } else if let Some(a) = run {
        app.run_action(ctx, a, None);
    } else {
        app.pages_state.palette = Some((query, sel));
    }
}

/// Image icon for an action.
pub fn action_icon(a: Action) -> Ic {
    use Action::*;
    match a {
        FileUpload | DragDropUpload => Ic::Upload,
        FolderUpload => Ic::Folder,
        ClipboardUpload | ClipboardUploadWithContentViewer | ClipboardViewer => Ic::Clipboard,
        UploadText => Ic::Text,
        UploadURL | ShortenURL => Ic::Link,
        StopUploads | StopScreenRecording => Ic::Stop,
        PrintScreen | ActiveMonitor | MonitorTest | ScreenTearingTest => Ic::Monitor,
        ActiveWindow | CustomWindow | BorderlessWindow | ActiveWindowBorderless => Ic::Window,
        RectangleRegion | RectangleLight | RectangleTransparent | CustomRegion | LastRegion | DelayedRegion => Ic::Region,
        ScrollingCapture => Ic::Scroll,
        AutoCapture | StartAutoCapture | StopAutoCapture => Ic::Clock,
        TextCapture | OCR => Ic::Ocr,
        ScreenRecorder | ScreenRecorderActiveWindow | ScreenRecorderCustomRegion | StartScreenRecorder | ScreenRecorderLossless => Ic::Record,
        ScreenRecorderGIF | ScreenRecorderGIFActiveWindow | ScreenRecorderGIFCustomRegion | StartScreenRecorderGIF => Ic::Film,
        InstantReplaySave => Ic::Replay,
        PauseScreenRecording => Ic::Pause,
        AbortScreenRecording => Ic::Close,
        ColorPicker | ScreenColorPicker => Ic::Dropper,
        Ruler => Ic::Ruler,
        PinToScreen | PinToScreenFromScreen | PinToScreenFromClipboard | PinToScreenFromFile | PinToScreenCloseAll => Ic::Pin,
        ImageEditor => Ic::Pencil,
        ImageBeautifier | AnalyzeImage => Ic::Sparkle,
        ImageEffects => Ic::Wand,
        ImageViewer | ImageThumbnailer | OpenImageHistory => Ic::Image,
        ImageCombiner => Ic::Grid,
        ImageSplitter => Ic::Split,
        ImageConverter | VideoConverter => Ic::Swap,
        VideoThumbnailer | VideoPlayer => Ic::Video,
        QRCode | QRCodeDecodeFromScreen | QRCodeScanRegion => Ic::Qr,
        HashCheck => Ic::Hash,
        Metadata | StripMetadata => Ic::Info,
        IndexFolder => Ic::List,
        ActiveWindowTopMost => Ic::Layers,
        InspectWindow => Ic::Eye,
        DisableHotkeys => Ic::Keyboard,
        OpenMainWindow => Ic::Window,
        OpenScreenshotsFolder => Ic::Folder,
        OpenHistory => Ic::Clock,
        ToggleActionsToolbar | ToggleTrayMenu => Ic::Command,
        OpenSettings => Ic::Gear,
        ExitShareX => Ic::Exit,
        None => Ic::More,
    }
}

// ------------------------------------------------------------------ captures

fn segmented(ui: &mut egui::Ui, cur: &mut Filter, items: &[(Filter, &str)]) -> bool {
    let tk = tokens(ui.ctx());
    let mut changed = false;
    egui::Frame::default().fill(tk.hover).corner_radius(7).inner_margin(2).show(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal(|ui| {
            for (f, label) in items {
                let on = *cur == *f;
                let galley = ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(12.5), if on { tk.text } else { tk.muted });
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 22.0, 24.0), Sense::click());
                if on {
                    ui.painter().rect(rect, 5.0, tk.surface, egui::Stroke::new(1.0, tk.border), egui::StrokeKind::Inside);
                }
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, if on || resp.hovered() { tk.text } else { tk.muted });
                if resp.clicked() && !on {
                    *cur = *f;
                    changed = true;
                }
            }
        });
    });
    changed
}

fn item_matches(it: &HistoryItem, f: Filter) -> bool {
    match f {
        Filter::All => true,
        Filter::Images => it.is_image(),
        Filter::Videos => it.is_video(),
        Filter::Uploads => !it.url.is_empty(),
    }
}

fn friendly_time(rfc: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(rfc) else { return rfc.to_string() };
    let t = t.with_timezone(&chrono::Local);
    let now = chrono::Local::now();
    if t.date_naive() == now.date_naive() {
        format!("{} {}", crate::i18n::t("Today"), t.format("%H:%M"))
    } else if (now.date_naive() - t.date_naive()).num_days() == 1 {
        format!("{} {}", crate::i18n::t("Yesterday"), t.format("%H:%M"))
    } else {
        t.format("%d %b %Y %H:%M").to_string()
    }
}

fn captures(app: &mut App, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        let mut f = app.pages_state.filter;
        if segmented(ui, &mut f, &[(Filter::All, t("All")), (Filter::Images, t("Images")), (Filter::Videos, t("Videos")), (Filter::Uploads, t("Uploads"))]) {
            app.pages_state.filter = f;
            app.pages_state.history = None;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::button(ui, Ic::Folder, t("Open screenshots folder")).clicked() {
                app.run_action(&ctx, Action::OpenScreenshotsFolder, None);
            }
            let r = ui.add(egui::TextEdit::singleline(&mut app.pages_state.search).hint_text(t("Search")).desired_width(180.0));
            if r.changed() {
                app.pages_state.history = None;
            }
        });
    });
    ui.add_space(10.0);
    // active jobs
    let active: Vec<super::TaskInfo> = app.tasks.iter().filter(|t| t.status == TaskStatus::Working || (t.status == TaskStatus::Failed && t.time.len() > 0)).take(5).cloned().collect();
    for task in &active {
        task_row(app, ui, task);
    }
    if !active.is_empty() {
        ui.add_space(4.0);
    }
    let revision = app.pages_state.history.as_ref().map(|(revision, _)| *revision);
    if let Some(history) = app.history.list_if_changed(revision, &app.pages_state.search, |item| item_matches(item, app.pages_state.filter)) {
        app.pages_state.history = Some(history);
    }
    let items = app.pages_state.history.as_ref().map(|(_, rows)| rows.clone()).unwrap_or_default();
    app.pages_state.receive_thumbnails();
    if items.is_empty() && active.is_empty() {
        empty_state(app, ui);
        return;
    }
    let mut remove: Option<u64> = None;
    let row_h = 56.0;
    let mut visible_rows = 0;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, row_h, items.len(), |ui, range| {
        visible_rows = range.len();
        for it in &items[range] {
            if history_row(app, ui, it, &ctx, row_h) {
                remove = Some(it.id);
            }
        }
    });
    app.pages_state.trim_thumbnail_cache(visible_rows);
    if let Some(id) = remove {
        app.history.remove(id);
        ctx.request_repaint();
    }
}

fn empty_state(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    ui.add_space(30.0);
    ui.vertical_centered(|ui| {
        ui.label(heading(t("Nothing captured yet"), 26.0).color(tk.text));
        ui.add_space(4.0);
        ui.label(RichText::new(t("BTShareX lives in your tray. Use a hotkey from anywhere:")).color(tk.muted));
    });
    ui.add_space(18.0);
    let ws: Vec<Workflow> = app.cfg.workflows.iter().filter(|w| w.enabled && w.hotkey.is_set()).take(7).cloned().collect();
    let width = 420.0;
    ui.vertical_centered(|ui| {
        ui.set_max_width(width);
        for w in ws {
            ui.horizontal(|ui| {
                ui.set_width(width);
                icons::icon(ui, action_icon(w.action), 16.0, tk.muted);
                ui.label(RichText::new(w.title()).color(tk.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| theme::keycaps(ui, &w.hotkey));
            });
            theme::divider(ui);
        }
        ui.add_space(10.0);
        if ui.link(t("Change hotkeys")).clicked() {
            app.page = Page::Hotkeys;
        }
        ui.add_space(4.0);
        ui.label(RichText::new(t("Tip: drop files on this window to upload them.")).color(tk.faint).small());
    });
}

fn row_frame(ui: &mut egui::Ui, h: f32) -> (egui::Rect, egui::Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    let tk = tokens(ui.ctx());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6.0, tk.hover);
    }
    ui.painter().hline(rect.x_range(), rect.max.y - 0.5, egui::Stroke::new(1.0, tk.border));
    (rect, resp)
}

/// Returns true when the item should be removed from history.
fn history_row(app: &mut App, ui: &mut egui::Ui, it: &HistoryItem, ctx: &egui::Context, h: f32) -> bool {
    let tk = tokens(ctx);
    let (rect, resp) = row_frame(ui, h);
    let thumb_rect = egui::Rect::from_min_size(rect.min + Vec2::new(6.0, 8.0), Vec2::new(64.0, h - 16.0));
    ui.painter().rect(thumb_rect, 4.0, tk.surface, egui::Stroke::new(1.0, tk.border), egui::StrokeKind::Inside);
    let file_exists = !it.file_path.is_empty() && std::path::Path::new(&it.file_path).exists();
    let video = it.is_video();
    let tex = if (video || it.is_image()) && file_exists { app.pages_state.thumb(ctx, &it.file_path, video) } else { None };
    match tex.clone() {
        Some(tx) => {
            let sz = tx.size_vec2();
            let s = (thumb_rect.width() / sz.x).min(thumb_rect.height() / sz.y);
            ui.painter().image(tx.id(), egui::Rect::from_center_size(thumb_rect.center(), sz * s), egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        None => {
            let ic = if video { Ic::Video } else if it.is_image() { Ic::Image } else if it.file_path.is_empty() { Ic::Link } else { Ic::File };
            icons::paint(ui, egui::Rect::from_center_size(thumb_rect.center(), Vec2::splat(18.0)), ic, tk.faint);
        }
    }
    let x = thumb_rect.max.x + 12.0;
    let name = if it.file_name.is_empty() { it.best_url().to_string() } else { it.file_name.clone() };
    ui.painter().text(egui::pos2(x, rect.min.y + 19.0), egui::Align2::LEFT_CENTER, name.chars().take(70).collect::<String>(), egui::FontId::proportional(13.0), tk.text);
    let mut meta = Vec::new();
    if it.width > 0 {
        meta.push(format!("{} × {}", it.width, it.height));
    }
    if it.size > 0 {
        meta.push(crate::paths::human_size(it.size));
    }
    meta.push(friendly_time(&it.time));
    if !it.host.is_empty() {
        meta.push(it.host.clone());
    }
    ui.painter().text(egui::pos2(x, rect.min.y + 38.0), egui::Align2::LEFT_CENTER, meta.join("  ·  "), egui::FontId::proportional(11.5), tk.muted);
    // status tag / hover actions
    let mut remove = false;
    let right = rect.max.x - 8.0;
    if resp.hovered() || resp.context_menu_opened() {
        let mut bx = right - 28.0;
        let mut btn = |ui: &mut egui::Ui, ic: Ic, tip: &str| -> bool {
            let r = egui::Rect::from_min_size(egui::pos2(bx, rect.center().y - 14.0), Vec2::splat(28.0));
            bx -= 30.0;
            let rr = ui.interact(r, ui.id().with((it.id, tip)), Sense::click());
            if rr.hovered() {
                ui.painter().rect_filled(r, 6.0, tk.surface);
            }
            icons::paint(ui, r.shrink(6.0), ic, if rr.hovered() { tk.text } else { tk.muted });
            rr.on_hover_text(tip).clicked()
        };
        if !it.url.is_empty() && btn(ui, Ic::Link, t("Copy link")) {
            tasks::copy_text(it.best_url());
        }
        if file_exists && btn(ui, Ic::Copy, t("Copy file")) {
            let _ = platform::clipboard_set_files(&[PathBuf::from(&it.file_path)]);
        }
        if file_exists && btn(ui, Ic::Folder, t("Show in folder")) {
            platform::show_in_explorer(std::path::Path::new(&it.file_path));
        }
    } else {
        let (label, col) = if !it.url.is_empty() { (t("Uploaded"), tk.blue) } else if file_exists { (t("Saved"), tk.green) } else { (t("Missing"), tk.red) };
        let galley = ui.painter().layout_no_wrap(label.to_uppercase(), egui::FontId::proportional(10.0), col.1);
        let tr = egui::Rect::from_min_size(egui::pos2(right - galley.size().x - 12.0, rect.center().y - 9.0), galley.size() + Vec2::new(12.0, 6.0));
        ui.painter().rect_filled(tr, 9.0, col.0);
        ui.painter().galley(tr.min + Vec2::new(6.0, 3.0), galley, col.1);
    }
    if resp.clicked() && file_exists && (video || it.is_image()) {
        let media = if video {
            LightboxMedia::Video(VideoPreview::open(PathBuf::from(&it.file_path), ctx))
        } else {
            let full = Arc::new(Mutex::new(None));
            let (f2, path, c2) = (full.clone(), it.file_path.clone(), ctx.clone());
            std::thread::spawn(move || {
                if let Ok(img) = crate::codec::load_image(std::path::Path::new(&path)) {
                    *f2.lock() = Some(tasks::make_thumb(&img, 2400));
                    c2.request_repaint_of(egui::ViewportId::ROOT);
                }
            });
            LightboxMedia::Image { thumb: tex, full, tex: None }
        };
        app.pages_state.lightbox = Some(Lightbox { item: it.clone(), from: thumb_rect, opened: Instant::now(), closing: None, media });
    }
    if resp.double_clicked() {
        if file_exists {
            if !it.is_image() && !video {
                platform::open_path(std::path::Path::new(&it.file_path));
            }
        } else if !it.url.is_empty() {
            platform::open_url(it.best_url());
        }
    }
    resp.context_menu(|ui| remove = history_menu(app, ui, it));
    remove
}

fn task_row(app: &mut App, ui: &mut egui::Ui, task: &super::TaskInfo) {
    let tk = tokens(ui.ctx());
    let (rect, resp) = row_frame(ui, 44.0);
    let ic = match task.kind.as_str() {
        "Video" => Ic::Video,
        "Text" => Ic::Text,
        "URL" => Ic::Link,
        "Image" => Ic::Image,
        _ => Ic::File,
    };
    icons::paint(ui, egui::Rect::from_min_size(rect.min + Vec2::new(10.0, 13.0), Vec2::splat(18.0)), ic, tk.muted);
    let name = task.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| task.title.clone());
    ui.painter().text(rect.min + Vec2::new(40.0, 15.0), egui::Align2::LEFT_CENTER, name.chars().take(60).collect::<String>(), egui::FontId::proportional(13.0), tk.text);
    let (msg, col) = match task.status {
        TaskStatus::Working => (if task.message.is_empty() { format!("{:.0}%", task.progress * 100.0) } else { task.message.clone() }, tk.amber),
        TaskStatus::Failed => (task.error.clone(), tk.red),
        TaskStatus::Completed => (task.url.clone(), tk.green),
        TaskStatus::Stopped => (t("Cancelled").to_string(), (tk.hover, tk.muted)),
    };
    ui.painter().text(rect.min + Vec2::new(40.0, 32.0), egui::Align2::LEFT_CENTER, msg.chars().take(90).collect::<String>(), egui::FontId::proportional(11.5), col.1);
    if task.status == TaskStatus::Working {
        let w = 120.0;
        let bar = egui::Rect::from_min_size(egui::pos2(rect.max.x - w - 12.0, rect.center().y - 2.0), Vec2::new(w, 4.0));
        ui.painter().rect_filled(bar, 2.0, tk.border);
        ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, Vec2::new(w * task.progress.clamp(0.04, 1.0), 4.0)), 2.0, tk.amber.1);
    }
    resp.context_menu(|ui| {
        if task.status == TaskStatus::Working && ui.button(t("Stop")).clicked() {
            if let Some(c) = app.ui.cancels.lock().get(&task.id) {
                c.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            ui.close_menu();
        }
        if ui.button(t("Dismiss")).clicked() {
            app.tasks.retain(|x| x.id != task.id);
            ui.close_menu();
        }
    });
}

/// Returns true when the item should be removed.
fn history_menu(app: &mut App, ui: &mut egui::Ui, it: &HistoryItem) -> bool {
    let f = PathBuf::from(&it.file_path);
    if !it.file_path.is_empty() && f.exists() {
        if ui.button(t("Open")).clicked() {
            platform::open_path(&f);
            ui.close_menu();
        }
        if ui.button(t("Show in folder")).clicked() {
            platform::show_in_explorer(&f);
            ui.close_menu();
        }
        if ui.button(t("Copy file")).clicked() {
            let _ = platform::clipboard_set_files(&[f.clone()]);
            ui.close_menu();
        }
        if it.is_image() {
            if ui.button(t("Copy image")).clicked() {
                if let Ok(img) = crate::codec::load_image(&f) {
                    let _ = tasks::copy_image_to_clipboard(&img);
                }
                ui.close_menu();
            }
            if ui.button(t("Edit")).clicked() {
                if let Ok(img) = crate::codec::load_image(&f) {
                    app.open_editor(img, t("Image editor"), None, None);
                }
                ui.close_menu();
            }
            if ui.button(t("Pin to screen")).clicked() {
                if let Ok(img) = crate::codec::load_image(&f) {
                    app.wins.add_pin(img, &app.cfg);
                }
                ui.close_menu();
            }
        }
        if ui.button(t("Upload")).clicked() {
            let job = app.job(None, &it.file_name);
            std::thread::spawn(move || tasks::run_file_job(job, f.clone(), false));
            ui.close_menu();
        }
        ui.separator();
    }
    if !it.url.is_empty() {
        if ui.button(t("Open link")).clicked() {
            platform::open_url(it.best_url());
            ui.close_menu();
        }
        if ui.button(t("Copy link")).clicked() {
            tasks::copy_text(it.best_url());
            ui.close_menu();
        }
        if ui.button(t("Show QR code")).clicked() {
            app.wins.add_tool(super::windows::ToolKind::Qr(Box::new(crate::tools::qr::QrTool::with_text(it.best_url().to_string()))));
            ui.close_menu();
        }
        if !it.deletion_url.is_empty() && ui.button(t("Open deletion link")).clicked() {
            platform::open_url(&it.deletion_url);
            ui.close_menu();
        }
        ui.separator();
    }
    let mut rm = false;
    if ui.button(t("Remove from list")).clicked() {
        rm = true;
        ui.close_menu();
    }
    rm
}

// ------------------------------------------------------------------ hotkeys

fn hotkeys(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(heading(t("Hotkeys"), 24.0).color(tk.text));
            ui.label(RichText::new(t("They work anywhere, even with this window closed. Click a key combination to change it.")).color(tk.muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut paused = app.cfg.general.hotkeys_disabled;
            if ui.checkbox(&mut paused, t("Pause all")).changed() {
                app.cfg.general.hotkeys_disabled = paused;
                app.apply_hotkeys();
                app.mark_dirty();
            }
        });
    });
    ui.add_space(12.0);
    // rebinding polls the real keyboard so PrintScreen etc. work
    if let Some(id) = app.pages_state.recording_hotkey {
        if let Some(hk) = crate::hotkeys::poll_pressed_hotkey() {
            if let Some(w) = app.cfg.workflows.iter_mut().find(|w| w.id == id) {
                w.hotkey = if hk.vk == 0x1B { Hotkey::default() } else { hk };
            }
            app.pages_state.recording_hotkey = None;
            app.apply_hotkeys();
            app.mark_dirty();
        }
        ui.ctx().request_repaint();
    }
    let failed = app.hotkeys_failed();
    let mut delete: Option<u64> = None;
    let mut dup: Option<u64> = None;
    let mut run: Option<(Action, u64)> = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let ids: Vec<u64> = app.cfg.workflows.iter().map(|w| w.id).collect();
        for id in ids {
            let recording = app.pages_state.recording_hotkey == Some(id);
            let expanded = app.pages_state.expanded_workflow == Some(id);
            let Some(w) = app.cfg.workflows.iter_mut().find(|w| w.id == id) else { continue };
            ui.horizontal(|ui| {
                ui.set_min_height(40.0);
                ui.checkbox(&mut w.enabled, "");
                icons::icon(ui, action_icon(w.action), 18.0, if w.enabled { tk.text } else { tk.faint });
                ui.vertical(|ui| {
                    ui.add_space(2.0);
                    egui::ComboBox::from_id_salt(("wf_action", id)).width(260.0).selected_text(t(w.action.label())).show_ui(ui, |ui| {
                        let mut last = "";
                        for a in Action::ALL.iter().skip(1) {
                            if a.category() != last {
                                last = a.category();
                                ui.label(RichText::new(t(last).to_uppercase()).size(10.0).color(tk.faint));
                            }
                            ui.selectable_value(&mut w.action, *a, t(a.label()));
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_image_button(egui::Image::new((icons::texture(ui.ctx(), Ic::More).id(), Vec2::splat(16.0))).tint(tk.muted), |ui| {
                        if ui.button(t("Run now")).clicked() {
                            run = Some((w.action, id));
                            ui.close_menu();
                        }
                        if ui.button(if expanded { t("Hide task settings") } else { t("Task settings for this hotkey") }).clicked() {
                            app.pages_state.expanded_workflow = if expanded { None } else { Some(id) };
                            ui.close_menu();
                        }
                        if ui.button(t("Duplicate")).clicked() {
                            dup = Some(id);
                            ui.close_menu();
                        }
                        if ui.button(t("Clear keys")).clicked() {
                            w.hotkey = Hotkey::default();
                            ui.close_menu();
                        }
                        if ui.button(t("Delete")).clicked() {
                            delete = Some(id);
                            ui.close_menu();
                        }
                    });
                    // key caps (click to rebind)
                    let resp = ui
                        .scope(|ui| {
                            if recording {
                                theme::tag(ui, t("Press keys · Esc clears"), tk.blue);
                            } else if failed.contains(&id) {
                                ui.horizontal(|ui| {
                                    theme::keycaps(ui, &w.hotkey);
                                    theme::tag(ui, t("In use"), tk.red);
                                });
                            } else {
                                theme::keycaps(ui, &w.hotkey);
                            }
                        })
                        .response
                        .interact(Sense::click())
                        .on_hover_text(t("Click, then press the new combination"));
                    if resp.clicked() {
                        app.pages_state.recording_hotkey = Some(id);
                    }
                    if !w.description.is_empty() {
                        ui.label(RichText::new(&w.description).color(tk.muted).small());
                    }
                });
            });
            if expanded {
                workflow_overrides(ui, w);
            }
            theme::divider(ui);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("new_hotkey_action").width(240.0).selected_text(t(app.pages_state.new_action.label())).show_ui(ui, |ui| {
                for a in Action::ALL.iter().skip(1) {
                    ui.selectable_value(&mut app.pages_state.new_action, *a, t(a.label()));
                }
            });
            if icons::labeled(ui, Ic::Plus, t("Add hotkey")).clicked() {
                let w = Workflow { action: app.pages_state.new_action, ..Default::default() };
                app.pages_state.recording_hotkey = Some(w.id);
                app.cfg.workflows.push(w);
                app.mark_dirty();
            }
        });
    });
    if let Some(id) = delete {
        app.cfg.workflows.retain(|w| w.id != id);
        app.apply_hotkeys();
        app.mark_dirty();
    }
    if let Some(id) = dup {
        if let Some(w) = app.cfg.workflows.iter().find(|w| w.id == id).cloned() {
            app.cfg.workflows.push(Workflow { id: rand::random(), hotkey: Hotkey::default(), ..w });
            app.mark_dirty();
        }
    }
    if let Some((a, id)) = run {
        let ctx = ui.ctx().clone();
        app.run_action(&ctx, a, Some(id));
    }
}

fn workflow_overrides(ui: &mut egui::Ui, w: &mut Workflow) {
    let tk = tokens(ui.ctx());
    ui.indent(("ov", w.id), |ui| {
        ui.add(egui::TextEdit::singleline(&mut w.description).hint_text(t("Name (optional)")).desired_width(260.0));
        let o = &mut w.overrides;
        ui.checkbox(&mut o.enabled, t("Use its own steps instead of the defaults"));
        if !o.enabled {
            return;
        }
        ui.columns(2, |c| {
            c[0].label(RichText::new(t("After capture")).color(tk.muted).small());
            for task in crate::config::AfterCaptureTask::ALL {
                let mut on = o.after_capture.contains(task);
                if c[0].checkbox(&mut on, t(task.label())).changed() {
                    if on {
                        o.after_capture.push(*task);
                        o.after_capture.sort();
                    } else {
                        o.after_capture.retain(|x| x != task);
                    }
                }
            }
            c[1].label(RichText::new(t("After upload")).color(tk.muted).small());
            for task in crate::config::AfterUploadTask::ALL {
                let mut on = o.after_upload.contains(task);
                if c[1].checkbox(&mut on, t(task.label())).changed() {
                    if on {
                        o.after_upload.push(*task);
                    } else {
                        o.after_upload.retain(|x| x != task);
                    }
                }
            }
            c[1].add_space(8.0);
            let mut folder = o.screenshots_folder.clone().unwrap_or_default();
            if c[1].add(egui::TextEdit::singleline(&mut folder).hint_text(t("Save folder (default)"))).changed() {
                o.screenshots_folder = Some(folder);
            }
            let mut pat = o.name_pattern.clone().unwrap_or_default();
            if c[1].add(egui::TextEdit::singleline(&mut pat).hint_text(t("File name pattern (default)"))).changed() {
                o.name_pattern = Some(pat);
            }
            let mut delay = o.capture_delay.unwrap_or(0.0);
            if c[1].add(egui::Slider::new(&mut delay, 0.0..=10.0).text(t("Delay (s)"))).changed() {
                o.capture_delay = Some(delay);
            }
        });
    });
}

// ------------------------------------------------------------------ welcome

fn welcome(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        ui.set_max_width(460.0);
        ui.label(heading(t("Welcome to BTShareX"), 30.0).color(tk.text));
        ui.add_space(4.0);
        ui.label(RichText::new(t("Capture, record and share with a keystroke. Three quick choices and you're set.")).color(tk.muted));
        ui.add_space(20.0);
        egui::Grid::new("welcome").num_columns(2).spacing([24.0, 14.0]).show(ui, |ui| {
            ui.label(t("Language"));
            egui::ComboBox::from_id_salt("w_lang").width(220.0).selected_text(crate::i18n::lang(crate::i18n::current()).map(|l| l.name).unwrap_or("English")).show_ui(ui, |ui| {
                if ui.selectable_label(app.cfg.ui.language == "auto", t("Match Windows")).clicked() {
                    app.cfg.ui.language = "auto".into();
                    app.settings_state.language_changed = Some("auto".into());
                }
                for l in crate::i18n::LANGUAGES {
                    if ui.selectable_label(app.cfg.ui.language == l.code, l.name).clicked() {
                        app.cfg.ui.language = l.code.into();
                        app.settings_state.language_changed = Some(l.code.into());
                    }
                }
            });
            ui.end_row();
            ui.label(t("After a screenshot"));
            let mut mode = if app.cfg.after_capture.contains(&crate::config::AfterCaptureTask::UploadImageToHost) { 1 } else { 0 };
            ui.vertical(|ui| {
                if ui.radio_value(&mut mode, 0, t("Copy it and save it to a folder")).changed() || ui.radio_value(&mut mode, 1, t("Also upload it and copy the link")).changed() {
                    let up = crate::config::AfterCaptureTask::UploadImageToHost;
                    if mode == 1 && !app.cfg.after_capture.contains(&up) {
                        app.cfg.after_capture.push(up);
                    } else if mode == 0 {
                        app.cfg.after_capture.retain(|x| *x != up);
                    }
                }
            });
            ui.end_row();
            ui.label(t("Start with Windows"));
            let mut s = app.cfg.general.run_at_startup;
            if ui.checkbox(&mut s, "").changed() {
                app.cfg.general.run_at_startup = s;
                platform::set_run_at_startup(s);
            }
            ui.end_row();
        });
        ui.add_space(22.0);
        if theme::primary(ui, t("Start using BTShareX")).clicked() {
            app.cfg.general.first_run_done = true;
            app.page = Page::Captures;
            app.mark_dirty();
        }
    });
}

// ------------------------------------------------------------------ support

fn support(app: &mut App, ui: &mut egui::Ui, entering: bool) {
    let tk = tokens(ui.ctx());
    let ctx = ui.ctx().clone();
    // a different sad sticker every time this page opens
    if entering || app.pages_state.donate.is_none() {
        let prev = app.pages_state.donate.as_ref().map(|d| d.0.clone());
        let (key, anim) = crate::stickers::random_sad_sticker(prev);
        app.pages_state.donate = Some((key, anim, Instant::now()));
        app.pages_state.donate_tex = None;
    }
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.vertical_centered(|ui| {
            ui.set_max_width(440.0);
            ui.add_space(12.0);
            if let Some((_, Some(anim), t0)) = &app.pages_state.donate {
                let size = 140u32;
                let frame = anim.frame_at(t0.elapsed().as_millis() as u32, size, ((size as f32 / anim.aspect().max(0.05)) as u32).max(1));
                let ci = egui::ColorImage::from_rgba_unmultiplied([frame.width() as usize, frame.height() as usize], frame.as_raw());
                match &mut app.pages_state.donate_tex {
                    Some(tx) => tx.set(ci, egui::TextureOptions::LINEAR),
                    None => app.pages_state.donate_tex = Some(ctx.load_texture("donate_sticker", ci, egui::TextureOptions::LINEAR)),
                }
                if let Some(tx) = &app.pages_state.donate_tex {
                    ui.image((tx.id(), Vec2::new(140.0, 140.0 / anim.aspect().max(0.05))));
                }
                if anim.is_animated() {
                    ctx.request_repaint_after(std::time::Duration::from_millis(33));
                }
            }
            ui.add_space(8.0);
            ui.label(heading(t("Please... I need to eat too"), 26.0).color(tk.text));
            ui.add_space(6.0);
            ui.label(RichText::new(t("BTShareX is free, made by one tired person. Keeping it alive is hard. Anything helps, even a coffee.")).color(tk.muted));
            ui.add_space(16.0);
            egui::Frame::default().fill(tk.surface).stroke(egui::Stroke::new(1.0, tk.border)).corner_radius(8).inner_margin(16).show(ui, |ui| {
                ui.label(RichText::new(RECIPIENT).monospace().size(14.0).color(tk.text));
                ui.add_space(4.0);
                ui.label(RichText::new(IBAN).monospace().size(15.0).color(tk.text));
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if icons::button(ui, Ic::Copy, t("Copy IBAN")).clicked() {
                        tasks::copy_text(&IBAN.replace(' ', ""));
                        app.wins.add_toast(&app.cfg, super::Toast { title: t("IBAN copied").into(), text: t("Thank you so much.").into(), ..Default::default() });
                    }
                    if icons::button(ui, Ic::Heart, t("Sponsor on GitHub")).clicked() {
                        platform::open_url(SPONSOR_URL);
                    }
                });
            });
            ui.add_space(10.0);
            ui.label(RichText::new(t("Or sponsor me on GitHub. A star helps too.")).small().color(tk.muted));
        });
    });
}

const SPONSOR_URL: &str = "https://github.com/sponsors/emiralisevik";

// ------------------------------------------------------------------ about (shown inside Settings)

pub fn about(ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    ui.label(heading("BTShareX", 24.0).color(tk.text));
    ui.label(RichText::new(format!("{} {}", t("Version"), env!("CARGO_PKG_VERSION"))).color(tk.muted));
    ui.add_space(10.0);
    let para = |ui: &mut egui::Ui, title: &str, body: &str| {
        ui.label(RichText::new(title).strong().color(tk.text));
        ui.label(RichText::new(body).color(tk.muted));
        ui.add_space(10.0);
    };
    para(ui, t("Created by"), AUTHOR);
    para(ui, t("Based on ShareX"), t("BTShareX is a Rust rewrite based on the source code of ShareX by the ShareX Team (Copyright 2007-2026 ShareX Team), used under the GNU General Public License v3."));
    if ui.link(SHAREX_URL).clicked() {
        platform::open_url(SHAREX_URL);
    }
    ui.add_space(10.0);
    para(ui, t("License"), t("GNU GPL v3 or later, with an attribution term (GPL section 7(b)): you may share and modify BTShareX freely, but copies and forks must keep credit to Emir Ali Sevik and the ShareX Team. See LICENSE."));
    para(ui, t("Third-party content"), t("Optional sticker packs are downloaded from their original sources: Blob Emoji (blobs.gg, Apache-2.0), Clawd stickers (MIT) and Telegram sticker packs via sticker-repo.github.io (their creators' rights apply)."));
    let d = crate::paths::data_dir();
    if ui.link(d.display().to_string()).clicked() {
        platform::open_path(&d);
    }
    let _ = tf;
}

// ------------------------------------------------------------------ gallery lightbox

fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn lightbox(app: &mut App, ctx: &egui::Context) {
    let Some(lb) = app.pages_state.lightbox.as_mut() else { return };
    let tk = tokens(ctx);
    let dur = 0.22;
    let k = match lb.closing {
        Some(c) => 1.0 - ease(c.elapsed().as_secs_f32() / 0.16),
        None => ease(lb.opened.elapsed().as_secs_f32() / dur),
    };
    if lb.closing.map(|c| c.elapsed().as_secs_f32() > 0.16).unwrap_or(false) {
        app.pages_state.lightbox = None;
        return;
    }
    let mut dimensions = [lb.item.width, lb.item.height];
    let tex = match &mut lb.media {
        LightboxMedia::Image { thumb, full, tex } => {
            if let Some(img) = full.lock().take() {
                let ci = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
                *tex = Some(ctx.load_texture("lightbox", ci, egui::TextureOptions::LINEAR));
            }
            tex.clone().or_else(|| thumb.clone())
        }
        LightboxMedia::Video(player) => {
            player.update(ctx);
            dimensions = player.playback.size;
            player.texture.clone()
        }
    };
    let video = matches!(lb.media, LightboxMedia::Video(_));
    if dimensions.contains(&0) {
        dimensions = tex.as_ref().map(|t| t.size().map(|n| n as u32)).unwrap_or([640, 360]);
    }
    let screen = ctx.screen_rect();
    let area = egui::Rect::from_min_max(egui::pos2(screen.min.x, screen.min.y + 46.0), screen.max);
    let [iw, ih] = dimensions.map(|n| n as f32);
    let max = egui::vec2(area.width() * 0.86, (area.height() - 150.0).max(40.0));
    let sc = (max.x / iw).min(max.y / ih).min(1.0 / ctx.pixels_per_point() * ctx.pixels_per_point().max(1.0) * 4.0);
    let size = egui::vec2(iw * sc, ih * sc);
    // Keep the entire preview stack centered even for wide recordings.
    let footer = if video { 108.0 } else { 72.0 };
    let target = egui::Rect::from_center_size(area.center() - egui::vec2(0.0, footer / 2.0), size);
    let lerp = |a: egui::Rect, b: egui::Rect| egui::Rect::from_min_max(a.min + (b.min - a.min) * k, a.max + (b.max - a.max) * k);
    let rect = lerp(lb.from, target);
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let mut action: Option<&str> = None;
    egui::Area::new(egui::Id::new("lightbox")).fixed_pos(area.min).order(egui::Order::Foreground).show(ctx, |ui| {
        let bg = ui.allocate_rect(area, egui::Sense::click());
        ui.painter().rect_filled(area, 0.0, tk.canvas.gamma_multiply(0.92 * k));
        if bg.clicked() && !rect.contains(bg.interact_pointer_pos().unwrap_or_default()) {
            close = true;
        }
        if let Some(tx) = &tex {
            ui.painter().rect_filled(rect.expand(1.0), 6.0, tk.border.gamma_multiply(k));
            ui.painter().image(tx.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        }
        // caption + actions fade in once the image has arrived
        if k > 0.6 {
            let a = ((k - 0.6) / 0.4).clamp(0.0, 1.0);
            let mut y = target.max.y + 16.0;
            if let LightboxMedia::Video(player) = &mut lb.media {
                let controls = egui::Rect::from_center_size(
                    egui::pos2(area.center().x, y + 12.0),
                    egui::vec2(target.width().clamp(320.0, 510.0).min(area.width() - 24.0), 30.0),
                );
                let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(controls));
                if let Some(error) = &player.error {
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, t("Preview unavailable"), egui::FontId::proportional(14.0), tk.text);
                    bar.add(egui::Label::new(RichText::new(error).small().color(tk.muted)).truncate()).on_hover_text(error);
                } else if tex.is_none() {
                    bar.centered_and_justified(|ui| { ui.spinner(); });
                } else {
                    video_controls(&mut bar, player);
                }
                y += 36.0;
            }
            let caption = format!("{}   {} \u{00d7} {}   {}", lb.item.file_name, dimensions[0], dimensions[1], crate::paths::human_size(lb.item.size));
            ui.painter().text(egui::pos2(area.center().x, y), egui::Align2::CENTER_TOP, caption, egui::FontId::proportional(12.0), tk.muted.gamma_multiply(a));
            let first = if video { ("open", Ic::Video, t("Open")) } else { ("edit", Ic::Pencil, t("Edit")) };
            let actions = [first, ("copy", Ic::Copy, t("Copy")), ("delete", Ic::Trash, t("Delete")), ("upload", Ic::Upload, t("Upload"))];
            let widths = actions.iter().map(|(_, _, label)| {
                ui.painter().layout_no_wrap(label.to_string(), egui::FontId::proportional(13.0), tk.text).size().x + 38.0
            });
            let row_w = widths.sum::<f32>() + 4.0 * ui.spacing().item_spacing.x + 34.0;
            let row = egui::Rect::from_center_size(egui::pos2(area.center().x, y + 41.0), egui::vec2(row_w, 30.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(row));
            child.multiply_opacity(a);
            child.horizontal(|ui| {
                for (key, ic, label) in actions {
                    if icons::labeled(ui, ic, label).clicked() {
                        action = Some(key);
                    }
                }
                ui.add_space(4.0);
                if icons::button_sized(ui, Ic::Folder, t("Show in folder"), 30.0, false).clicked() {
                    action = Some("folder");
                }
            });
        }
    });
    if close || matches!(action, Some("open" | "upload" | "delete")) {
        if let LightboxMedia::Video(player) = &lb.media {
            player.send(VideoCommand::Pause);
        }
    }
    let item = lb.item.clone();
    let path = PathBuf::from(&item.file_path);
    match action {
        Some("open") => {
            platform::open_path(&path);
            close = true;
        }
        Some("copy") if video => {
            let _ = platform::clipboard_set_files(&[path]);
        }
        Some("delete") if video => {
            let preview = app.pages_state.lightbox.take().unwrap();
            let LightboxMedia::Video(player) = preview.media else { unreachable!() };
            let history = app.history.clone();
            let handle = app.ui.clone();
            std::thread::spawn(move || {
                if let Some(worker) = player.stop() {
                    let _ = worker.join();
                }
                match platform::recycle(&path) {
                    Ok(()) => history.remove(item.id),
                    Err(error) => handle.toast(super::Toast { title: t("Delete").into(), text: error, ..Default::default() }),
                }
                handle.ctx().request_repaint_of(egui::ViewportId::ROOT);
            });
            return;
        }
        Some("edit") => {
            if let Ok(img) = crate::codec::load_image(&path) {
                app.open_editor(img, t("Image editor"), None, None);
            }
            close = true;
        }
        Some("copy") => {
            if let Ok(img) = crate::codec::load_image(&path) {
                let _ = tasks::copy_image_to_clipboard(&img);
                app.wins.add_toast(&app.cfg, super::Toast { title: t("Copied to clipboard").into(), text: item.file_name.clone(), ..Default::default() });
            }
        }
        Some("delete") => {
            match platform::recycle(&path) {
                Ok(()) => {
                    app.history.remove(item.id);
                    app.pages_state.history = None;
                    close = true;
                }
                Err(e) => app.wins.add_toast(&app.cfg, super::Toast { title: t("Delete").into(), text: e, ..Default::default() }),
            }
        }
        Some("upload") => {
            let job = app.job(None, &item.file_name);
            std::thread::spawn(move || tasks::run_file_job(job, path, false));
            close = true;
        }
        Some("folder") => platform::show_in_explorer(&path),
        _ => {}
    }
    if let Some(lb) = app.pages_state.lightbox.as_mut() {
        if close && lb.closing.is_none() {
            lb.closing = Some(Instant::now());
        }
        if k < 1.0 || lb.closing.is_some() {
            ctx.request_repaint();
        }
    }
}

fn video_controls(ui: &mut egui::Ui, player: &mut VideoPreview) {
    let playback = player.playback;
    let time = |s: f64| format!("{}:{:02}", s as u64 / 60, s as u64 % 60);
    ui.horizontal_centered(|ui| {
        let (icon, label) = if playback.playing { (Ic::Pause, t("Pause")) } else { (Ic::Play, t("Play")) };
        if icons::button(ui, icon, label).clicked() {
            player.send(VideoCommand::TogglePlay);
        }
        let mut position = player.scrubbing.unwrap_or(playback.position);
        let stamp = format!("{} / {}", time(position), time(playback.duration));
        let stamp_width = ui.painter().layout_no_wrap(stamp.clone(), egui::TextStyle::Monospace.resolve(ui.style()), ui.visuals().text_color()).size().x;
        let audio_width = match playback.audio {
            PreviewAudio::None => 0.0,
            PreviewAudio::Native { .. } => 70.0,
            PreviewAudio::ExportOnly => 94.0,
        };
        let gap = ui.spacing().item_spacing.x;
        ui.spacing_mut().slider_width = (ui.available_width() - stamp_width - gap - audio_width).max(40.0);
        let slider = ui.add(egui::Slider::new(&mut position, 0.0..=playback.duration).show_value(false));
        if slider.dragged() {
            player.scrubbing = Some(position);
        } else if slider.changed() || slider.drag_stopped() {
            player.scrubbing = None;
            player.send(VideoCommand::Seek(position));
        }
        ui.monospace(stamp);
        match playback.audio {
            PreviewAudio::Native { muted } => {
                if ui.button(if muted { t("Unmute") } else { t("Mute") }).clicked() {
                    player.send(VideoCommand::ToggleMute);
                }
            }
            PreviewAudio::ExportOnly => { ui.small(t("Audio on export")); }
            PreviewAudio::None => {}
        }
    });
}
