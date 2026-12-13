//! Application shell: command routing, windows/viewports, background services.

mod debug;
mod debug_versions;
pub mod icons;
mod icons_gen;
pub mod overlay;
pub mod pages;
pub mod settings;
pub mod tasks;
pub mod theme;
mod video_preview;
pub mod windows;

use crate::config::{log, Action, AfterCaptureTask, AfterUploadTask, Config, QuickTask, RecordOutput, TaskSettings, TrayClickAction};
use crate::editor::{Editor, EditorOutput};
use crate::history::History;
use crate::i18n::{t, tf};
use crate::platform::{self, Rect};
use crate::record::{InstantReplay, RecControl, RecordRequest};
use crate::upload::{DestKind, UploadResult};
use crossbeam_channel::{unbounded, Receiver, Sender};
use image::RgbaImage;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

// ------------------------------------------------------------------ shared types

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TaskStatus {
    #[default]
    Working,
    Completed,
    Failed,
    Stopped,
}

#[derive(Clone, Default)]
pub struct TaskInfo {
    pub id: u64,
    pub title: String,
    pub kind: String,
    pub status: TaskStatus,
    pub progress: f32,
    pub message: String,
    pub error: String,
    pub url: String,
    pub file: Option<PathBuf>,
    pub time: String,
}

#[derive(Clone, Default)]
pub struct Toast {
    pub title: String,
    pub text: String,
    pub url: String,
    pub file: Option<PathBuf>,
    pub thumb: Option<RgbaImage>,
    pub image: Option<Arc<RgbaImage>>,
}

pub enum UiRequest {
    Edit { img: RgbaImage, title: String, reply: Sender<Option<EditorOutput>> },
    AfterCapture { thumb: RgbaImage, tasks: Vec<AfterCaptureTask>, reply: Sender<Option<Vec<AfterCaptureTask>>> },
    QuickTask { reply: Sender<Option<QuickTask>> },
    BeforeUpload { name: String, kind: DestKind, current: String, reply: Sender<Option<String>> },
    FileExists { path: PathBuf, reply: Sender<Option<PathBuf>> },
    Pin(RgbaImage),
    ShowText { title: String, text: String, ocr: bool },
    ShowQr(String),
    AfterUpload { result: UploadResult, file: Option<PathBuf> },
    AiAnalyze(RgbaImage),
}

pub enum Cmd {
    Action(Action, Option<u64>),
    Hotkey(u64),
    Tray(crate::tray::TrayClick),
    Args(Vec<String>),
    Ui(UiRequest),
    Task(TaskInfo),
    Toast(Toast),
    Recorded(Result<Option<PathBuf>, String>, Option<u64>),
    CaptureReady(RgbaImage, tasks::CaptureMeta, Option<u64>),
    BeginRegion(overlay::Mode, Option<u64>),
    WatchFile(PathBuf, usize),
    StickerProgress(f32, String),
    Message(String, String),
}

/// Cloneable handle that worker threads use to talk to the UI thread.
#[derive(Clone)]
pub struct UiHandle {
    tx: Sender<Cmd>,
    ctx: egui::Context,
    cancels: Arc<Mutex<HashMap<u64, Arc<AtomicBool>>>>,
}

impl UiHandle {
    pub fn send(&self, c: Cmd) {
        if self.tx.send(c).is_ok() {
            self.ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
    pub fn toast(&self, t: Toast) {
        self.send(Cmd::Toast(t));
    }
    /// Sends a request and blocks this (worker) thread until the UI answers.
    pub fn ask<T>(&self, make: impl FnOnce(Sender<T>) -> UiRequest) -> Option<T> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.send(Cmd::Ui(make(tx)));
        rx.recv().ok()
    }
    pub fn register_cancel(&self, id: u64, flag: Arc<AtomicBool>) {
        self.cancels.lock().insert(id, flag);
    }
    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }
}

// ------------------------------------------------------------------ app

pub struct Recording {
    pub ctl: Arc<RecControl>,
    pub region: Rect,
    pub output: RecordOutput,
    pub started: Instant,
    pub workflow: Option<u64>,
    pub countdown_until: Option<Instant>,
}

pub struct EditorWin {
    pub editor: Editor,
    pub reply: Option<Sender<Option<EditorOutput>>>,
    pub workflow: Option<u64>,
}

pub struct App {
    pub cfg: Config,
    cfg_dirty: bool,
    last_save: Instant,
    pub ui: UiHandle,
    rx: Receiver<Cmd>,
    root_hwnd: isize,
    pub parked: bool,
    start_hidden: bool,
    startup_ready: Option<std::sync::mpsc::Sender<()>>,
    trim_at: Option<Instant>,
    hotkeys: crate::hotkeys::HotkeyManager,
    tray: Option<crate::tray::Tray>,
    pub history: Arc<History>,
    pub tasks: Vec<TaskInfo>,
    pub page: pages::Page,
    pub overlay: Option<overlay::Overlay>,
    pub editors: Vec<EditorWin>,
    pub wins: windows::Windows,
    pub recording: Option<Recording>,
    pub replay: Option<InstantReplay>,
    pub auto_capture: Option<(Instant, u32, Rect)>,
    pub last_region: Option<Rect>,
    pub settings_state: settings::SettingsState,
    pub pages_state: pages::PagesState,
    watchers: Vec<notify::RecommendedWatcher>,
    pub hotkey_failed: Vec<u64>,
    pub fonts_lang: String,
    boot: Instant,
    renderer_ready: Duration,
    first_frame_time: Duration,
    renderer_name: String,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, cfg: Config, start_hidden: bool, args: Vec<String>, boot: Instant, startup_ready: std::sync::mpsc::Sender<()>) -> Self {
        let renderer_ready = boot.elapsed();
        let renderer_name = cc.wgpu_render_state.as_ref().map_or_else(|| "OpenGL".into(), |state| {
            let info = state.adapter.get_info();
            format!("{:?} / {}", info.backend, info.name)
        });
        log::info(&format!("Renderer ready after {} ms", renderer_ready.as_millis()));
        let ctx = cc.egui_ctx.clone();
        let (tx, rx) = unbounded();
        let ui = UiHandle { tx: tx.clone(), ctx: ctx.clone(), cancels: Arc::new(Mutex::new(HashMap::new())) };
        let p_ui = ui.clone();
        platform::listen_for_instances(move |args| p_ui.send(Cmd::Args(args)));
        crate::update::AUTO.store(cfg.general.auto_update, std::sync::atomic::Ordering::Relaxed);
        crate::update::spawn(ui.clone(), || crate::update::AUTO.load(std::sync::atomic::Ordering::Relaxed));
        theme::apply(&ctx, &cfg);
        let lang = crate::i18n::set_language(&cfg.ui_language());
        theme::install_fonts(&ctx, lang);
        let h_ui = ui.clone();
        let hotkeys = crate::hotkeys::HotkeyManager::start(move |id| h_ui.send(Cmd::Hotkey(id)));
        let tray = if cfg.general.show_tray {
            let (a, c) = (ui.clone(), ui.clone());
            match crate::tray::Tray::new(move |act| a.send(Cmd::Action(act, None)), move |click| c.send(Cmd::Tray(click)), cfg.general.hotkeys_disabled) {
                Ok(t) => Some(t),
                Err(e) => {
                    log::warn(&format!("tray: {e}"));
                    None
                }
            }
        } else {
            None
        };
        tasks::set_increment(cfg.naming.auto_increment);
        let mut app = App {
            cfg,
            cfg_dirty: false,
            last_save: Instant::now(),
            ui,
            rx,
            root_hwnd: 0,
            parked: false,
            start_hidden,
            startup_ready: Some(startup_ready),
            trim_at: None,
            hotkeys,
            tray,
            history: Arc::new(History::new(crate::paths::history_file())),
            tasks: Vec::new(),
            page: pages::Page::Captures,
            overlay: None,
            editors: Vec::new(),
            wins: windows::Windows::default(),
            recording: None,
            replay: None,
            auto_capture: None,
            last_region: None,
            settings_state: Default::default(),
            pages_state: Default::default(),
            watchers: Vec::new(),
            hotkey_failed: Vec::new(),
            fonts_lang: lang.to_string(),
            boot,
            renderer_ready,
            renderer_name,
            first_frame_time: Duration::ZERO,
        };
        app.apply_hotkeys();
        app.start_watchers();
        app.start_replay_if_enabled();
        if !app.cfg.general.first_run_done {
            app.page = pages::Page::Welcome;
        }
        log::info(&format!("App initialised after {} ms", app.boot.elapsed().as_millis()));
        if !args.is_empty() {
            let _ = tx.send(Cmd::Args(args));
        }
        app
    }

    pub fn hotkeys_failed(&self) -> Vec<u64> {
        self.hotkeys.failed.lock().clone()
    }

    pub fn mark_dirty(&mut self) {
        self.cfg_dirty = true;
    }

    pub fn save_config(&mut self) {
        if let Err(e) = self.try_save_config() {
            log::error(&format!("Could not save settings: {e}"));
            self.cfg_dirty = false;
            self.last_save = Instant::now();
        }
    }

    pub fn try_save_config(&mut self) -> Result<(), String> {
        self.cfg.naming.auto_increment = tasks::increment();
        self.cfg.save(&crate::paths::config_file())?;
        self.cfg_dirty = false;
        self.last_save = Instant::now();
        Ok(())
    }

    pub fn apply_hotkeys(&mut self) {
        let list = if self.cfg.general.hotkeys_disabled { vec![] } else { self.cfg.workflows.iter().filter(|w| w.enabled && w.hotkey.is_set()).map(|w| (w.id, w.hotkey)).collect() };
        self.hotkeys.set(list);
    }

    fn start_watchers(&mut self) {
        use notify::Watcher;
        self.watchers.clear();
        for (i, wf) in self.cfg.watch_folders.iter().enumerate().filter(|(_, w)| w.enabled && !w.folder.is_empty()) {
            let ui = self.ui.clone();
            let filters: Vec<String> = wf.filter.split(';').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
            let res = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
                if let Ok(ev) = ev {
                    if matches!(ev.kind, notify::EventKind::Create(_)) {
                        for p in ev.paths {
                            let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                            if filters.is_empty() || filters.iter().any(|f| glob_match(f, &name)) {
                                ui.send(Cmd::WatchFile(p, i));
                            }
                        }
                    }
                }
            });
            if let Ok(mut w) = res {
                let mode = if wf.include_subdirs { notify::RecursiveMode::Recursive } else { notify::RecursiveMode::NonRecursive };
                if w.watch(std::path::Path::new(&wf.folder), mode).is_ok() {
                    self.watchers.push(w);
                }
            }
        }
    }

    pub fn restart_watchers(&mut self) {
        self.start_watchers();
    }

    pub fn start_replay_if_enabled(&mut self) {
        self.replay = None;
        if self.cfg.record.instant_replay {
            let (x, y) = platform::cursor_pos();
            if let Some(m) = platform::monitor_at(x, y) {
                match InstantReplay::start(m.rect, self.cfg.record.fps.min(30), self.cfg.record.instant_replay_seconds.clamp(5, 300), self.cfg.record.show_cursor) {
                    Ok(r) => self.replay = Some(r),
                    Err(e) => log::warn(&format!("instant replay: {e}")),
                }
            }
        }
    }

    fn workflow_override(&self, workflow: Option<u64>) -> Option<&crate::config::TaskOverride> {
        workflow.and_then(|id| self.cfg.workflows.iter().find(|w| w.id == id)).map(|w| &w.overrides).filter(|o| o.enabled)
    }

    pub fn task_settings(&self, workflow: Option<u64>) -> TaskSettings {
        TaskSettings::new(&self.cfg, self.workflow_override(workflow))
    }

    fn capture_cursor(&self, workflow: Option<u64>) -> bool {
        self.workflow_override(workflow).and_then(|o| o.show_cursor).unwrap_or(self.cfg.capture.show_cursor)
    }

    pub fn job(&self, workflow: Option<u64>, title: &str) -> tasks::JobCtx {
        tasks::JobCtx::new(self.ui.clone(), self.task_settings(workflow), self.history.clone(), title)
    }

    // ------------------------------------------------------------------ window parking

    fn root(&mut self, frame: &eframe::Frame) -> isize {
        if self.root_hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.root_hwnd = w.hwnd.get();
                }
            }
        }
        self.root_hwnd
    }

    /// "Closes" the main window to the tray: the window keeps running off-screen so
    /// hotkeys, tray, pins and other windows stay responsive.
    pub fn park(&mut self, ctx: &egui::Context) {
        if self.parked || self.root_hwnd == 0 {
            return;
        }
        if !self.start_hidden {
            let r = platform::outer_window_rect(self.root_hwnd);
            if r.w > 100 && r.h > 100 && platform::monitors().iter().any(|m| m.work.contains(r.x + 50, r.y + 20)) {
                self.cfg.ui.window_pos = Some([r.x as f32, r.y as f32]);
                self.mark_dirty();
            }
        }
        let vs = platform::virtual_screen();
        platform::set_tool_window(self.root_hwnd, true, Some(Rect::new(vs.x - 8000, vs.y - 8000, 320, 240)));
        self.parked = true;
        // Free previews now and trim idle pages only if the window stays parked.
        self.pages_state.release_memory();
        if self.recording.is_none() && self.editors.is_empty() {
            self.trim_at = Some(Instant::now() + Duration::from_millis(1500));
        }
        ctx.request_repaint();
    }

    fn restore_bounds(&mut self) -> Rect {
        let rect = main_window_bounds(&platform::monitors(), self.cfg.ui.window_pos, self.cfg.ui.window_size, platform::main_window_frame);
        let pos = Some([rect.x as f32, rect.y as f32]);
        if self.cfg.ui.window_pos != pos {
            self.cfg.ui.window_pos = pos;
            self.mark_dirty();
        }
        rect
    }

    pub fn show_main(&mut self, ctx: &egui::Context) {
        if self.root_hwnd == 0 {
            return;
        }
        if self.parked {
            self.trim_at = None;
            let rect = self.restore_bounds();
            platform::set_tool_window(self.root_hwnd, false, Some(rect));
            self.parked = false;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        platform::activate_window(self.root_hwnd);
        ctx.request_repaint();
    }

    pub fn exit(&mut self, ctx: &egui::Context) {
        if let Some(r) = &self.recording {
            r.ctl.stop.store(true, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(300));
        }
        self.replay = None;
        self.save_config();
        self.history.compact(self.cfg.history.max_items);
        if let Some(t) = &self.tray {
            t.set_visible(false);
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        std::process::exit(0);
    }

    // ------------------------------------------------------------------ command handling

    fn handle(&mut self, ctx: &egui::Context, cmd: Cmd) {
        match cmd {
            Cmd::Action(a, wf) => self.run_action(ctx, a, wf),
            Cmd::Hotkey(id) => {
                if let Some(action) = self.cfg.workflows.iter().find(|w| w.id == id).map(|w| w.action) {
                    self.run_action(ctx, action, Some(id));
                }
            }
            Cmd::Tray(c) => {
                let a = match c {
                    crate::tray::TrayClick::Left => self.cfg.general.tray_left_click,
                    crate::tray::TrayClick::Double => self.cfg.general.tray_double_click,
                    crate::tray::TrayClick::Middle => self.cfg.general.tray_middle_click,
                };
                let act = match a {
                    TrayClickAction::RectangleRegion => Action::RectangleRegion,
                    TrayClickAction::PrintScreen => Action::PrintScreen,
                    TrayClickAction::OpenMainWindow => Action::OpenMainWindow,
                    TrayClickAction::ScreenRecorder => Action::ScreenRecorder,
                    TrayClickAction::ClipboardUpload => Action::ClipboardUpload,
                    TrayClickAction::OpenScreenshotsFolder => Action::OpenScreenshotsFolder,
                    TrayClickAction::Nothing => Action::None,
                };
                self.run_action(ctx, act, None);
            }
            Cmd::Args(args) => self.handle_args(ctx, args),
            Cmd::Ui(req) => self.handle_ui_request(ctx, req),
            Cmd::Task(info) => {
                if info.status != TaskStatus::Working {
                    self.ui.cancels.lock().remove(&info.id);
                }
                if let Some(t) = self.tasks.iter_mut().find(|t| t.id == info.id) {
                    *t = info;
                } else {
                    self.tasks.insert(0, info);
                    self.tasks.truncate(200);
                }
            }
            Cmd::Toast(t) => self.wins.add_toast(&self.cfg, t),
            Cmd::Recorded(res, wf) => self.on_recorded(ctx, res, wf),
            Cmd::CaptureReady(img, meta, wf) => self.after_capture(img, meta, wf),
            Cmd::BeginRegion(mode, wf) => self.open_overlay(ctx, mode, wf),
            Cmd::WatchFile(p, i) => {
                // wait until the writer is done
                std::thread::sleep(Duration::from_millis(400));
                let wf = self.cfg.watch_folders.get(i).cloned();
                let mut path = p;
                if let Some(w) = wf.filter(|w| w.move_to_screenshots) {
                    let _ = w;
                    let ts = self.task_settings(None);
                    let dir = tasks::target_folder(&ts);
                    if let Some(n) = path.file_name() {
                        let dst = crate::paths::unique_path(dir.join(n));
                        if std::fs::rename(&path, &dst).is_ok() {
                            path = dst;
                        }
                    }
                }
                let job = self.job(None, &path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                std::thread::spawn(move || tasks::run_file_job(job, path, false));
            }
            Cmd::StickerProgress(p, msg) => {
                self.settings_state.sticker_progress = Some((p, msg));
            }
            Cmd::Message(title, text) => self.wins.texts.push(windows::TextWin { id: rand::random(), title, text, ocr: false }),
        }
    }

    fn handle_args(&mut self, ctx: &egui::Context, args: Vec<String>) {
        let mut shown = false;
        let mut i = 0;
        while i < args.len() {
            let a = args[i].trim_start_matches(['-', '/']).to_lowercase();
            if let Some(act) = Action::ALL.iter().find(|x| format!("{x:?}").to_lowercase() == a) {
                self.run_action(ctx, *act, None);
                shown = true;
            } else if a == "silent" || a == "s" {
                shown = true;
            } else if a == "workflow" {
                if let Some(name) = args.get(i + 1) {
                    if let Some(w) = self.cfg.workflows.iter().find(|w| w.title().eq_ignore_ascii_case(name)).cloned() {
                        self.run_action(ctx, w.action, Some(w.id));
                    }
                    i += 1;
                }
                shown = true;
            } else if std::path::Path::new(&args[i]).exists() {
                let p = PathBuf::from(&args[i]);
                if p.is_dir() {
                    self.upload_folder(p);
                } else {
                    let job = self.job(None, &p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                    std::thread::spawn(move || tasks::run_file_job(job, p, false));
                }
                shown = true;
            }
            i += 1;
        }
        if !shown {
            // a second launch without arguments = "warm start": bring the window up instantly
            self.show_main(ctx);
        }
    }

    fn handle_ui_request(&mut self, ctx: &egui::Context, req: UiRequest) {
        match req {
            UiRequest::Edit { img, title, reply } => self.open_editor(img, &title, Some(reply), None),
            UiRequest::Pin(img) => self.wins.add_pin(img, &self.cfg),
            UiRequest::ShowText { title, text, ocr } => self.wins.texts.push(windows::TextWin { id: rand::random(), title, text, ocr }),
            UiRequest::ShowQr(text) => self.wins.add_tool(windows::ToolKind::Qr(Box::new(crate::tools::qr::QrTool::with_text(text)))),
            UiRequest::AiAnalyze(img) => self.wins.add_tool(windows::ToolKind::Ai(Box::new(crate::tools::ai::AiTool::with_image(img)))),
            other => self.wins.dialogs.push(windows::Dialog::new(ctx, other)),
        }
    }

    // ------------------------------------------------------------------ actions

    pub fn run_action(&mut self, ctx: &egui::Context, a: Action, wf: Option<u64>) {
        use overlay::Mode;
        use Action::*;
        let delay = self.workflow_override(wf).and_then(|o| o.capture_delay).unwrap_or(self.cfg.capture.delay_s);
        match a {
            None => {}
            // ---------------- capture
            PrintScreen => self.delayed_capture(delay, wf, |cursor| crate::capture::capture_fullscreen(cursor).map(|x| x.0)),
            ActiveMonitor => self.delayed_capture(delay, wf, |cursor| crate::capture::capture_active_monitor(cursor).map(|x| x.0)),
            ActiveWindow => {
                let cfg = self.cfg.capture.clone();
                self.delayed_capture(delay, wf, move |cursor| {
                    let h = platform::foreground_window();
                    crate::capture::capture_window(h, cfg.window_client_area_only, cfg.capture_hidden_window_content, cfg.capture_transparent_windows, cursor)
                })
            }
            CustomWindow => {
                let title = self.cfg.capture.custom_window_title.clone();
                let cfg = self.cfg.capture.clone();
                self.delayed_capture(delay, wf, move |cursor| {
                    let h = platform::find_window_by_title(&title).ok_or_else(|| format!("Window \"{title}\" not found"))?;
                    platform::activate_window(h);
                    std::thread::sleep(Duration::from_millis(200));
                    crate::capture::capture_window(h, cfg.window_client_area_only, cfg.capture_hidden_window_content, cfg.capture_transparent_windows, cursor)
                })
            }
            CustomRegion => {
                let r = self.cfg.capture.custom_region;
                self.delayed_capture(delay, wf, move |cursor| crate::capture::capture_rect(Rect::new(r[0], r[1], r[2], r[3]), cursor))
            }
            LastRegion => match self.last_region {
                Some(r) => self.delayed_capture(delay, wf, move |cursor| crate::capture::capture_rect(r, cursor)),
                Option::None => self.open_overlay_delayed(ctx, Mode::Capture, wf, delay),
            },
            RectangleRegion => self.open_overlay_delayed(ctx, Mode::Capture, wf, delay),
            RectangleLight => self.open_overlay_delayed(ctx, Mode::CaptureLight, wf, delay),
            RectangleTransparent => self.open_overlay_delayed(ctx, Mode::CaptureTransparent, wf, delay),
            DelayedRegion => self.open_overlay_delayed(ctx, Mode::Capture, wf, delay.max(3.0)),
            TextCapture => self.open_overlay(ctx, Mode::Ocr, wf),
            ScrollingCapture => self.open_overlay(ctx, Mode::Scrolling, wf),
            AutoCapture => self.open_overlay(ctx, Mode::AutoCapture, wf),
            StartAutoCapture => {
                if self.auto_capture.is_some() {
                    self.auto_capture = Option::None;
                } else if let Some(r) = self.last_region {
                    self.auto_capture = Some((Instant::now(), 0, r));
                } else {
                    self.open_overlay(ctx, Mode::AutoCapture, wf);
                }
            }
            StopAutoCapture => self.auto_capture = Option::None,
            // ---------------- recording
            ScreenRecorder => self.record_or_stop(ctx, self.cfg.record.output, Mode::Record(self.cfg.record.output), wf),
            ScreenRecorderGIF => self.record_or_stop(ctx, RecordOutput::Gif, Mode::Record(RecordOutput::Gif), wf),
            ScreenRecorderLossless => self.record_or_stop(ctx, RecordOutput::Btv, Mode::Record(RecordOutput::Btv), wf),
            ScreenRecorderActiveWindow | ScreenRecorderGIFActiveWindow => {
                let out = if a == ScreenRecorderActiveWindow { self.cfg.record.output } else { RecordOutput::Gif };
                if self.recording.is_some() {
                    self.stop_recording();
                } else {
                    let r = platform::window_rect(platform::foreground_window()).intersect(&platform::virtual_screen());
                    self.start_recording(ctx, r, out, wf);
                }
            }
            ScreenRecorderCustomRegion | ScreenRecorderGIFCustomRegion => {
                let out = if a == ScreenRecorderCustomRegion { self.cfg.record.output } else { RecordOutput::Gif };
                if self.recording.is_some() {
                    self.stop_recording();
                } else {
                    let r = self.cfg.capture.custom_region;
                    self.start_recording(ctx, Rect::new(r[0], r[1], r[2], r[3]), out, wf);
                }
            }
            StartScreenRecorder | StartScreenRecorderGIF => {
                let out = if a == StartScreenRecorder { self.cfg.record.output } else { RecordOutput::Gif };
                if self.recording.is_some() {
                    self.stop_recording();
                } else if let Some(r) = self.last_region {
                    self.start_recording(ctx, r, out, wf);
                } else {
                    self.open_overlay(ctx, Mode::Record(out), wf);
                }
            }
            StopScreenRecording => self.stop_recording(),
            PauseScreenRecording => {
                if let Some(r) = &self.recording {
                    let p = !r.ctl.pause.load(Ordering::Relaxed);
                    r.ctl.pause.store(p, Ordering::Relaxed);
                }
            }
            AbortScreenRecording => {
                if let Some(r) = &self.recording {
                    r.ctl.abort.store(true, Ordering::Relaxed);
                }
            }
            InstantReplaySave => self.save_replay(),
            // ---------------- upload
            FileUpload => {
                let ui = self.ui.clone();
                let (ts, hist) = (self.task_settings(wf), self.history.clone());
                std::thread::spawn(move || {
                    if let Some(files) = rfd::FileDialog::new().set_title(t("Upload files")).pick_files() {
                        for f in files {
                            let job = tasks::JobCtx::new(ui.clone(), ts.clone(), hist.clone(), &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                            std::thread::spawn(move || tasks::run_file_job(job, f, false));
                        }
                    }
                });
            }
            FolderUpload => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.upload_folder(d);
                }
            }
            ClipboardUpload | ClipboardUploadWithContentViewer => self.clipboard_upload(a == ClipboardUploadWithContentViewer, wf),
            UploadText => self.wins.input = Some(windows::InputWin::new(windows::InputKind::UploadText)),
            UploadURL => self.wins.input = Some(windows::InputWin::new(windows::InputKind::UploadUrl)),
            ShortenURL => {
                let clip = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
                if clip.starts_with("http") {
                    let job = self.job(wf, &clip);
                    std::thread::spawn(move || tasks::run_shorten_job(job, clip));
                } else {
                    self.wins.input = Some(windows::InputWin::new(windows::InputKind::ShortenUrl));
                }
            }
            DragDropUpload => self.wins.drop_window = true,
            StopUploads => {
                for f in self.ui.cancels.lock().values() {
                    f.store(true, Ordering::Relaxed);
                }
            }
            // ---------------- tools
            ColorPicker => self.wins.add_tool(windows::ToolKind::ColorPicker(Default::default())),
            ScreenColorPicker => self.open_overlay(ctx, Mode::ColorPicker, wf),
            Ruler => self.open_overlay(ctx, Mode::Ruler, wf),
            PinToScreen | PinToScreenFromScreen => self.open_overlay(ctx, Mode::Pin, wf),
            PinToScreenFromClipboard => match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
                Ok(i) => {
                    if let Some(img) = RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()) {
                        self.wins.add_pin(img, &self.cfg);
                    }
                }
                Err(_) => {
                    if let Some(f) = platform::clipboard_get_files().into_iter().find(|f| crate::codec::is_image_ext(f.extension().and_then(|e| e.to_str()).unwrap_or(""))) {
                        if let Ok(img) = crate::codec::load_image(&f) {
                            self.wins.add_pin(img, &self.cfg);
                        }
                    }
                }
            },
            PinToScreenFromFile => {
                if let Some(f) = pick_image() {
                    if let Ok(img) = crate::codec::load_image(&f) {
                        self.wins.add_pin(img, &self.cfg);
                    }
                }
            }
            PinToScreenCloseAll => self.wins.pins.clear(),
            ImageEditor => {
                let img = match arboard::Clipboard::new().and_then(|mut c| c.get_image()) {
                    Ok(i) if self.cfg.general.check_clipboard_for_url_on_start || i.width > 0 => RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()),
                    _ => Option::None,
                };
                let img = img.or_else(|| pick_image().and_then(|f| crate::codec::load_image(&f).ok()));
                if let Some(img) = img {
                    self.open_editor(img, t("Image editor"), Option::None, wf);
                }
            }
            ImageViewer => {
                if let Some(f) = pick_image() {
                    self.wins.add_viewer(f);
                }
            }
            ImageEffects => self.wins.add_tool(windows::ToolKind::Effects(Default::default())),
            ImageBeautifier => self.wins.add_tool(windows::ToolKind::Beautifier(Default::default())),
            ImageCombiner => self.wins.add_tool(windows::ToolKind::Combiner(Default::default())),
            ImageSplitter => self.wins.add_tool(windows::ToolKind::Splitter(Default::default())),
            ImageThumbnailer => self.wins.add_tool(windows::ToolKind::Thumbnailer(Default::default())),
            ImageConverter => self.wins.add_tool(windows::ToolKind::Converter(Default::default())),
            VideoConverter => self.wins.add_tool(windows::ToolKind::VideoConverter(Default::default())),
            VideoThumbnailer => self.wins.add_tool(windows::ToolKind::VideoThumbnailer(Default::default())),
            VideoPlayer => self.wins.add_tool(windows::ToolKind::Player(Default::default())),
            AnalyzeImage => {
                let img = arboard::Clipboard::new().and_then(|mut c| c.get_image()).ok().and_then(|i| RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()));
                match img {
                    Some(img) => self.wins.add_tool(windows::ToolKind::Ai(Box::new(crate::tools::ai::AiTool::with_image(img)))),
                    Option::None => self.wins.add_tool(windows::ToolKind::Ai(Default::default())),
                }
            }
            OCR => self.open_overlay(ctx, Mode::Ocr, wf),
            QRCode => self.wins.add_tool(windows::ToolKind::Qr(Default::default())),
            QRCodeDecodeFromScreen => {
                if let Ok((img, _)) = crate::capture::capture_fullscreen(false) {
                    let codes = crate::tools::qr::decode_qr(&img);
                    let text = if codes.is_empty() { t("No QR code found on screen.").to_string() } else { codes.join("\n\n") };
                    self.wins.texts.push(windows::TextWin { id: rand::random(), title: t("QR code").into(), text, ocr: false });
                }
            }
            QRCodeScanRegion => self.open_overlay(ctx, Mode::Qr, wf),
            HashCheck => self.wins.add_tool(windows::ToolKind::Hash(Default::default())),
            Metadata | StripMetadata => self.wins.add_tool(windows::ToolKind::Metadata(Default::default())),
            IndexFolder => self.wins.add_tool(windows::ToolKind::Indexer(Default::default())),
            ClipboardViewer => self.wins.add_tool(windows::ToolKind::Clipboard(Default::default())),
            BorderlessWindow => self.wins.add_tool(windows::ToolKind::Borderless(Default::default())),
            ActiveWindowBorderless => platform::make_borderless(platform::foreground_window()),
            ActiveWindowTopMost => {
                let on = platform::toggle_topmost(platform::foreground_window());
                self.wins.add_toast(&self.cfg, Toast { title: t("Top most").into(), text: if on { t("Window is now always on top").into() } else { t("Window is no longer on top").into() }, ..Default::default() });
            }
            InspectWindow => self.wins.add_tool(windows::ToolKind::Inspect(Default::default())),
            MonitorTest => self.wins.monitor_test = Some(windows::MonitorTest::default()),
            ScreenTearingTest => self.wins.monitor_test = Some(windows::MonitorTest { tearing: true, ..Default::default() }),
            // ---------------- other
            DisableHotkeys => {
                self.cfg.general.hotkeys_disabled = !self.cfg.general.hotkeys_disabled;
                if let Some(tr) = &self.tray {
                    tr.hotkeys_item.set_checked(self.cfg.general.hotkeys_disabled);
                }
                self.apply_hotkeys();
                self.mark_dirty();
            }
            OpenMainWindow => self.show_main(ctx),
            OpenScreenshotsFolder => {
                let d = self.cfg.screenshots_root();
                let _ = std::fs::create_dir_all(&d);
                platform::open_path(&d);
            }
            OpenHistory => {
                self.page = pages::Page::Captures;
                self.show_main(ctx);
            }
            OpenImageHistory => {
                self.page = pages::Page::Captures;
                self.show_main(ctx);
            }
            OpenSettings => {
                self.page = pages::Page::Settings;
                self.show_main(ctx);
            }
            ToggleActionsToolbar => {
                self.cfg.general.show_actions_toolbar = !self.cfg.general.show_actions_toolbar;
                self.mark_dirty();
            }
            ToggleTrayMenu => self.show_main(ctx),
            ExitShareX => self.exit(ctx),
        }
    }

    fn delayed_capture(&mut self, delay: f32, wf: Option<u64>, f: impl FnOnce(bool) -> Result<RgbaImage, String> + Send + 'static) {
        let ui = self.ui.clone();
        let cursor = self.capture_cursor(wf);
        let sound = self.cfg.general.play_sounds;
        std::thread::spawn(move || {
            if delay > 0.0 {
                std::thread::sleep(Duration::from_secs_f32(delay));
            }
            let meta = tasks::CaptureMeta::from_foreground();
            match f(cursor) {
                Ok(img) => {
                    if sound {
                        platform::play_sound(platform::SoundKind::Capture);
                    }
                    ui.send(Cmd::CaptureReady(img, meta, wf));
                }
                Err(e) => ui.toast(Toast { title: t("Capture failed").into(), text: e, ..Default::default() }),
            }
        });
    }

    pub fn after_capture(&mut self, img: RgbaImage, meta: tasks::CaptureMeta, wf: Option<u64>) {
        let title = if meta.window_title.is_empty() { t("Screenshot").to_string() } else { meta.window_title.clone() };
        let job = self.job(wf, &title);
        std::thread::spawn(move || tasks::run_image_job(job, img, meta));
    }

    fn open_overlay_delayed(&mut self, ctx: &egui::Context, mode: overlay::Mode, wf: Option<u64>, delay: f32) {
        if delay <= 0.0 {
            return self.open_overlay(ctx, mode, wf);
        }
        let ui = self.ui.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f32(delay));
            ui.send(Cmd::BeginRegion(mode, wf));
        });
    }

    pub fn open_overlay(&mut self, ctx: &egui::Context, mode: overlay::Mode, wf: Option<u64>) {
        if self.overlay.is_some() {
            return;
        }
        let cursor = mode.is_capture() && self.capture_cursor(wf);
        match overlay::Overlay::new(ctx, mode, wf, &self.cfg, cursor) {
            Ok(o) => self.overlay = Some(o),
            Err(e) => self.wins.add_toast(&self.cfg, Toast { title: t("Capture failed").into(), text: e, ..Default::default() }),
        }
    }

    pub fn open_editor(&mut self, img: RgbaImage, title: &str, reply: Option<Sender<Option<EditorOutput>>>, wf: Option<u64>) {
        let mut ed = Editor::new(img, title);
        ed.effect_presets = self.cfg.image.effect_presets.iter().map(|p| p.name.clone()).collect();
        self.editors.push(EditorWin { editor: ed, reply, workflow: wf });
    }

    fn upload_folder(&mut self, dir: PathBuf) {
        if self.cfg.upload.clipboard_auto_index_folder {
            self.wins.add_tool(windows::ToolKind::Indexer(Default::default()));
            return;
        }
        let ts = self.task_settings(None);
        let (ui, hist) = (self.ui.clone(), self.history.clone());
        std::thread::spawn(move || {
            let mut files = Vec::new();
            collect_files(&dir, &mut files, 0);
            for f in files.into_iter().take(500) {
                let job = tasks::JobCtx::new(ui.clone(), ts.clone(), hist.clone(), &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                tasks::run_file_job(job, f, false);
            }
        });
    }

    fn clipboard_upload(&mut self, viewer: bool, wf: Option<u64>) {
        let mut cb = match arboard::Clipboard::new() {
            Ok(c) => c,
            Err(e) => return self.wins.add_toast(&self.cfg, Toast { title: t("Clipboard").into(), text: e.to_string(), ..Default::default() }),
        };
        if viewer {
            self.wins.add_tool(windows::ToolKind::Clipboard(Default::default()));
            return;
        }
        if let Ok(i) = cb.get_image() {
            if let Some(img) = RgbaImage::from_raw(i.width as u32, i.height as u32, i.bytes.into_owned()) {
                let mut ts = self.task_settings(wf);
                if !ts.after_capture.contains(&AfterCaptureTask::UploadImageToHost) {
                    ts.after_capture.push(AfterCaptureTask::UploadImageToHost);
                }
                ts.after_capture.retain(|t| !matches!(t, AfterCaptureTask::CopyImageToClipboard | AfterCaptureTask::AnnotateImage));
                let job = tasks::JobCtx::new(self.ui.clone(), ts, self.history.clone(), t("Clipboard image"));
                std::thread::spawn(move || tasks::run_image_job(job, img, Default::default()));
                return;
            }
        }
        let files = platform::clipboard_get_files();
        if !files.is_empty() {
            for f in files {
                if f.is_dir() {
                    self.upload_folder(f);
                } else {
                    let job = self.job(wf, &f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                    std::thread::spawn(move || tasks::run_file_job(job, f, false));
                }
            }
            return;
        }
        if let Ok(text) = cb.get_text() {
            let trimmed = text.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            let is_url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
            let job = self.job(wf, &trimmed.chars().take(40).collect::<String>());
            if is_url && self.cfg.upload.clipboard_upload_url_contents {
                std::thread::spawn(move || tasks::run_url_upload_job(job, trimmed));
            } else if is_url && self.cfg.upload.clipboard_upload_shorten_url {
                std::thread::spawn(move || tasks::run_shorten_job(job, trimmed));
            } else if is_url && self.cfg.upload.clipboard_upload_share_url {
                let _ = crate::upload::share_url(&self.cfg.upload.url_sharing, &trimmed);
            } else {
                std::thread::spawn(move || tasks::run_text_job(job, text));
            }
        }
    }

    // ------------------------------------------------------------------ recording

    fn record_or_stop(&mut self, ctx: &egui::Context, _out: RecordOutput, mode: overlay::Mode, wf: Option<u64>) {
        if self.recording.is_some() {
            self.stop_recording();
        } else {
            self.open_overlay(ctx, mode, wf);
        }
    }

    pub fn start_recording(&mut self, ctx: &egui::Context, region: Rect, output: RecordOutput, wf: Option<u64>) {
        if self.recording.is_some() || region.is_empty() {
            return;
        }
        let ts = self.task_settings(wf);
        let mut settings = self.cfg.record.clone();
        let ffmpeg = crate::paths::find_ffmpeg(&self.cfg.general.ffmpeg_path);
        let output = if matches!(output, RecordOutput::FfmpegMp4 | RecordOutput::WebM | RecordOutput::Mkv) && ffmpeg.is_none() {
            self.wins.add_toast(&self.cfg, Toast { title: t("FFmpeg not found").into(), text: t("Recording with the built-in MP4 encoder instead.").into(), ..Default::default() });
            settings.convert_btv_to_mp4 = false;
            RecordOutput::Mp4
        } else {
            output
        };
        let ext = crate::record::output_ext(output, settings.codec);
        let name = crate::namepattern::parse(&ts.name_pattern, &crate::namepattern::NameContext { width: region.w as u32, height: region.h as u32, process_name: "Recording", ..Default::default() });
        let out_path = crate::paths::unique_path(tasks::target_folder(&ts).join(format!("{}.{ext}", crate::paths::sanitize_file_name(&name))));
        let ctl = Arc::new(RecControl::default());
        let delay = settings.start_delay_s.max(if settings.show_countdown { 3.0 } else { 0.0 });
        let req = RecordRequest { region, output, settings, out_path, ffmpeg };
        let (ui, c2) = (self.ui.clone(), ctl.clone());
        let sound = self.cfg.general.play_sounds;
        std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let until = Instant::now() + Duration::from_secs_f32(delay);
                while Instant::now() < until {
                    if c2.abort.load(Ordering::Relaxed) || c2.stop.load(Ordering::Relaxed) {
                        c2.finished.store(true, Ordering::Relaxed);
                        ui.send(Cmd::Recorded(Ok(Option::None), wf));
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                if sound {
                    platform::play_sound(platform::SoundKind::RecordStart);
                }
                let r = crate::record::run(req, c2);
                ui.send(Cmd::Recorded(r, wf));
            })
            .ok();
        self.last_region = Some(region);
        self.recording = Some(Recording { ctl, region, output, started: Instant::now(), workflow: wf, countdown_until: (delay > 0.0).then(|| Instant::now() + Duration::from_secs_f32(delay)) });
        if let Some(t) = &mut self.tray {
            t.set_recording(true, &tf("Recording... ({0})", &[output.label()]));
        }
        ctx.request_repaint();
    }

    pub fn stop_recording(&mut self) {
        if let Some(r) = &self.recording {
            r.ctl.stop.store(true, Ordering::Relaxed);
        }
    }

    fn on_recorded(&mut self, ctx: &egui::Context, res: Result<Option<PathBuf>, String>, wf: Option<u64>) {
        self.recording = Option::None;
        if let Some(t) = &mut self.tray {
            t.set_recording(false, "");
        }
        match res {
            Ok(Some(p)) => {
                let job = self.job(wf, &p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                std::thread::spawn(move || tasks::run_file_job(job, p, true));
            }
            Ok(Option::None) => {}
            Err(e) => self.wins.add_toast(&self.cfg, Toast { title: t("Recording failed").into(), text: e, ..Default::default() }),
        }
        ctx.request_repaint();
    }

    fn save_replay(&mut self) {
        let Some(r) = &self.replay else {
            self.wins.add_toast(&self.cfg, Toast { title: t("Instant replay").into(), text: t("Instant replay is off. Enable it in Settings > Recording.").into(), ..Default::default() });
            return;
        };
        let ts = self.task_settings(Option::None);
        let name = crate::namepattern::parse("Replay_%y-%mo-%d_%h-%mi-%s", &Default::default());
        let btv = crate::paths::unique_path(tasks::target_folder(&ts).join(format!("{name}.btv")));
        match r.save(&btv) {
            Ok(()) => {
                let settings = self.cfg.record.clone();
                let job = self.job(Option::None, t("Instant replay"));
                std::thread::spawn(move || {
                    let mut out = btv.clone();
                    let mp4 = btv.with_extension("mp4");
                    if crate::record::export_btv_to_mp4(&btv, &mp4, &settings, &|_| {}).is_ok() {
                        let _ = std::fs::remove_file(&btv);
                        out = mp4;
                    }
                    tasks::run_file_job(job, out, true);
                });
            }
            Err(e) => self.wins.add_toast(&self.cfg, Toast { title: t("Instant replay").into(), text: e, ..Default::default() }),
        }
    }

    // ------------------------------------------------------------------ overlay results

    fn handle_overlay_result(&mut self, ctx: &egui::Context, res: overlay::OverlayResult) {
        use overlay::{Mode, OverlayResult as R};
        match res {
            R::Cancel => {}
            R::Image { img, rect, mode, wf, action } => {
                self.last_region = Some(rect);
                if self.cfg.general.play_sounds && mode.is_capture() {
                    platform::play_sound(platform::SoundKind::Capture);
                }
                let meta = tasks::CaptureMeta::from_foreground();
                match (mode, action) {
                    (_, Some(a)) => {
                        let mut ts = self.task_settings(wf);
                        ts.after_capture = match a {
                            overlay::QuickAction::Edit => vec![AfterCaptureTask::AnnotateImage, AfterCaptureTask::CopyImageToClipboard, AfterCaptureTask::SaveImageToFile],
                            overlay::QuickAction::Pin => vec![AfterCaptureTask::PinToScreen],
                            overlay::QuickAction::Ocr => vec![AfterCaptureTask::DoOCR],
                            overlay::QuickAction::Copy => vec![AfterCaptureTask::CopyImageToClipboard],
                            overlay::QuickAction::Save => vec![AfterCaptureTask::SaveImageToFile, AfterCaptureTask::CopyFilePathToClipboard],
                            overlay::QuickAction::Upload => vec![AfterCaptureTask::SaveImageToFile, AfterCaptureTask::UploadImageToHost],
                            overlay::QuickAction::Qr => vec![AfterCaptureTask::ScanQRCode],
                            overlay::QuickAction::Ai => vec![AfterCaptureTask::AnalyzeImage],
                            overlay::QuickAction::Capture => ts.after_capture.clone(),
                        };
                        if a == overlay::QuickAction::Upload && !ts.after_upload.contains(&AfterUploadTask::CopyURLToClipboard) {
                            ts.after_upload.push(AfterUploadTask::CopyURLToClipboard);
                        }
                        let job = tasks::JobCtx::new(self.ui.clone(), ts, self.history.clone(), &meta.window_title.clone());
                        std::thread::spawn(move || tasks::run_image_job(job, img, meta));
                    }
                    (Mode::Ocr, _) => {
                        let lang = self.cfg.capture.ocr_language.clone();
                        let (single, copy) = (self.cfg.capture.ocr_single_line, self.cfg.capture.ocr_auto_copy);
                        let ui = self.ui.clone();
                        std::thread::spawn(move || match crate::ocr::recognize(&img, &lang, single) {
                            Ok(text) => {
                                if copy {
                                    tasks::copy_text(&text);
                                }
                                ui.toast(Toast { title: t("Text copied").into(), text: text.chars().take(200).collect(), ..Default::default() });
                                ui.send(Cmd::Ui(UiRequest::ShowText { title: t("OCR result").into(), text, ocr: true }));
                            }
                            Err(e) => ui.toast(Toast { title: t("OCR").into(), text: e, ..Default::default() }),
                        });
                    }
                    (Mode::Qr, _) => {
                        let codes = crate::tools::qr::decode_qr(&img);
                        let text = if codes.is_empty() { t("No QR code found.").to_string() } else { codes.join("\n\n") };
                        if !codes.is_empty() {
                            tasks::copy_text(&codes.join("\n"));
                        }
                        self.wins.texts.push(windows::TextWin { id: rand::random(), title: t("QR code").into(), text, ocr: false });
                    }
                    (Mode::Pin, _) => self.wins.add_pin(img, &self.cfg),
                    _ => self.after_capture(img, meta, wf),
                }
            }
            R::Region { rect, mode, wf } => {
                self.last_region = Some(rect);
                match mode {
                    Mode::Record(out) => self.start_recording(ctx, rect, out, wf),
                    Mode::Scrolling => self.wins.scrolling = Some(windows::ScrollingCapture::new(rect, &self.cfg)),
                    Mode::AutoCapture => self.auto_capture = Some((Instant::now() - Duration::from_secs(3600), 0, rect)),
                    _ => {}
                }
            }
            R::Color { rgba, text } => {
                tasks::copy_text(&text);
                self.cfg.tools.recent_colors.retain(|c| *c != rgba);
                self.cfg.tools.recent_colors.insert(0, rgba);
                self.cfg.tools.recent_colors.truncate(16);
                self.mark_dirty();
                self.wins.add_toast(&self.cfg, Toast { title: t("Color copied").into(), text, ..Default::default() });
            }
        }
    }

    fn tick_auto_capture(&mut self, ctx: &egui::Context) {
        let Some((last, count, rect)) = self.auto_capture else { return };
        let interval = Duration::from_secs_f32(self.cfg.capture.auto_capture_interval_s.max(1.0));
        if last.elapsed() >= interval {
            let limit = self.cfg.capture.auto_capture_repeat_limit;
            if limit > 0 && count >= limit {
                self.auto_capture = Option::None;
                return;
            }
            let full = self.cfg.capture.auto_capture_fullscreen;
            self.auto_capture = Some((Instant::now(), count + 1, rect));
            self.delayed_capture(0.0, Option::None, move |cursor| if full { crate::capture::capture_fullscreen(cursor).map(|x| x.0) } else { crate::capture::capture_rect(rect, cursor) });
            ctx.request_repaint_after(interval);
        } else {
            ctx.request_repaint_after(interval.saturating_sub(last.elapsed()));
        }
    }
}

fn pick_image() -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg", "gif", "bmp", "webp", "tif", "tiff", "ico", "bti"]).pick_file()
}

fn collect_files(dir: &std::path::Path, out: &mut Vec<PathBuf>, depth: u32) {
    if depth > 8 {
        return;
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                collect_files(&p, out, depth + 1);
            } else {
                out.push(p);
            }
        }
    }
}

pub fn glob_match(pat: &str, name: &str) -> bool {
    // tiny "*" / "?" matcher for watch-folder filters
    fn m(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => m(&p[1..], n) || (!n.is_empty() && m(p, &n[1..])),
            (Some('?'), Some(_)) => m(&p[1..], &n[1..]),
            (Some(a), Some(b)) => a == b && m(&p[1..], &n[1..]),
            _ => false,
        }
    }
    m(&pat.chars().collect::<Vec<_>>(), &name.chars().collect::<Vec<_>>())
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let hwnd = self.root(frame);
        let startup_ready = self.startup_ready.take();
        if startup_ready.is_some() {
            if self.start_hidden {
                self.park(ctx);
                self.start_hidden = false;
            } else if hwnd != 0 {
                platform::set_tool_window(hwnd, false, None);
                // Saved Win32 coordinates are physical pixels, unlike ViewportBuilder points.
                if self.cfg.ui.window_pos.is_some() {
                    let rect = self.restore_bounds();
                    platform::set_window_rect(hwnd, rect, false, false);
                }
            }
        }
        while let Ok(cmd) = self.rx.try_recv() {
            self.handle(ctx, cmd);
        }
        if let Some(lang) = self.settings_state.language_changed.take() {
            let l = crate::i18n::set_language(&lang);
            theme::install_fonts(ctx, l);
            self.fonts_lang = l.to_string();
        }
        // main window close button → tray
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.cfg.general.close_to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.park(ctx);
            } else {
                self.exit(ctx);
            }
        }
        if !self.parked {
            pages::main_ui(self, ctx);
            if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
                let s = [r.width(), r.height()];
                if (s[0] - self.cfg.ui.window_size[0]).abs() > 2.0 || (s[1] - self.cfg.ui.window_size[1]).abs() > 2.0 {
                    if s[0] > 300.0 && s[1] > 200.0 {
                        self.cfg.ui.window_size = s;
                        self.mark_dirty();
                    }
                }
            }
        } else {
            egui::CentralPanel::default().show(ctx, |_| {});
        }
        // overlay
        if let Some(ov) = &mut self.overlay {
            ov.show(ctx, &self.cfg);
            if let Some(res) = ov.result.take() {
                self.overlay = Option::None;
                self.handle_overlay_result(ctx, res);
            }
        }
        // editors
        let mut i = 0;
        while i < self.editors.len() {
            let ew = &mut self.editors[i];
            let id = egui::ViewportId::from_hash_of(("editor", ew.editor.id));
            let mon = platform::monitors().into_iter().find(|m| m.primary).map(|m| m.work).unwrap_or(Rect::new(0, 0, 1600, 900));
            let (iw, ih) = ew.editor.image_size();
            let scale = platform::monitors().first().map(|m| m.scale).unwrap_or(1.0);
            let w = ((iw as f32 / scale) + 280.0).clamp(760.0, mon.w as f32 / scale * 0.92);
            let h = ((ih as f32 / scale) + 160.0).clamp(520.0, mon.h as f32 / scale * 0.92);
            let mut closed = false;
            ctx.show_viewport_immediate(id, egui::ViewportBuilder::default().with_title(format!("BTShareX - {}", t("Image editor"))).with_inner_size([w, h]).with_min_inner_size([640.0, 420.0]).with_icon(theme::icon_data()), |ctx, _| {
                ew.editor.show(ctx);
                if ctx.input(|i| i.viewport().close_requested()) {
                    closed = true;
                }
            });
            if ew.editor.pending_beautify {
                ew.editor.pending_beautify = false;
                let o = self.cfg.image.beautifier.clone();
                ew.editor.apply_to_image(|img| crate::effects::beautify(&img, &o));
            }
            if let Some(name) = ew.editor.pending_preset.take() {
                if let Some(p) = self.cfg.image.effect_presets.iter().find(|p| p.name == name).cloned() {
                    ew.editor.apply_to_image(|img| crate::effects::apply_preset(img, &p));
                }
            }
            if closed && ew.editor.output.is_none() {
                ew.editor.output = Some(EditorOutput { action: crate::editor::EditorAction::Cancel, image: RgbaImage::new(1, 1), animated_gif: Option::None });
            }
            if let Some(out) = ew.editor.output.take() {
                let ew = self.editors.remove(i);
                match ew.reply {
                    Some(r) => {
                        let _ = r.send(Some(out));
                    }
                    Option::None => self.standalone_editor_output(out, ew.workflow),
                }
                continue;
            }
            i += 1;
        }
        // other windows
        let mut wins = std::mem::take(&mut self.wins);
        wins.show(ctx, self);
        let added = std::mem::take(&mut self.wins);
        self.wins = wins;
        self.wins.merge(added);
        // recording UI
        if self.recording.is_some() {
            windows::recording_ui(self, ctx);
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.tick_auto_capture(ctx);
        if self.cfg_dirty {
            let remaining = Duration::from_secs(2).saturating_sub(self.last_save.elapsed());
            if remaining.is_zero() {
                self.save_config();
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        if let Some(deadline) = self.trim_at {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.trim_at = None;
                if self.recording.is_none() && self.editors.is_empty() {
                    platform::trim_memory();
                }
            } else {
                ctx.request_repaint_after(remaining);
            }
        }
        if let Some(ready) = startup_ready {
            let _ = ready.send(());
            self.first_frame_time = self.boot.elapsed();
            log::info(&format!("Startup to first frame: {} ms", self.first_frame_time.as_millis()));
        }
    }
}

impl App {
    fn standalone_editor_output(&mut self, out: EditorOutput, wf: Option<u64>) {
        use crate::editor::EditorAction as E;
        let mut ts = self.task_settings(wf);
        ts.after_capture.retain(|t| *t != AfterCaptureTask::AnnotateImage);
        ts.after_capture = match out.action {
            E::Cancel => return,
            E::Done => ts.after_capture,
            E::Save => vec![AfterCaptureTask::SaveImageToFile],
            E::SaveAs => vec![AfterCaptureTask::SaveImageToFileWithDialog],
            E::Copy => vec![AfterCaptureTask::CopyImageToClipboard],
            E::Upload => vec![AfterCaptureTask::SaveImageToFile, AfterCaptureTask::UploadImageToHost],
            E::Pin => vec![AfterCaptureTask::PinToScreen],
            E::Print => vec![AfterCaptureTask::SaveImageToFile, AfterCaptureTask::SendImageToPrinter],
        };
        if let Some(gif) = out.animated_gif {
            // animated result: save the GIF directly
            let dir = tasks::target_folder(&ts);
            let name = crate::namepattern::parse(&ts.name_pattern, &Default::default());
            let p = crate::paths::unique_path(dir.join(format!("{}.gif", crate::paths::sanitize_file_name(&name))));
            if std::fs::write(&p, gif).is_ok() {
                let job = tasks::JobCtx::new(self.ui.clone(), ts.clone(), self.history.clone(), t("Animated image"));
                let upload = ts.after_capture.contains(&AfterCaptureTask::UploadImageToHost);
                if upload {
                    std::thread::spawn(move || tasks::run_file_job(job, p, false));
                } else {
                    let _ = platform::clipboard_set_files(&[p.clone()]);
                    self.wins.add_toast(&self.cfg, Toast { title: t("Animated GIF saved").into(), text: p.display().to_string(), file: Some(p), ..Default::default() });
                }
            }
            return;
        }
        let job = tasks::JobCtx::new(self.ui.clone(), ts, self.history.clone(), t("Edited image"));
        let img = out.image;
        std::thread::spawn(move || tasks::run_image_job(job, img, Default::default()));
    }
}


fn main_window_bounds(monitors: &[platform::Monitor], pos: Option<[f32; 2]>, size: [f32; 2], frame: fn(f32) -> (i32, i32)) -> Rect {
    // The title bar must remain reachable, including on monitors left of the primary.
    let saved = pos.and_then(|[x, y]| {
        let (x, y) = (x as i32, y as i32);
        monitors.iter().find(|m| m.work.contains(x.saturating_add(50), y.saturating_add(20)))
            .map(|m| (m, x, y))
    });
    let monitor = saved.map(|(m, _, _)| m)
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first());
    let (area, scale) = monitor.map(|m| (m.work, m.scale)).unwrap_or((Rect::new(0, 0, 1280, 800), 1.0));
    let (dw, dh) = frame(scale);
    let w = ((size[0].max(600.0) * scale).round() as i32).saturating_add(dw).min(area.w);
    let h = ((size[1].max(420.0) * scale).round() as i32).saturating_add(dh).min(area.h);
    let (x, y) = match saved {
        Some((_, x, y)) => (x.clamp(area.x, area.right() - w), y.clamp(area.y, area.bottom() - h)),
        None => (area.x + (area.w - w) / 2, area.y + (area.h - h) / 2),
    };
    Rect::new(x, y, w, h)
}

#[test]
fn restores_reachable_window_in_physical_pixels() {
    let monitor = |work, primary, scale| platform::Monitor {
        rect: work, work, primary, scale, name: String::new(),
    };
    let screens = [
        monitor(Rect::new(0, 0, 1920, 1040), true, 1.25),
        monitor(Rect::new(-1600, 0, 1600, 900), false, 1.0),
    ];
    let bounds = |pos| main_window_bounds(&screens, Some(pos), [800.0, 600.0], |_| (0, 0));
    assert_eq!(main_window_bounds(&screens, None, [800.0, 600.0], |_| (18, 47)), Rect::new(451, 121, 1018, 797));
    assert_eq!(bounds([-18732.0, -18750.0]), Rect::new(460, 145, 1000, 750));
    assert_eq!(bounds([-1500.0, 80.0]), Rect::new(-1500, 80, 800, 600));
    assert_eq!(bounds([100.0, 80.0]), Rect::new(100, 80, 1000, 750));
    assert_eq!(bounds([1800.0, 900.0]), Rect::new(920, 290, 1000, 750));
}
