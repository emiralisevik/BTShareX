//! Developer-only diagnostics and renderer experiments.

use super::{debug_versions::DebugVersions, theme, App, TaskStatus, Toast};
use crate::config::{log, Config};
use crate::i18n::{t, tf};
use crate::platform;
use egui::{Color32, RichText};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Panel {
    #[default]
    Diagnostics,
    Logs,
    Live,
    Lab,
    Versions,
}

#[derive(Default)]
pub struct DebugState {
    panel: Panel,
    versions: DebugVersions,
    snapshot: Option<Snapshot>,
    logs: Option<Vec<String>>,
    log_filter: String,
    warnings_only: bool,
    original_spacing: Option<f32>,
    original_tessellation: Option<egui::epaint::TessellationOptions>,
    layout_tweaked: bool,
    hud_enabled: bool,
    rainbow_trail: bool,
    trail: std::collections::VecDeque<(Instant, egui::Pos2)>,
    hud_meter: FrameMeter,
    lab: Lab,
}

impl DebugState {
    pub fn reset_live(&mut self, ctx: &egui::Context, cfg: &Config) {
        if self.layout_tweaked {
            ctx.set_zoom_factor(cfg.ui.scale.clamp(0.6, 2.5));
            let animation_time = if cfg.ui.reduce_motion || cfg.general.low_resource_mode { 0.0 } else { 0.06 };
            ctx.style_mut(|style| {
                style.animation_time = animation_time;
                if let Some(spacing) = self.original_spacing.take() {
                    style.spacing.item_spacing.y = spacing;
                }
            });
            self.layout_tweaked = false;
        }
        if let Some(options) = self.original_tessellation.take() {
            ctx.tessellation_options_mut(|current| *current = options);
        }
        self.hud_enabled = false;
        self.rainbow_trail = false;
        self.trail.clear();
        self.hud_meter = FrameMeter::default();
        ctx.request_repaint();
    }
}

pub fn show(app: &mut App, ui: &mut egui::Ui, state: &mut DebugState) -> bool {
    ui.horizontal_wrapped(|ui| {
        for (panel, label) in [
            (Panel::Diagnostics, t("Diagnostics")),
            (Panel::Logs, t("Logs")),
            (Panel::Live, t("Live tweaks")),
            (Panel::Lab, t("Experiments")),
            (Panel::Versions, t("Versions")),
        ] {
            ui.selectable_value(&mut state.panel, panel, label);
        }
    });
    ui.add_space(8.0);
    match state.panel {
        Panel::Diagnostics => diagnostics(app, ui, state),
        Panel::Logs => logs(ui, state),
        Panel::Live => live(ui, state, &app.cfg),
        Panel::Lab => state.lab.show(app, ui),
        Panel::Versions => state.versions.show(ui, app),
    }
    ui.add_space(12.0);
    theme::divider(ui);
    ui.add_space(7.0);
    ui.button(t("Disable developer options")).clicked()
}

struct ProcessSample {
    resident: u64,
    peak_resident: u64,
    private: u64,
    cpu_ticks: u64,
    sampled_at: Instant,
}

impl ProcessSample {
    fn read() -> Option<Self> {
        let process = unsafe { GetCurrentProcess() };
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe {
            if !K32GetProcessMemoryInfo(
                process,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
            .as_bool()
            {
                return None;
            }
            GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user).ok()?;
        }
        let ticks = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
        Some(Self {
            resident: counters.WorkingSetSize as u64,
            peak_resident: counters.PeakWorkingSetSize as u64,
            private: counters.PrivateUsage as u64,
            cpu_ticks: ticks(kernel) + ticks(user),
            sampled_at: Instant::now(),
        })
    }

    fn cores_since(&self, before: &Self) -> f64 {
        let seconds = self.sampled_at.duration_since(before.sampled_at).as_secs_f64();
        self.cpu_ticks.saturating_sub(before.cpu_ticks) as f64 / (seconds.max(f64::EPSILON) * 10_000_000.0)
    }
}

struct Snapshot {
    rows: Vec<(&'static str, String)>,
    process: Option<ProcessSample>,
    monitors: Vec<String>,
}

impl Snapshot {
    fn read(app: &App, ctx: &egui::Context, previous: Option<&Self>) -> Self {
        let viewport = ctx.screen_rect();
        let mut rows = vec![
            (t("BTShareX version"), env!("CARGO_PKG_VERSION").to_owned()),
            (t("Process ID"), std::process::id().to_string()),
            (t("Uptime"), format!("{:.1} s", app.boot.elapsed().as_secs_f64())),
            (t("Running renderer"), app.renderer_name.clone()),
            (t("Renderer ready"), format!("{} ms", app.renderer_ready.as_millis())),
            (t("First UI update"), format!("{} ms", app.first_frame_time.as_millis())),
            (t("Viewport size"), format!("{:.0} × {:.0} pt @ {:.2}×", viewport.width(), viewport.height(), ctx.pixels_per_point())),
            (t("Logical processors"), std::thread::available_parallelism().map_or_else(|_| "—".to_owned(), |n| n.to_string())),
            (t("Active jobs"), app.tasks.iter().filter(|task| task.status == TaskStatus::Working).count().to_string()),
            (t("Open editors"), app.editors.len().to_string()),
            (t("Watch folders"), app.watchers.len().to_string()),
            (t("Hotkey conflicts"), app.hotkeys_failed().len().to_string()),
            (t("Recording"), if app.recording.is_some() { t("On") } else { t("Off") }.to_owned()),
            (t("Replay buffer"), app.replay.as_ref().map_or_else(|| t("Off").into(), |r| crate::paths::human_size(r.buffered_bytes() as u64))),
            (t("Instant replay"), if app.replay.is_some() { t("On") } else { t("Off") }.to_owned()),
        ];
        let process = ProcessSample::read();
        if let Some(sample) = &process {
            let mib = |bytes| format!("{:.1} MiB", bytes as f64 / 1_048_576.0);
            rows.extend([
                (t("Working set"), mib(sample.resident)),
                (t("Peak working set"), mib(sample.peak_resident)),
                (t("Private committed memory"), mib(sample.private)),
                (t("CPU time"), format!("{:.2} s", sample.cpu_ticks as f64 / 10_000_000.0)),
            ]);
            if let Some(before) = previous.and_then(|sample| sample.process.as_ref()) {
                rows.push((t("CPU since previous sample"), tf("{0}% of one core", &[&format!("{:.1}", sample.cores_since(before) * 100.0)])));
            }
        } else {
            rows.push((t("Process resources"), t("Unavailable").to_owned()));
        }
        let monitors = platform::monitors()
            .into_iter()
            .map(|m| format!("{} · {} × {} px · {:.0}% · ({}, {})", m.name, m.rect.w, m.rect.h, m.scale * 100.0, m.rect.x, m.rect.y))
            .collect();
        Self { rows, process, monitors }
    }

    fn report(&self) -> String {
        use std::fmt::Write;
        let mut report = String::new();
        for (label, value) in &self.rows {
            let _ = writeln!(report, "{label}\t{value}");
        }
        for monitor in &self.monitors {
            let _ = writeln!(report, "{}\t{monitor}", t("Display"));
        }
        report
    }
}

fn diagnostics(app: &mut App, ui: &mut egui::Ui, state: &mut DebugState) {
    let ctx = ui.ctx().clone();
    ui.horizontal_wrapped(|ui| {
        if ui.button(t("Refresh snapshot")).clicked() || state.snapshot.is_none() {
            state.snapshot = Some(Snapshot::read(app, &ctx, state.snapshot.as_ref()));
        }
        if let Some(snapshot) = &state.snapshot {
            if ui.button(t("Copy system summary")).on_hover_text(t("Copies counts and resource measurements.")).clicked() {
                ctx.copy_text(snapshot.report());
            }
        }
    });
    if let Some(snapshot) = &state.snapshot {
        egui::Grid::new("debug-process").num_columns(2).striped(true).show(ui, |ui| {
            for (label, value) in &snapshot.rows {
                ui.label(*label);
                ui.monospace(value);
                ui.end_row();
            }
        });
        ui.collapsing(t("Displays"), |ui| {
            for monitor in &snapshot.monitors {
                ui.monospace(monitor);
            }
        });
    }
    ui.collapsing(t("UI repaint causes"), |ui| {
        let causes = ctx.repaint_causes();
        if causes.is_empty() {
            ui.label(t("No repaint causes reported."));
        }
        for cause in causes {
            ui.monospace(cause.to_string());
        }
    });
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(t("Open data folder")).clicked() {
            platform::open_path(&crate::paths::data_dir());
        }
        if ui.button(t("Clear gallery cache")).on_hover_text(t("Reloads thumbnails the next time you open Captures.")).clicked() {
            app.pages_state.release_memory();
        }
    });
}

fn logs(ui: &mut egui::Ui, state: &mut DebugState) {
    ui.horizontal_wrapped(|ui| {
        if ui.button(t("Refresh logs")).clicked() || state.logs.is_none() {
            let mut recent = log::lines();
            recent.drain(..recent.len().saturating_sub(120));
            state.logs = Some(recent);
        }
        if ui.button(t("Open logs folder")).clicked() {
            platform::open_path(&crate::paths::logs_dir());
        }
        ui.checkbox(&mut state.warnings_only, t("Warnings and errors only"));
    });
    ui.add(egui::TextEdit::singleline(&mut state.log_filter).hint_text(t("Filter recent messages")));
    ui.label(RichText::new(t("Logs may contain local paths or URLs.")).small().color(theme::tokens(ui.ctx()).muted));
    let filter = state.log_filter.trim().to_lowercase();
    egui::ScrollArea::vertical().id_salt("debug-log").max_height(280.0).show(ui, |ui| {
        let mut any = false;
        for line in state.logs.iter().flatten().rev() {
            let error = line.contains(" [ERROR] ");
            let warn = line.contains(" [WARN] ");
            if (state.warnings_only && !warn && !error) || (!filter.is_empty() && !line.to_lowercase().contains(&filter)) {
                continue;
            }
            let tk = theme::tokens(ui.ctx());
            let color = if error { tk.red.1 } else if warn { tk.amber.1 } else { tk.text };
            ui.add(egui::Label::new(RichText::new(line).monospace().small().color(color)).wrap());
            any = true;
        }
        if !any {
            ui.label(t("No matching log messages."));
        }
    });
}

fn live(ui: &mut egui::Ui, state: &mut DebugState, cfg: &Config) {
    let ctx = ui.ctx().clone();
    ui.label(t("Try changes to the running interface. These controls affect this session."));
    let style = ctx.style();
    let mut zoom = ctx.zoom_factor();
    let mut animation = style.animation_time * 1000.0;
    let mut spacing = style.spacing.item_spacing.y;
    if ui.add(egui::Slider::new(&mut zoom, 0.75..=1.75).text(t("Zoom")).suffix("×")).changed() {
        ctx.set_zoom_factor(zoom);
        state.layout_tweaked = true;
    }
    let time_changed = ui.add(egui::Slider::new(&mut animation, 0.0..=250.0).text(t("Animation time")).suffix(" ms")).changed();
    let spacing_changed = ui.add(egui::Slider::new(&mut spacing, 2.0..=14.0).text(t("Vertical spacing")).suffix(" pt")).changed();
    if time_changed || spacing_changed {
        if spacing_changed {
            state.original_spacing.get_or_insert(style.spacing.item_spacing.y);
        }
        ctx.style_mut(|style| {
            style.animation_time = animation / 1000.0;
            style.spacing.item_spacing.y = spacing;
        });
        state.layout_tweaked = true;
    }
    let current = ctx.tessellation_options(|o| *o);
    let mut options = current;
    ui.checkbox(&mut options.feathering, t("Smooth shape edges"));
    ui.checkbox(&mut options.round_text_to_pixels, t("Snap text to pixels"));
    ui.checkbox(&mut options.debug_paint_clip_rects, t("Outline clipping rectangles"));
    ui.checkbox(&mut options.debug_paint_text_rects, t("Outline text rectangles"));
    if current != options {
        state.original_tessellation.get_or_insert(current);
        ctx.tessellation_options_mut(|o| *o = options);
    }
    if ui.checkbox(&mut state.hud_enabled, t("Frame and pointer overlay"))
        .on_hover_text(t("Schedules repaints while the main window is visible.")).changed()
    {
        state.hud_meter = FrameMeter::default();
    }
    if ui.checkbox(&mut state.rainbow_trail, t("Rainbow pointer trail")).changed() {
        state.trail.clear();
    }
    if ui.button(t("Reset live tweaks")).clicked() {
        state.reset_live(&ctx, cfg);
    }
}

#[derive(Default)]
struct FrameMeter {
    window: Option<(Instant, u64)>,
    rate: Option<f64>,
}

impl FrameMeter {
    fn sample(&mut self, ctx: &egui::Context) -> Option<f64> {
        let passes = ctx.cumulative_pass_nr();
        let now = Instant::now();
        let (start, start_passes) = *self.window.get_or_insert((now, passes));
        let elapsed = now.duration_since(start);
        if elapsed >= Duration::from_millis(500) {
            self.rate = Some(passes.saturating_sub(start_passes) as f64 / elapsed.as_secs_f64());
            self.window = Some((now, passes));
        }
        self.rate
    }
}

pub fn draw_hud(ctx: &egui::Context, state: &mut DebugState) {
    if state.rainbow_trail {
        let now = Instant::now();
        let lifetime = Duration::from_millis(380);
        state.trail.retain(|(at, _)| now.duration_since(*at) < lifetime);
        if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            if let Some(pos) = ctx.pointer_hover_pos() {
                if state.trail.len() == 48 {
                    state.trail.pop_front();
                }
                state.trail.push_back((now, pos));
            }
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("pointer-trail")));
        for &(at, pos) in &state.trail {
            let age = now.duration_since(at).as_secs_f32() / lifetime.as_secs_f32();
            let color = egui::ecolor::Hsva::new(age, 0.75, 1.0, 0.8 * (1.0 - age));
            painter.circle_filled(pos, 5.0 * (1.0 - age), Color32::from(color));
        }
        if !state.trail.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
    if !state.hud_enabled {
        return;
    }
    let rate = state.hud_meter.sample(ctx).map_or_else(|| "—".to_owned(), |rate| format!("{rate:.1}"));
    let pointer = ctx.pointer_hover_pos().map_or_else(|| "—".to_owned(), |pos| format!("{:.0}, {:.0}", pos.x, pos.y));
    egui::Area::new(egui::Id::new("btsharex-debug-hud"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-10.0, -10.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(&ctx.style()).show(ui, |ui| {
                ui.monospace(tf("{0} UI passes/s", &[&rate]));
                ui.monospace(tf("Pointer {0} pt", &[&pointer]));
            });
        });
    ctx.request_repaint_after(Duration::from_millis(16));
}

struct Lab {
    moving: bool,
    density: usize,
    meter: FrameMeter,
    codec_worker: Option<crossbeam_channel::Receiver<Result<Vec<CodecResult>, String>>>,
    codec_result: Option<Result<Vec<CodecResult>, String>>,
    message: Option<&'static str>,
}

impl Default for Lab {
    fn default() -> Self {
        Self {
            moving: false,
            density: 8,
            meter: FrameMeter::default(),
            codec_worker: None,
            codec_result: None,
            message: None,
        }
    }
}

impl Lab {
    fn show(&mut self, app: &mut App, ui: &mut egui::Ui) {
        if let Some(worker) = &self.codec_worker {
            match worker.try_recv() {
                Ok(result) => {
                    self.codec_result = Some(result);
                    self.codec_worker = None;
                }
                Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.codec_result = Some(Err(t("The codec test ended early.").into()));
                    self.codec_worker = None;
                }
                Err(crossbeam_channel::TryRecvError::Empty) => (),
            }
        }

        egui::CollapsingHeader::new(t("Render playground")).default_open(true).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut self.moving, t("Animate")).changed() {
                    self.meter = FrameMeter::default();
                }
                ui.add(egui::Slider::new(&mut self.density, 3..=24).text(t("Grid density")));
            });
            let width = ui.available_width().clamp(1.0, 360.0);
            let (response, painter) = ui.allocate_painter(egui::vec2(width, width * 0.44), egui::Sense::hover());
            let canvas = response.rect;
            let phase = if self.moving {
                ui.ctx().request_repaint_after(Duration::from_millis(16));
                ui.input(|input| input.time.rem_euclid(12.0) as f32 * std::f32::consts::TAU / 12.0)
            } else {
                0.0
            };
            let side = self.density as f32;
            let cell = canvas.size() / side;
            let target = response.hover_pos();
            painter.rect_filled(canvas, 6, theme::tokens(ui.ctx()).panel);
            for y in 0..self.density {
                for x in 0..self.density {
                    let center = canvas.min + egui::vec2((x as f32 + 0.5) * cell.x, (y as f32 + 0.5) * cell.y);
                    let wave = (x as f32 * 0.31 + y as f32 * 0.55 + phase).sin() * 0.5 + 0.5;
                    let nearby = target.is_some_and(|p| p.distance(center) < 30.0);
                    let color = if nearby { Color32::GOLD } else { Color32::from_rgb(50, (65.0 + wave * 165.0) as u8, 205) };
                    painter.circle_filled(center, cell.y.min(cell.x) * (0.18 + wave * 0.25), color);
                }
            }
            let shapes = (self.density * self.density).to_string();
            if let Some(rate) = self.moving.then(|| self.meter.sample(ui.ctx())).flatten() {
                ui.label(tf("{0} circles · {1} UI passes/s", &[&shapes, &format!("{rate:.1}")]));
            } else {
                ui.label(tf("{0} circles", &[&shapes]));
            }
        });

        ui.collapsing(t("Capture fixtures"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("Open test pattern in editor")).clicked() {
                    app.open_editor(test_pattern(), t("Debug test pattern"), None, None);
                }
                if ui.add_enabled(self.codec_worker.is_none(), egui::Button::new(t("Benchmark PNG and BTI"))).clicked() {
                    self.run_codecs(ui.ctx());
                }
            });
            if self.codec_worker.is_some() {
                ui.label(t("Timing a synthetic image round trip…"));
            }
            if let Some(result) = &self.codec_result {
                match result {
                    Ok(rows) => {
                        egui::Grid::new("debug-codecs").num_columns(4).striped(true).show(ui, |ui| {
                            for label in [t("Codec"), t("Encoded size"), t("Encode"), t("Decode")] {
                                ui.strong(label);
                            }
                            ui.end_row();
                            for row in rows {
                                ui.label(row.name);
                                ui.monospace(crate::paths::human_size(row.bytes as u64));
                                ui.monospace(format!("{:.2} ms", row.encode.as_secs_f64() * 1000.0));
                                ui.monospace(format!("{:.2} ms", row.decode.as_secs_f64() * 1000.0));
                                ui.end_row();
                            }
                        });
                    }
                    Err(error) => {
                        ui.colored_label(theme::tokens(ui.ctx()).red.1, error);
                    }
                }
            }
        });

        ui.collapsing(t("Test signals"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui.button(t("Send test notification")).clicked() {
                    app.wins.add_toast(&app.cfg, Toast {
                        title: t("Test notification").into(),
                        text: t("This notification came from Debug.").into(),
                        ..Default::default()
                    });
                    self.message = Some(t("The test notification uses your normal notification settings."));
                }
                if ui.button(t("Write test log messages")).clicked() {
                    log::info("Debug panel test info");
                    log::warn("Debug panel test warning");
                    self.message = Some(t("Wrote an info entry and a warning to the log."));
                }
            });
            if let Some(message) = self.message {
                ui.label(message);
            }
        });
    }

    fn run_codecs(&mut self, ctx: &egui::Context) {
        let (send, receive) = crossbeam_channel::bounded(1);
        let ctx = ctx.clone();
        match std::thread::Builder::new().name("debug-codecs".into()).spawn(move || {
            let _ = send.send(benchmark_codecs());
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }) {
            Ok(_) => self.codec_worker = Some(receive),
            Err(error) => self.codec_result = Some(Err(error.to_string())),
        }
    }
}

fn test_pattern() -> image::RgbaImage {
    const COLORS: [[u8; 3]; 8] = [
        [235, 235, 235], [235, 210, 45], [50, 205, 215], [55, 190, 90],
        [192, 67, 185], [230, 75, 64], [44, 80, 207], [26, 28, 33],
    ];
    image::RgbaImage::from_fn(960, 540, |x, y| {
        let [r, g, b] = if y < 320 {
            COLORS[(x / 120) as usize]
        } else if y < 435 {
            let gray = (x * 255 / 959) as u8;
            [gray, gray, gray]
        } else if (x / 16 + y / 16) % 2 == 0 {
            [242, 242, 242]
        } else {
            [24, 24, 24]
        };
        image::Rgba([r, g, b, 255])
    })
}

struct CodecResult {
    name: &'static str,
    bytes: usize,
    encode: Duration,
    decode: Duration,
}

fn benchmark_codecs() -> Result<Vec<CodecResult>, String> {
    use image::ImageEncoder;
    let image = test_pattern();
    let mut results = Vec::with_capacity(2);
    for name in ["PNG", "BTI"] {
        let start = Instant::now();
        let encoded = if name == "BTI" {
            crate::codec::bti::encode(&image)
        } else {
            let mut encoded = Vec::new();
            image::codecs::png::PngEncoder::new(&mut encoded)
                .write_image(image.as_raw(), image.width(), image.height(), image::ExtendedColorType::Rgba8)
                .map_err(|error| error.to_string())?;
            encoded
        };
        let encode = start.elapsed();
        let start = Instant::now();
        let decoded = crate::codec::load_image_bytes(&encoded)?;
        let decode = start.elapsed();
        if decoded != image {
            return Err(tf("{0} round-trip pixels differ from the test image.", &[name]));
        }
        results.push(CodecResult { name, bytes: encoded.len(), encode, decode });
    }
    Ok(results)
}
