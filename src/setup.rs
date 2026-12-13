//! Installer / uninstaller. `setup.exe` (setup-stub) extracts BTShareX.exe to a temp folder
//! and runs it with `--setup`; this module is that wizard. Installs per user (no admin):
//! %LOCALAPPDATA%\Programs\BTShareX, Start menu / desktop shortcuts, an "Apps & features"
//! entry, optional sticker packs (downloaded from their sources).

use crate::app::icons::{self, Ic};
use crate::app::theme::{self, heading, tokens};
use crate::i18n::{t, tf};
use crate::platform::CREATE_NO_WINDOW;
use crate::stickers::{PackDef, StickerAnim, PACKS};
use egui::{RichText, Vec2};
use parking_lot::Mutex;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\BTShareX";
const LICENSE_TEXT: &str = include_str!("../LICENSE");

pub fn default_install_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(r"C:\Users\Public")).join("Programs").join("BTShareX")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Existing,
    ConfirmDelete,
    Deleting,
    Deleted,
    Welcome,
    Options,
    Stickers,
    Installing,
    Done,
}

struct PackPreview {
    loading: bool,
    items: Vec<(String, Option<StickerAnim>)>,
    textures: Vec<Option<egui::TextureHandle>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StepState {
    Pending,
    Running,
    Done,
    Failed,
}

#[derive(Default)]
struct Progress {
    fraction: f32,
    message: String,
    done: bool,
    error: Option<String>,
    /// checklist shown on the Installing page
    steps: Vec<(String, StepState)>,
}

impl Progress {
    fn begin(&mut self, i: usize, f: f32) {
        if let Some(s) = self.steps.get_mut(i) {
            s.1 = StepState::Running;
        }
        self.fraction = f;
    }
    fn end(&mut self, i: usize, ok: bool) {
        if let Some(s) = self.steps.get_mut(i) {
            s.1 = if ok { StepState::Done } else { StepState::Failed };
        }
    }
}

struct Wizard {
    source: PathBuf,
    step: Step,
    lang: String,
    install_dir: String,
    desktop: bool,
    start_menu: bool,
    autostart: bool,
    launch: bool,
    selected: Vec<bool>,
    previews: Vec<Arc<Mutex<PackPreview>>>,
    previews_started: bool,
    show_license: bool,
    progress: Arc<Mutex<Progress>>,
    t0: Instant,
    crying: Arc<Mutex<Option<StickerAnim>>>,
    crying_tex: Option<egui::TextureHandle>,
}

/// Runs the setup wizard window. `source` = the extracted BTShareX.exe to install.
pub fn run(source: PathBuf) {
    let cfg = crate::config::Config::default();
    let mut w = Wizard {
        source,
        step: if default_install_dir().join("BTShareX.exe").exists() { Step::Existing } else { Step::Welcome },
        lang: "auto".into(),
        install_dir: default_install_dir().display().to_string(),
        desktop: true,
        start_menu: true,
        autostart: true,
        launch: true,
        selected: PACKS.iter().map(|_| false).collect(),
        previews: PACKS.iter().map(|_| Arc::new(Mutex::new(PackPreview { loading: true, items: vec![], textures: vec![] }))).collect(),
        previews_started: false,
        show_license: false,
        progress: Arc::new(Mutex::new(Progress::default())),
        t0: Instant::now(),
        crying: Arc::new(Mutex::new(None)),
        crying_tex: None,
    };
    let lang = crate::i18n::set_language("auto");
    let vb = egui::ViewportBuilder::default().with_title("BTShareX Setup").with_inner_size([680.0, 520.0]).with_resizable(false).with_maximize_button(false).with_icon(theme::icon_data());
    let options = eframe::NativeOptions { viewport: vb, renderer: eframe::Renderer::Wgpu, wgpu_options: theme::wgpu_options(), ..Default::default() };
    let mut styled = false;
    let _ = eframe::run_simple_native("BTShareX Setup", options, move |ctx, _| {
        if !styled {
            // fonts must exist before the first serif heading is laid out
            styled = true;
            theme::apply(ctx, &cfg);
            theme::install_fonts(ctx, lang);
            ctx.request_repaint();
            return;
        }
        w.ui(ctx);
    });
}

impl Wizard {
    fn ui(&mut self, ctx: &egui::Context) {
        let tk = tokens(ctx);
        egui::TopBottomPanel::bottom("nav").exact_height(58.0).frame(egui::Frame::default().fill(tk.panel).inner_margin(egui::Margin::symmetric(22, 14)).stroke(egui::Stroke::new(1.0, tk.border))).show(ctx, |ui| self.nav(ui));
        egui::CentralPanel::default().frame(egui::Frame::default().fill(tk.canvas).inner_margin(egui::Margin::symmetric(30, 24))).show(ctx, |ui| match self.step {
            Step::Welcome => self.welcome(ui),
            Step::Options => self.options(ui),
            Step::Stickers => self.stickers(ui),
            Step::Installing => self.installing(ui),
            Step::Done => self.done(ui),
            Step::Existing => self.existing(ui),
            Step::ConfirmDelete => self.confirm_delete(ui),
            Step::Deleting => self.installing(ui),
            Step::Deleted => self.deleted(ui),
        });
        if self.show_license {
            let mut open = true;
            egui::Window::new(t("License")).open(&mut open).default_size([560.0, 380.0]).collapsible(false).show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| ui.label(RichText::new(LICENSE_TEXT).monospace().size(11.0)));
            });
            self.show_license = open;
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        ui.horizontal(|ui| {
            let steps = [Step::Welcome, Step::Options, Step::Stickers, Step::Installing, Step::Done];
            let cur = steps.iter().position(|s| *s == self.step).unwrap_or(0);
            for i in 0..steps.len() {
                let (r, _) = ui.allocate_exact_size(Vec2::new(22.0, 8.0), egui::Sense::hover());
                ui.painter().rect_filled(egui::Rect::from_center_size(r.center(), Vec2::new(if i == cur { 18.0 } else { 8.0 }, 6.0)), 3.0, if i <= cur { tk.text } else { tk.border });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match self.step {
                Step::Welcome => {
                    if theme::primary(ui, t("Continue")).clicked() {
                        self.step = Step::Options;
                    }
                }
                Step::Options => {
                    if theme::primary(ui, t("Continue")).clicked() {
                        self.step = Step::Stickers;
                    }
                    if ui.button(t("Back")).clicked() {
                        self.step = Step::Welcome;
                    }
                }
                Step::Stickers => {
                    let any = self.selected.iter().any(|s| *s);
                    if theme::primary(ui, if any { t("Install") } else { t("Install without stickers") }).clicked() {
                        self.start_install();
                    }
                    if any && ui.button(t("Skip")).clicked() {
                        self.selected.iter_mut().for_each(|s| *s = false);
                        self.start_install();
                    }
                    if ui.button(t("Back")).clicked() {
                        self.step = Step::Options;
                    }
                }
                Step::Installing => {
                    ui.add_enabled(false, egui::Button::new(t("Installing")));
                }
                Step::Existing => {
                    if ui.button(t("Close")).clicked() {
                        std::process::exit(0);
                    }
                }
                Step::ConfirmDelete => {
                    if theme::primary(ui, t("Yes, delete it")).clicked() {
                        self.start_delete();
                    }
                    if ui.button(t("No, keep it")).clicked() {
                        self.step = Step::Existing;
                    }
                }
                Step::Deleting => {
                    ui.add_enabled(false, egui::Button::new(t("Deleting")));
                }
                Step::Deleted => {
                    if theme::primary(ui, t("Close")).clicked() {
                        std::process::exit(0);
                    }
                }
                Step::Done => {
                    if theme::primary(ui, t("Finish")).clicked() {
                        if self.launch {
                            let exe = PathBuf::from(&self.install_dir).join("BTShareX.exe");
                            let _ = Command::new(exe).spawn();
                        }
                        std::process::exit(0);
                    }
                    ui.checkbox(&mut self.launch, t("Open BTShareX now"));
                }
            });
        });
    }

    fn existing(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), egui::Sense::hover());
            let tx = ui.ctx().load_texture("emblem", egui::ColorImage::from_rgba_unmultiplied([96, 96], &crate::icon::emblem_rgba(96, false)), egui::TextureOptions::LINEAR);
            ui.painter().image(tx.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
            ui.add_space(14.0);
            ui.label(heading(t("BTShareX is already installed"), 26.0).color(tk.text));
            ui.add_space(4.0);
            ui.label(RichText::new(t("Here to change something?")).color(tk.muted));
            ui.add_space(26.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 2.0 * 200.0 - 12.0).max(0.0) / 2.0);
                if ui.add_sized([200.0, 44.0], egui::Button::new(RichText::new(t("Change settings")).color(tk.text))).clicked() {
                    self.step = Step::Welcome;
                }
                ui.add_space(12.0);
                if ui.add_sized([200.0, 44.0], egui::Button::new(RichText::new(t("Delete BTShareX")).color(tk.red.1))).clicked() {
                    self.step = Step::ConfirmDelete;
                    let slot = self.crying.clone();
                    let c = ui.ctx().clone();
                    std::thread::spawn(move || {
                        *slot.lock() = crate::stickers::crying_kolobok();
                        c.request_repaint();
                    });
                }
            });
        });
    }

    fn confirm_delete(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            let size = 150.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
            if let Some(anim) = self.crying.lock().as_ref() {
                let ms = self.t0.elapsed().as_millis() as u32;
                let f = anim.frame_at(ms, size as u32, (size / anim.aspect().max(0.05)) as u32);
                let ci = egui::ColorImage::from_rgba_unmultiplied([f.width() as usize, f.height() as usize], f.as_raw());
                match &mut self.crying_tex {
                    Some(tx) => tx.set(ci, egui::TextureOptions::LINEAR),
                    None => self.crying_tex = Some(ui.ctx().load_texture("crying", ci, egui::TextureOptions::LINEAR)),
                }
                if let Some(tx) = &self.crying_tex {
                    let sz = tx.size_vec2();
                    let sc = (size / sz.x).min(size / sz.y);
                    ui.painter().image(tx.id(), egui::Rect::from_center_size(r.center(), sz * sc), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                }
            } else {
                let a = self.t0.elapsed().as_secs_f32() * 6.0;
                let pts: Vec<egui::Pos2> = (0..20).map(|k| r.center() + Vec2::angled(a + k as f32 * 0.22) * 14.0).collect();
                ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(2.0, tk.muted)));
            }
            ui.add_space(12.0);
            ui.label(heading(t("Are you sure..?"), 28.0).color(tk.text));
            ui.add_space(4.0);
            ui.label(RichText::new(t("Your screenshots and recordings in Documents\\BTShareX stay. Only the app goes.")).color(tk.muted));
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    }

    fn deleted(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        ui.add_space(60.0);
        ui.vertical_centered(|ui| {
            let err = self.progress.lock().error.clone();
            ui.label(heading(if err.is_some() { t("Almost gone") } else { t("BTShareX was deleted") }, 26.0).color(tk.text));
            ui.add_space(6.0);
            ui.label(RichText::new(err.unwrap_or_else(|| t("Thanks for giving it a try. Come back anytime.").to_string())).color(tk.muted));
        });
    }

    fn start_delete(&mut self) {
        self.step = Step::Deleting;
        let p = self.progress.clone();
        *p.lock() = Progress::default();
        p.lock().steps = vec![(t("Close BTShareX").to_string(), StepState::Pending), (t("Remove shortcuts").to_string(), StepState::Pending), (t("Remove from Windows").to_string(), StepState::Pending), (t("Delete files").to_string(), StepState::Pending)];
        let dir = default_install_dir();
        std::thread::spawn(move || {
            p.lock().begin(0, 0.02);
            p.lock().message = t("Closing BTShareX").into();
            let me = std::process::id().to_string();
            let _ = Command::new("taskkill").args(["/IM", "BTShareX.exe", "/FI", &format!("PID ne {me}"), "/F"]).creation_flags(CREATE_NO_WINDOW).output();
            std::thread::sleep(std::time::Duration::from_millis(400));
            p.lock().end(0, true);
            p.lock().begin(1, 0.12);
            let _ = std::fs::remove_file(start_menu_dir().join("BTShareX.lnk"));
            if let Some(d) = dirs::desktop_dir() {
                let _ = std::fs::remove_file(d.join("BTShareX.lnk"));
            }
            p.lock().end(1, true);
            p.lock().begin(2, 0.2);
            let _ = Command::new("reg").args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "BTShareX", "/f"]).creation_flags(CREATE_NO_WINDOW).output();
            let _ = Command::new("reg").args(["delete", UNINSTALL_KEY, "/f"]).creation_flags(CREATE_NO_WINDOW).output();
            p.lock().end(2, true);
            p.lock().begin(3, 0.26);
            fn walk(d: &Path, out: &mut Vec<PathBuf>) {
                if let Ok(rd) = std::fs::read_dir(d) {
                    for e in rd.flatten() {
                        let path = e.path();
                        if path.is_dir() {
                            walk(&path, out);
                        } else {
                            out.push(path);
                        }
                    }
                }
            }
            let mut files = Vec::new();
            walk(&dir, &mut files);
            let n = files.len().max(1);
            let mut stuck = false;
            for (i, f) in files.iter().enumerate() {
                if std::fs::remove_file(f).is_err() {
                    stuck = true;
                }
                let mut g = p.lock();
                g.fraction = 0.26 + 0.72 * (i + 1) as f32 / n as f32;
                g.message = f.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            }
            if std::fs::remove_dir_all(&dir).is_err() || stuck {
                // something is still in use: let a detached shell finish after we exit
                let _ = Command::new("cmd").raw_arg(format!("/C ping 127.0.0.1 -n 3 >nul & rmdir /S /Q \"{}\"", dir.display())).creation_flags(CREATE_NO_WINDOW).spawn();
            }
            let mut g = p.lock();
            g.end(3, true);
            g.fraction = 1.0;
            g.message = t("Done").into();
            g.done = true;
        });
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        let logo = ui.ctx().load_texture("setup_logo", egui::ColorImage::from_rgba_unmultiplied([128, 128], &crate::icon::emblem_rgba(128, false)), egui::TextureOptions::LINEAR);
        ui.add_space(14.0);
        ui.image((logo.id(), Vec2::splat(64.0)));
        ui.add_space(12.0);
        ui.label(heading(t("Install BTShareX"), 30.0).color(tk.text));
        ui.label(RichText::new(t("Capture, record and share from anywhere with a keystroke. Fast on any PC.")).color(tk.muted).size(14.0));
        ui.add_space(24.0);
        egui::Grid::new("w").num_columns(2).spacing([24.0, 14.0]).show(ui, |ui| {
            ui.label(t("Language"));
            let cur = self.lang.clone();
            egui::ComboBox::from_id_salt("lang").width(260.0).selected_text(if cur == "auto" { t("Match Windows").to_string() } else { crate::i18n::lang(&cur).map(|l| l.name.to_string()).unwrap_or_default() }).show_ui(ui, |ui| {
                if ui.selectable_label(cur == "auto", t("Match Windows")).clicked() {
                    self.set_lang(ui.ctx(), "auto");
                }
                for l in crate::i18n::LANGUAGES {
                    if ui.selectable_label(cur == l.code, l.name).clicked() {
                        self.set_lang(ui.ctx(), l.code);
                    }
                }
            });
            ui.end_row();
            ui.label(t("License"));
            ui.horizontal(|ui| {
                ui.label(RichText::new("GNU GPL v3").color(tk.muted));
                if ui.link(t("Read")).clicked() {
                    self.show_license = true;
                }
            });
            ui.end_row();
        });
        ui.add_space(20.0);
        ui.label(RichText::new(t("Created by Emir Ali Sevik. Based on ShareX by the ShareX Team.")).small().color(tk.faint));
    }

    fn set_lang(&mut self, ctx: &egui::Context, code: &str) {
        self.lang = code.to_string();
        let l = crate::i18n::set_language(code);
        theme::install_fonts(ctx, l);
    }

    fn options(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        ui.label(heading(t("Where and how"), 26.0).color(tk.text));
        ui.add_space(16.0);
        ui.label(RichText::new(t("Install folder")).color(tk.muted).small());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.install_dir).desired_width(440.0));
            if icons::button(ui, Ic::Folder, t("Browse")).clicked() {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.install_dir = p.join("BTShareX").display().to_string();
                }
            }
        });
        ui.label(RichText::new(t("No administrator rights needed. About 30 MB.")).small().color(tk.faint));
        ui.add_space(16.0);
        ui.checkbox(&mut self.start_menu, t("Add to the Start menu"));
        ui.checkbox(&mut self.desktop, t("Add a desktop shortcut"));
        ui.checkbox(&mut self.autostart, t("Start with Windows (stays in the tray, hotkeys ready)"));
    }

    fn start_previews(&mut self, ctx: &egui::Context) {
        if self.previews_started {
            return;
        }
        self.previews_started = true;
        for (i, def) in PACKS.iter().enumerate() {
            let slot = self.previews[i].clone();
            let ctx = ctx.clone();
            let def: PackDef = *def;
            std::thread::spawn(move || {
                let res = crate::stickers::fetch_previews(&def, 3).unwrap_or_default();
                let items: Vec<(String, Option<StickerAnim>)> = res.into_iter().map(|(emoji, ext, data)| (emoji, crate::stickers::load_sticker_bytes(&data, &ext).ok())).collect();
                let mut s = slot.lock();
                s.textures = items.iter().map(|_| None).collect();
                s.items = items;
                s.loading = false;
                ctx.request_repaint();
            });
        }
    }

    fn stickers(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        let ctx = ui.ctx().clone();
        self.start_previews(&ctx);
        ui.label(heading(t("Add sticker packs?"), 26.0).color(tk.text));
        ui.label(RichText::new(t("Stick them on screenshots in the editor. Animated ones turn the screenshot into a looping GIF. Downloaded from their original sources; you can add or remove packs later in Settings.")).color(tk.muted));
        ui.add_space(10.0);
        let ms = self.t0.elapsed().as_millis() as u32;
        let mut animate = false;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (i, def) in PACKS.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.set_min_height(46.0);
                    ui.checkbox(&mut self.selected[i], "");
                    ui.vertical(|ui| {
                        ui.add_space(4.0);
                        ui.label(RichText::new(def.name).color(tk.text));
                        ui.label(RichText::new(format!("{} · ~{:.1} MB", if def.animated { t("Animated") } else { t("Static") }, def.approx_mb)).small().color(tk.muted));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let mut slot = self.previews[i].lock();
                        if slot.loading {
                            ui.spinner();
                            return;
                        }
                        let n = slot.items.len();
                        for k in (0..n).rev() {
                            let (emoji, anim) = slot.items[k].clone();
                            let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
                            match anim {
                                Some(a) => {
                                    let frame = a.frame_at(ms, 80, 80);
                                    let ci = egui::ColorImage::from_rgba_unmultiplied([frame.width() as usize, frame.height() as usize], frame.as_raw());
                                    let tex = slot.textures[k].get_or_insert_with(|| ctx.load_texture(format!("pv-{i}-{k}"), ci.clone(), egui::TextureOptions::LINEAR));
                                    if a.is_animated() {
                                        tex.set(ci, egui::TextureOptions::LINEAR);
                                        animate = true;
                                    }
                                    ui.painter().image(tex.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
                                }
                                None => {
                                    // not previewable (video sticker / offline): show its emoji tag
                                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, if emoji.is_empty() { "·" } else { emoji.as_str() }, egui::FontId::proportional(24.0), tk.text);
                                }
                            }
                        }
                        if n == 0 {
                            ui.label(RichText::new(t("Preview unavailable offline")).small().color(tk.faint));
                        }
                    });
                });
                theme::divider(ui);
            }
        });
        if animate {
            ctx.request_repaint_after(std::time::Duration::from_millis(40));
        }
    }

    fn start_install(&mut self) {
        self.step = Step::Installing;
        let p = self.progress.clone();
        let src = self.source.clone();
        let dir = PathBuf::from(self.install_dir.trim());
        let (desktop, start_menu, autostart) = (self.desktop, self.start_menu, self.autostart);
        let packs: Vec<PackDef> = PACKS.iter().zip(&self.selected).filter(|(_, s)| **s).map(|(d, _)| *d).collect();
        let lang = self.lang.clone();
        std::thread::spawn(move || {
            let r = install(&src, &dir, desktop, start_menu, autostart, &lang, &packs, &p);
            let mut g = p.lock();
            g.done = true;
            if let Err(e) = r {
                g.error = Some(e);
            }
        });
    }

    fn installing(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        let (f, msg, done, err, steps) = {
            let g = self.progress.lock();
            (g.fraction, g.message.clone(), g.done, g.error.clone(), g.steps.clone())
        };
        // smooth the bar so it glides instead of jumping
        let shown = ui.ctx().animate_value_with_time(egui::Id::new("install_progress"), f, 0.35);
        ui.horizontal(|ui| {
            ui.label(heading(if self.step == Step::Deleting { t("Deleting BTShareX") } else { t("Installing") }, 26.0).color(tk.text));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(heading(&format!("{:.0}%", shown * 100.0), 26.0).color(tk.muted));
            });
        });
        ui.add_space(12.0);
        let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), egui::Sense::hover());
        ui.painter().rect_filled(bar, 3.0, tk.border);
        ui.painter().rect_filled(egui::Rect::from_min_size(bar.min, Vec2::new(bar.width() * shown.clamp(0.02, 1.0), bar.height())), 3.0, tk.text);
        ui.add_space(6.0);
        ui.label(RichText::new(msg).small().color(tk.muted));
        ui.add_space(16.0);
        let spin = ui.ctx().input(|i| i.time) as f32;
        for (label, state) in steps {
            ui.horizontal(|ui| {
                ui.set_min_height(30.0);
                let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                match state {
                    StepState::Done => icons::paint(ui, r, Ic::Check, tk.green.1),
                    StepState::Failed => icons::paint(ui, r, Ic::Warning, tk.red.1),
                    StepState::Running => {
                        // simple rotating arc
                        let c = r.center();
                        let pts: Vec<egui::Pos2> = (0..20).map(|k| {
                            let a = spin * 6.0 + k as f32 * 0.22;
                            c + Vec2::new(a.cos(), a.sin()) * 7.0
                        }).collect();
                        ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(2.0, tk.text)));
                    }
                    StepState::Pending => {
                        ui.painter().circle_stroke(r.center(), 6.0, egui::Stroke::new(1.5, tk.border));
                    }
                }
                let col = match state {
                    StepState::Pending => tk.faint,
                    StepState::Failed => tk.red.1,
                    _ => tk.text,
                };
                ui.label(RichText::new(label).color(col));
            });
        }
        if let Some(e) = err {
            ui.add_space(10.0);
            ui.label(RichText::new(e).color(tk.red.1));
        }
        if done && shown > 0.995 {
            self.step = if self.step == Step::Deleting { Step::Deleted } else { Step::Done };
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }

    fn done(&mut self, ui: &mut egui::Ui) {
        let tk = tokens(ui.ctx());
        let err = self.progress.lock().error.clone();
        ui.label(heading(if err.is_none() { t("BTShareX is ready") } else { t("Installed with problems") }, 28.0).color(tk.text));
        ui.add_space(8.0);
        if let Some(e) = err {
            ui.label(RichText::new(e).color(tk.red.1));
            ui.add_space(8.0);
        }
        ui.label(RichText::new(t("It runs in the tray. Try these from anywhere:")).color(tk.muted));
        ui.add_space(12.0);
        let cfg = crate::config::Config::default();
        for w in cfg.workflows.iter().take(5) {
            ui.horizontal(|ui| {
                ui.set_width(420.0);
                ui.label(RichText::new(t(w.action.label())).color(tk.text));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| theme::keycaps(ui, &w.hotkey));
            });
            theme::divider(ui);
        }
    }
}

// ------------------------------------------------------------------ install / uninstall

fn reg_add(key: &str, name: &str, kind: &str, value: &str) {
    let _ = Command::new("reg").args(["add", key, "/v", name, "/t", kind, "/d", value, "/f"]).creation_flags(CREATE_NO_WINDOW).output();
}

fn shortcut(lnk: &Path, target: &Path, args: &str) -> Result<(), String> {
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='{}';$s.WorkingDirectory='{}';$s.IconLocation='{},0';$s.Description='BTShareX';$s.Save()",
        lnk.display().to_string().replace('\'', "''"),
        target.display().to_string().replace('\'', "''"),
        args,
        target.parent().map(|p| p.display().to_string()).unwrap_or_default().replace('\'', "''"),
        target.display().to_string().replace('\'', "''")
    );
    let st = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &ps]).creation_flags(CREATE_NO_WINDOW).status().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("could not create {}", lnk.display()))
    }
}

fn start_menu_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_default().join(r"Microsoft\Windows\Start Menu\Programs")
}

#[allow(clippy::too_many_arguments)]
fn install(src: &Path, dir: &Path, desktop: bool, start_menu: bool, autostart: bool, lang: &str, packs: &[PackDef], p: &Mutex<Progress>) -> Result<(), String> {
    {
        let mut g = p.lock();
        g.steps = vec![(t("Copy BTShareX").to_string(), StepState::Pending), (t("Create shortcuts").to_string(), StepState::Pending), (t("Register with Windows").to_string(), StepState::Pending)];
        for d in packs {
            g.steps.push((tf("Sticker pack: {0}", &[d.name]), StepState::Pending));
        }
    }
    let set = |f: f32, m: &str| {
        let mut g = p.lock();
        g.fraction = f;
        g.message = m.to_string();
    };
    set(0.02, t("Closing BTShareX if it is running"));
    let me = std::process::id().to_string();
    let _ = Command::new("taskkill").args(["/IM", "BTShareX.exe", "/FI", &format!("PID ne {me}"), "/F"]).creation_flags(CREATE_NO_WINDOW).output();
    std::thread::sleep(std::time::Duration::from_millis(300));
    p.lock().begin(0, 0.05);
    set(0.08, t("Copying files"));
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let exe = dir.join("BTShareX.exe");
    if src != exe {
        std::fs::copy(src, &exe).map_err(|e| format!("{}: {e}", exe.display()))?;
    }
    let _ = std::fs::write(dir.join("LICENSE.txt"), LICENSE_TEXT);
    p.lock().end(0, true);
    p.lock().begin(1, 0.18);
    set(0.2, t("Creating shortcuts"));
    if start_menu {
        shortcut(&start_menu_dir().join("BTShareX.lnk"), &exe, "")?;
    }
    if desktop {
        if let Some(d) = dirs::desktop_dir() {
            shortcut(&d.join("BTShareX.lnk"), &exe, "")?;
        }
    }
    if autostart {
        reg_add(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "BTShareX", "REG_SZ", &format!("\"{}\" -silent", exe.display()));
    }
    p.lock().end(1, true);
    p.lock().begin(2, 0.26);
    set(0.28, t("Registering"));
    let size_kb = std::fs::metadata(&exe).map(|m| m.len() / 1024).unwrap_or(0) + packs.iter().map(|d| (d.approx_mb * 1024.0) as u64).sum::<u64>();
    reg_add(UNINSTALL_KEY, "DisplayName", "REG_SZ", "BTShareX");
    reg_add(UNINSTALL_KEY, "DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION"));
    reg_add(UNINSTALL_KEY, "Publisher", "REG_SZ", "Emir Ali Sevik");
    reg_add(UNINSTALL_KEY, "DisplayIcon", "REG_SZ", &exe.display().to_string());
    reg_add(UNINSTALL_KEY, "InstallLocation", "REG_SZ", &dir.display().to_string());
    reg_add(UNINSTALL_KEY, "UninstallString", "REG_SZ", &format!("\"{}\" --uninstall", exe.display()));
    reg_add(UNINSTALL_KEY, "EstimatedSize", "REG_DWORD", &size_kb.to_string());
    reg_add(UNINSTALL_KEY, "NoModify", "REG_DWORD", "1");
    reg_add(UNINSTALL_KEY, "NoRepair", "REG_DWORD", "1");
    // remember the chosen language for the first start
    let cfg_path = crate::paths::config_file();
    let mut cfg = crate::config::Config::load(&cfg_path);
    cfg.ui.language = lang.to_string();
    cfg.general.run_at_startup = autostart;
    let _ = cfg.save(&cfg_path);
    p.lock().end(2, true);
    // sticker packs
    let root = dir.join("Stickers");
    let cancel = AtomicBool::new(false);
    let mut failed = Vec::new();
    for (i, def) in packs.iter().enumerate() {
        let base = 0.3 + 0.68 * i as f32 / packs.len().max(1) as f32;
        let span = 0.68 / packs.len().max(1) as f32;
        let prog = |f: f32, m: &str| {
            let mut g = p.lock();
            g.fraction = base + span * f;
            g.message = tf("Stickers: {0}", &[m]);
        };
        p.lock().begin(3 + i, base);
        let r = crate::stickers::install_pack(def, &root, &prog, &cancel);
        p.lock().end(3 + i, r.is_ok());
        if let Err(e) = r {
            failed.push(format!("{}: {e}", def.name));
        }
    }
    let _ = Ordering::Relaxed;
    set(1.0, t("Done"));
    if failed.is_empty() {
        Ok(())
    } else {
        Err(tf("Some sticker packs could not be downloaded (you can retry in Settings > Advanced): {0}", &[&failed.join("; ")]))
    }
}

/// Removes BTShareX (called as `BTShareX.exe --uninstall`). Screenshots and settings are kept.
pub fn uninstall() {
    let ok = rfd::MessageDialog::new()
        .set_title("BTShareX")
        .set_description(t("Uninstall BTShareX? Your screenshots, recordings and settings in Documents\\BTShareX are kept."))
        .set_buttons(rfd::MessageButtons::YesNo)
        .show()
        == rfd::MessageDialogResult::Yes;
    if !ok {
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let _ = std::fs::remove_file(start_menu_dir().join("BTShareX.lnk"));
    if let Some(d) = dirs::desktop_dir() {
        let _ = std::fs::remove_file(d.join("BTShareX.lnk"));
    }
    let _ = Command::new("reg").args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "BTShareX", "/f"]).creation_flags(CREATE_NO_WINDOW).output();
    let _ = Command::new("reg").args(["delete", UNINSTALL_KEY, "/f"]).creation_flags(CREATE_NO_WINDOW).output();
    // the running exe cannot delete itself: let a detached shell remove the folder after we exit
    if dir.ends_with("BTShareX") && dir.join("BTShareX.exe").exists() {
        let _ = Command::new("cmd").raw_arg(format!("/C ping 127.0.0.1 -n 3 >nul & rmdir /S /Q \"{}\"", dir.display())).creation_flags(CREATE_NO_WINDOW).spawn();
    }
    rfd::MessageDialog::new().set_title("BTShareX").set_description(t("BTShareX was removed. Thank you for using it.")).show();
}
