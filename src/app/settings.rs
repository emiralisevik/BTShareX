//! Settings: five short groups of plain rows. Everything rarely used sits under
//! "More options" so the common choices stay readable.

use super::icons::{self, Ic};
use super::theme::{self, heading, tokens};
use super::{App, Cmd};
use crate::config::*;
use crate::i18n::{t, tf};
use crate::platform;
use egui::{RichText, Vec2};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Section {
    #[default]
    General,
    Capture,
    Recording,
    Uploads,
    Advanced,
    Debug,
    About,
}

#[derive(Default)]
pub struct SettingsState {
    pub section: Section,
    pub language_changed: Option<String>,
    pub sticker_progress: Option<(f32, String)>,
    pub developer_warning: bool,
    debug: Option<Box<super::debug::DebugState>>,
    sticker_busy: Option<Arc<AtomicBool>>,
    sticker_list: Option<Vec<String>>,
    ffmpeg_progress: Option<Arc<parking_lot::Mutex<(f32, String)>>>,
    effect_sel: usize,
    ocr_langs: Option<Vec<(String, String)>>,
    mics: Option<Vec<String>>,
    message: String,
}

// ------------------------------------------------------------------ layout helpers

const LABEL_W: f32 = 230.0;

/// One settings row: label (+ optional hint) on the left, control on the right.
fn row(ui: &mut egui::Ui, label: &str, hint: &str, add: impl FnOnce(&mut egui::Ui)) {
    let tk = tokens(ui.ctx());
    let w = ui.available_width();
    let label_ui = |ui: &mut egui::Ui| {
        ui.label(RichText::new(label).color(tk.text));
        if !hint.is_empty() {
            ui.add(egui::Label::new(RichText::new(hint).small().color(tk.muted)).wrap());
        }
    };
    ui.add_space(6.0);
    if w < 520.0 {
        // narrow: label above, controls below (wrapping)
        label_ui(ui);
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| add(ui));
    } else {
        let lw = (w * 0.42).min(LABEL_W);
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(Vec2::new(lw, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(lw);
                label_ui(ui);
            });
            let rest = ui.available_width();
            ui.allocate_ui_with_layout(Vec2::new(rest, 0.0), egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true), |ui| {
                ui.set_max_width(rest);
                add(ui);
            });
        });
    }
    ui.add_space(6.0);
    theme::divider(ui);
}

/// Collapsible "More options" block.
fn more(ui: &mut egui::Ui, id: &str, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    let tk = tokens(ui.ctx());
    let key = egui::Id::new(("more", id));
    let mut open = ui.ctx().data_mut(|d| *d.get_temp_mut_or(key, false));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), egui::Sense::click());
    icons::paint(ui, egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 10.0), Vec2::splat(16.0)), if open { Ic::Minus } else { Ic::Plus }, tk.muted);
    ui.painter().text(rect.min + Vec2::new(24.0, 18.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), if resp.hovered() { tk.text } else { tk.muted });
    if resp.clicked() {
        open = !open;
        ui.ctx().data_mut(|d| d.insert_temp(key, open));
    }
    theme::divider(ui);
    if open {
        ui.add_space(4.0);
        add(ui);
        ui.add_space(8.0);
    }
}

fn sub(ui: &mut egui::Ui, title: &str) {
    let tk = tokens(ui.ctx());
    ui.add_space(12.0);
    ui.label(RichText::new(title.to_uppercase()).size(10.5).color(tk.muted));
    ui.add_space(2.0);
}

fn combo<T: Copy + PartialEq + std::fmt::Display>(ui: &mut egui::Ui, id: &str, v: &mut T, all: &[T]) -> bool {
    let mut changed = false;
    egui::ComboBox::from_id_salt(id).width(240.0).selected_text(t_dyn(&v.to_string())).show_ui(ui, |ui| {
        for x in all {
            changed |= ui.selectable_value(v, *x, t_dyn(&x.to_string())).changed();
        }
    });
    changed
}

fn t_dyn(s: &str) -> String {
    let leaked: &'static str = Box::leak(s.to_string().into_boxed_str());
    t(leaked).to_string()
}

fn toggle(ui: &mut egui::Ui, v: &mut bool) -> bool {
    ui.checkbox(v, "").changed()
}

fn task_toggle<T: PartialEq + Copy + Ord>(list: &mut Vec<T>, x: T, on: bool) {
    if on {
        if !list.contains(&x) {
            list.push(x);
            list.sort();
        }
    } else {
        list.retain(|y| *y != x);
    }
}

/// Multi-select dropdown: shows what's on, opens a checklist.
fn task_checks<T: Copy + PartialEq + Ord + std::fmt::Display>(ui: &mut egui::Ui, list: &mut Vec<T>, all: &[T]) {
    let on: Vec<String> = all.iter().filter(|x| list.contains(x)).map(|x| t_dyn(&x.to_string())).collect();
    let text = match on.len() {
        0 => t("Nothing").to_string(),
        1 | 2 => on.join(", "),
        n => format!("{}, +{}", on[0], n - 1),
    };
    let id = ui.next_auto_id();
    egui::ComboBox::from_id_salt(id).width(240.0).truncate().selected_text(text).show_ui(ui, |ui| {
        for x in all {
            let mut v = list.contains(x);
            if ui.checkbox(&mut v, t_dyn(&x.to_string())).changed() {
                task_toggle(list, *x, v);
            }
        }
    });
}

fn folder_picker(ui: &mut egui::Ui, v: &mut String, placeholder: &str) {
    ui.add(egui::TextEdit::singleline(v).hint_text(placeholder).desired_width(250.0));
    if icons::button(ui, Ic::Folder, t("Browse")).clicked() {
        if let Some(p) = rfd::FileDialog::new().pick_folder() {
            *v = p.display().to_string();
        }
    }
}

// ------------------------------------------------------------------ page

pub fn settings_ui(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    if app.settings_state.section == Section::Debug && !app.cfg.ui.developer_options {
        app.settings_state.section = Section::General;
        app.settings_state.debug = None;
    }
    ui.horizontal_top(|ui| {
        // section index
        ui.vertical(|ui| {
            ui.set_width(124.0);
            for (s, label) in [
                (Section::General, t("General")),
                (Section::Capture, t("Capture")),
                (Section::Recording, t("Recording")),
                (Section::Uploads, t("Uploads")),
                (Section::Advanced, t("Advanced")),
                (Section::Debug, t("Debug")),
                (Section::About, t("About")),
            ] {
                if s == Section::Debug && !app.cfg.ui.developer_options {
                    continue;
                }
                let on = app.settings_state.section == s;
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(118.0, 30.0), egui::Sense::click());
                if on {
                    ui.painter().rect_filled(rect, 6.0, tk.hover);
                }
                ui.painter().text(rect.min + Vec2::new(10.0, 15.0), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), if on || resp.hovered() { tk.text } else { tk.muted });
                if resp.clicked() {
                    app.settings_state.section = s;
                }
            }
        });
        ui.add_space(10.0);
        let body = Vec2::new(ui.available_width(), ui.available_height());
        let section = app.settings_state.section;
        // the page row is horizontal: give the body its own top-down layout so rows stack
        ui.allocate_ui_with_layout(body, egui::Layout::top_down(egui::Align::Min), |ui| {
        egui::ScrollArea::vertical().id_salt(("settings_body", section)).auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(680.0) - 12.0);
            let title = match section {
                Section::General => t("General"),
                Section::Capture => t("Capture"),
                Section::Recording => t("Recording"),
                Section::Uploads => t("Uploads"),
                Section::Advanced => t("Advanced"),
                Section::Debug => t("Debug"),
                Section::About => t("About"),
            };
            if section != Section::About {
                ui.label(heading(title, 24.0).color(tk.text));
                ui.add_space(8.0);
                theme::divider(ui);
            }
            let before = (section != Section::Debug).then(|| serde_json::to_string(&app.cfg).unwrap_or_default());
            match section {
                Section::General => general(app, ui),
                Section::Capture => capture(app, ui),
                Section::Recording => recording(app, ui),
                Section::Uploads => uploads(app, ui),
                Section::Advanced => advanced(app, ui),
                Section::About => super::pages::about(ui),
                Section::Debug => {
                    let mut debug = app.settings_state.debug.take().unwrap_or_default();
                    if super::debug::show(app, ui, &mut debug) {
                        debug.reset_live(ui.ctx(), &app.cfg);
                        app.cfg.ui.developer_options = false;
                        app.settings_state.section = Section::General;
                        app.mark_dirty();
                        ui.ctx().request_repaint();
                    } else {
                        app.settings_state.debug = Some(debug);
                    }
                }
            }
            if let Some(before) = before {
                if serde_json::to_string(&app.cfg).unwrap_or_default() != before {
                    app.mark_dirty();
                }
            }
        });
        });
    });
}

pub fn draw_debug_hud(app: &mut App, ctx: &egui::Context) {
    if app.cfg.ui.developer_options {
        if let Some(debug) = app.settings_state.debug.as_deref_mut() {
            super::debug::draw_hud(ctx, debug);
        }
    }
}

pub fn open_developer_options(app: &mut App, ctx: &egui::Context) {
    if app.cfg.ui.developer_options {
        app.page = super::pages::Page::Settings;
        app.settings_state.section = Section::Debug;
    } else {
        app.settings_state.developer_warning = true;
    }
    ctx.request_repaint();
}

pub fn show_developer_warning(app: &mut App, ctx: &egui::Context) {
    if !app.settings_state.developer_warning {
        return;
    }

    let response = egui::Modal::new(egui::Id::new("developer_options_warning")).show(ctx, |ui| {
        let tk = tokens(ctx);
        ui.set_max_width((ctx.screen_rect().width() - 48.0).clamp(160.0, 360.0));
        ui.label(heading(t("Enable developer options?"), 22.0).color(tk.text));
        ui.add_space(6.0);
        ui.label(t("Developer options include experimental controls and can replace the installed version. Older versions may handle your settings differently."));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            let cancel = ui.button(t("Cancel")).clicked();
            let enable = theme::primary(ui, t("Enable developer options")).clicked();
            (cancel, enable)
        }).inner
    });

    let (cancel, enable) = response.inner;
    if enable {
        app.settings_state.developer_warning = false;
        app.cfg.ui.developer_options = true;
        app.mark_dirty();
        open_developer_options(app, ctx);
    } else if cancel || response.should_close() {
        app.settings_state.developer_warning = false;
        ctx.request_repaint();
    }
}

// ------------------------------------------------------------------ general

fn general(app: &mut App, ui: &mut egui::Ui) {
    let cur = app.cfg.ui.language.clone();
    row(ui, t("Language"), "", |ui| {
        egui::ComboBox::from_id_salt("lang").width(240.0).selected_text(if cur == "auto" { t("Match Windows").to_string() } else { crate::i18n::lang(&cur).map(|l| l.name.to_string()).unwrap_or_default() }).show_ui(ui, |ui| {
            if ui.selectable_label(cur == "auto", t("Match Windows")).clicked() {
                app.cfg.ui.language = "auto".into();
                app.settings_state.language_changed = Some("auto".into());
            }
            for l in crate::i18n::LANGUAGES {
                if ui.selectable_label(cur == l.code, l.name).clicked() {
                    app.cfg.ui.language = l.code.into();
                    app.settings_state.language_changed = Some(l.code.into());
                }
            }
        });
    });
    let mut retheme = false;
    row(ui, t("Theme"), "", |ui| retheme |= combo(ui, "theme", &mut app.cfg.ui.theme, Theme::ALL));
    row(ui, t("Start with Windows"), t("Runs quietly in the tray"), |ui| {
        if toggle(ui, &mut app.cfg.general.run_at_startup) {
            platform::set_run_at_startup(app.cfg.general.run_at_startup);
        }
    });
    row(ui, t("Keep running when closed"), t("The close button hides to the tray"), |ui| {
        toggle(ui, &mut app.cfg.general.close_to_tray);
    });
    row(ui, t("Update automatically"), t("New versions from GitHub install in the background"), |ui| {
        if toggle(ui, &mut app.cfg.general.auto_update) {
            crate::update::AUTO.store(app.cfg.general.auto_update, std::sync::atomic::Ordering::Relaxed);
        }
    });
    row(ui, t("Notifications"), "", |ui| {
        toggle(ui, &mut app.cfg.general.show_toast);
    });
    row(ui, t("Sounds"), "", |ui| {
        toggle(ui, &mut app.cfg.general.play_sounds);
    });
    let def = crate::paths::default_screenshots_dir().display().to_string();
    row(ui, t("Save folder"), "", |ui| folder_picker(ui, &mut app.cfg.general.screenshots_folder, &def));
    more(ui, "general", t("More options"), |ui| {
        let g = &mut app.cfg.general;
        row(ui, t("Start hidden in the tray"), "", |ui| {
            toggle(ui, &mut g.start_minimized);
        });
        row(ui, t("Tray: click"), "", |ui| {
            combo(ui, "tl", &mut g.tray_left_click, TrayClickAction::ALL);
        });
        row(ui, t("Tray: double click"), "", |ui| {
            combo(ui, "td", &mut g.tray_double_click, TrayClickAction::ALL);
        });
        row(ui, t("Tray: middle click"), "", |ui| {
            combo(ui, "tm", &mut g.tray_middle_click, TrayClickAction::ALL);
        });
        row(ui, t("Notification: click"), "", |ui| {
            combo(ui, "nc", &mut g.toast_click, ToastClickAction::ALL);
        });
        row(ui, t("Notification: right click"), "", |ui| {
            combo(ui, "nr", &mut g.toast_right_click, ToastClickAction::ALL);
        });
        row(ui, t("Notification duration"), "", |ui| {
            ui.add(egui::Slider::new(&mut g.toast_duration_s, 1.0..=15.0).suffix(" s"));
        });
        row(ui, t("Quiet during fullscreen apps"), t("No popups over games and videos"), |ui| {
            toggle(ui, &mut g.disable_toast_in_fullscreen);
        });
        row(ui, t("Sub folder"), t("%y = year, %mo = month"), |ui| {
            ui.checkbox(&mut g.use_subfolder_pattern, "");
            ui.add(egui::TextEdit::singleline(&mut g.subfolder_pattern).desired_width(120.0));
        });
        row(ui, t("Interface size"), "", |ui| {
            retheme |= ui.add(egui::Slider::new(&mut app.cfg.ui.scale, 0.75..=2.0)).drag_stopped();
        });
        row(ui, t("Reduce motion"), "", |ui| {
            retheme |= toggle(ui, &mut app.cfg.ui.reduce_motion);
        });
        row(ui, t("Low resource mode"), t("For slow or older PCs"), |ui| {
            retheme |= toggle(ui, &mut app.cfg.general.low_resource_mode);
        });
    });
    if retheme {
        super::theme::apply(ui.ctx(), &app.cfg);
    }
}

// ------------------------------------------------------------------ capture

fn capture(app: &mut App, ui: &mut egui::Ui) {
    use AfterCaptureTask as A;
    let tk = tokens(ui.ctx());
    sub(ui, t("After a screenshot"));
    for (task, label, hint) in [
        (A::CopyImageToClipboard, t("Copy the image"), ""),
        (A::SaveImageToFile, t("Save it to the save folder"), ""),
        (A::AnnotateImage, t("Open the full editor"), t("You can also draw directly while selecting")),
        (A::UploadImageToHost, t("Upload and copy the link"), ""),
        (A::PinToScreen, t("Pin it on screen"), ""),
        (A::ShowQuickTaskMenu, t("Ask what to do each time"), ""),
    ] {
        let mut on = app.cfg.after_capture.contains(&task);
        row(ui, label, hint, |ui| {
            if toggle(ui, &mut on) {
                task_toggle(&mut app.cfg.after_capture, task, on);
            }
        });
    }
    if app.cfg.after_capture.contains(&A::UploadImageToHost) && !app.cfg.after_upload.contains(&AfterUploadTask::CopyURLToClipboard) {
        app.cfg.after_upload.push(AfterUploadTask::CopyURLToClipboard);
    }
    sub(ui, t("Screenshot"));
    row(ui, t("Image format"), "", |ui| {
        combo(ui, "fmt", &mut app.cfg.image.format, &[ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Bmp, ImageFormat::Tiff, ImageFormat::Gif]);
    });
    row(ui, t("Include the mouse pointer"), "", |ui| {
        toggle(ui, &mut app.cfg.capture.show_cursor);
    });
    row(ui, t("Delay"), "", |ui| {
        ui.add(egui::Slider::new(&mut app.cfg.capture.delay_s, 0.0..=10.0).suffix(" s"));
    });
    sub(ui, t("Region selection"));
    row(ui, t("Capture when the mouse is released"), t("Off: adjust the area first, then press Enter"), |ui| {
        toggle(ui, &mut app.cfg.region.quick_crop);
    });
    row(ui, t("Detect windows under the pointer"), "", |ui| {
        toggle(ui, &mut app.cfg.region.snap_to_windows);
    });
    row(ui, t("Magnifier"), "", |ui| {
        toggle(ui, &mut app.cfg.region.show_magnifier);
    });
    ui.label(RichText::new(t("While selecting: pick a drawing tool from the bar at the top to annotate before capturing. Tab changes the selection shape, F or Space captures the whole screen, Esc cancels.")).small().color(tk.muted));
    ui.add_space(6.0);
    more(ui, "capture", t("More options"), |ui| {
        sub(ui, t("All after-capture steps"));
        task_checks(ui, &mut app.cfg.after_capture, AfterCaptureTask::ALL);
        sub(ui, t("File names"));
        let n = &mut app.cfg.naming;
        row(ui, t("Pattern"), "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut n.pattern).desired_width(240.0));
        });
        let preview = crate::namepattern::parse(&n.pattern, &crate::namepattern::NameContext { process_name: "chrome", window_title: "Example", width: 1920, height: 1080, auto_increment: super::tasks::increment(), ..Default::default() });
        ui.label(RichText::new(tf("Example: {0}", &[&preview])).monospace().color(tk.muted));
        egui::CollapsingHeader::new(t("Pattern codes")).show(ui, |ui| {
            egui::Grid::new("codes").num_columns(2).show(ui, |ui| {
                for (code, desc) in crate::namepattern::CODES {
                    if ui.link(RichText::new(*code).monospace()).clicked() {
                        n.pattern.push_str(code);
                    }
                    ui.label(RichText::new(t(desc)).color(tk.muted));
                    ui.end_row();
                }
            });
        });
        sub(ui, t("Image"));
        let i = &mut app.cfg.image;
        row(ui, t("JPEG quality"), "", |ui| {
            ui.add(egui::Slider::new(&mut i.jpeg_quality, 1..=100));
        });
        row(ui, t("Smallest PNG files"), t("Slower to save"), |ui| {
            toggle(ui, &mut i.png_max_compression);
        });
        row(ui, t("Switch format above a size"), "", |ui| {
            ui.checkbox(&mut i.auto_convert_large, "");
            ui.add(egui::DragValue::new(&mut i.auto_convert_threshold_kb).suffix(" KB"));
            combo(ui, "acf", &mut i.auto_convert_format, &[ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Png]);
        });
        row(ui, t("If the file name exists"), "", |ui| {
            combo(ui, "fe", &mut i.file_exists, FileExistAction::ALL);
        });
        row(ui, t("Thumbnail width"), "", |ui| {
            ui.add(egui::DragValue::new(&mut i.thumbnail_width).range(16..=4000).suffix(" px"));
        });
        sub(ui, t("Windows"));
        let c = &mut app.cfg.capture;
        row(ui, t("Keep transparency and shadow"), "", |ui| {
            toggle(ui, &mut c.capture_transparent_windows);
        });
        row(ui, t("Client area only"), "", |ui| {
            toggle(ui, &mut c.window_client_area_only);
        });
        row(ui, t("Capture covered windows"), "", |ui| {
            toggle(ui, &mut c.capture_hidden_window_content);
        });
        sub(ui, t("Scrolling capture"));
        row(ui, t("Wait after each scroll"), "", |ui| {
            ui.add(egui::Slider::new(&mut c.scrolling_scroll_delay_ms, 50..=2000).suffix(" ms"));
        });
        row(ui, t("Maximum scrolls"), "", |ui| {
            ui.add(egui::Slider::new(&mut c.scrolling_max_scrolls, 1..=200));
        });
        sub(ui, t("Auto capture"));
        row(ui, t("Interval"), "", |ui| {
            ui.add(egui::Slider::new(&mut c.auto_capture_interval_s, 1.0..=3600.0).logarithmic(true).suffix(" s"));
        });
        row(ui, t("Stop after (0 = never)"), "", |ui| {
            ui.add(egui::DragValue::new(&mut c.auto_capture_repeat_limit));
        });
        sub(ui, t("Text recognition"));
        let langs = app.settings_state.ocr_langs.get_or_insert_with(crate::ocr::languages).clone();
        row(ui, t("Language"), t("Uses the OCR built into Windows"), |ui| {
            egui::ComboBox::from_id_salt("ocr").width(240.0).selected_text(if c.ocr_language.is_empty() { t("Automatic").to_string() } else { c.ocr_language.clone() }).show_ui(ui, |ui| {
                ui.selectable_value(&mut c.ocr_language, String::new(), t("Automatic"));
                for (tag, name) in langs {
                    ui.selectable_value(&mut c.ocr_language, tag.clone(), name);
                }
            });
        });
        row(ui, t("Copy recognised text"), "", |ui| {
            toggle(ui, &mut c.ocr_auto_copy);
        });
        sub(ui, t("Selection screen"));
        let r = &mut app.cfg.region;
        row(ui, t("Background dimming"), "", |ui| {
            ui.add(egui::Slider::new(&mut r.dim_opacity, 0.0..=0.9));
        });
        row(ui, t("Crosshair"), "", |ui| {
            toggle(ui, &mut r.show_crosshair);
        });
        row(ui, t("Detect controls inside windows"), "", |ui| {
            toggle(ui, &mut r.snap_to_controls);
        });
        row(ui, t("Color copy format"), "$hex  $r $g $b  $h $s $v", |ui| {
            ui.text_edit_singleline(&mut r.color_picker_format);
        });
        sub(ui, t("Quick task menu"));
        let mut del = None;
        for (i, q) in app.cfg.quick_tasks.iter_mut().enumerate() {
            egui::CollapsingHeader::new(q.name.clone()).id_salt(("qt", i)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.text_edit_singleline(&mut q.name);
                    if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                        del = Some(i);
                    }
                });
                task_checks(ui, &mut q.tasks, AfterCaptureTask::ALL);
            });
        }
        if let Some(i) = del {
            app.cfg.quick_tasks.remove(i);
        }
        if icons::labeled(ui, Ic::Plus, t("Add quick task")).clicked() {
            app.cfg.quick_tasks.push(Default::default());
        }
        sub(ui, t("Image effects and beautifier"));
        let presets: Vec<String> = app.cfg.image.effect_presets.iter().map(|p| p.name.clone()).collect();
        row(ui, t("Preset for \"Add image effects\""), "", |ui| {
            egui::ComboBox::from_id_salt("preset").selected_text(app.cfg.image.effect_preset.clone()).show_ui(ui, |ui| {
                for p in presets {
                    ui.selectable_value(&mut app.cfg.image.effect_preset, p.clone(), p);
                }
            });
        });
        egui::CollapsingHeader::new(t("Edit effect presets")).show(ui, |ui| {
            crate::effects::presets_ui(ui, &mut app.cfg.image.effect_presets, &mut app.settings_state.effect_sel);
        });
        egui::CollapsingHeader::new(t("Beautifier style")).show(ui, |ui| {
            crate::effects::beautifier_ui(ui, &mut app.cfg.image.beautifier);
        });
        sub(ui, t("Actions (run programs on captures)"));
        let mut del = None;
        for (i, a) in app.cfg.actions.iter_mut().enumerate() {
            egui::CollapsingHeader::new(a.name.clone()).id_salt(("act", i)).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut a.enabled, t("Enabled"));
                    ui.text_edit_singleline(&mut a.name);
                    if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                        del = Some(i);
                    }
                });
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut a.path).hint_text(t("Program path")).desired_width(300.0));
                    if icons::button(ui, Ic::Folder, t("Browse")).clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("Program", &["exe", "bat", "cmd"]).pick_file() {
                            a.path = p.display().to_string();
                        }
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut a.args).hint_text("\"%input\"").desired_width(300.0));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut a.output_ext).hint_text(t("Output extension")).desired_width(110.0));
                    ui.add(egui::TextEdit::singleline(&mut a.extensions).hint_text(t("Only for: png, jpg")).desired_width(150.0));
                });
                ui.checkbox(&mut a.hidden_window, t("Hide its window"));
            });
        }
        if let Some(i) = del {
            app.cfg.actions.remove(i);
        }
        if icons::labeled(ui, Ic::Plus, t("Add action")).clicked() {
            app.cfg.actions.push(Default::default());
        }
    });
}

// ------------------------------------------------------------------ recording

fn recording(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    let r = &mut app.cfg.record;
    row(ui, t("Format"), t("MP4 plays everywhere and needs nothing extra"), |ui| {
        combo(ui, "out", &mut r.output, &[RecordOutput::Mp4, RecordOutput::Gif, RecordOutput::FfmpegMp4, RecordOutput::WebM, RecordOutput::Mkv, RecordOutput::Btv]);
    });
    row(ui, t("Quality"), "", |ui| {
        let labels = [t("Smaller"), t("Balanced"), t("Best")];
        egui::ComboBox::from_id_salt("quality").width(240.0).selected_text(labels[(r.quality_preset as usize).min(2)]).show_ui(ui, |ui| {
            for (v, label) in labels.iter().enumerate() {
                ui.selectable_value(&mut r.quality_preset, v as _, *label);
            }
        });
    });
    row(ui, t("Frame rate"), "", |ui| {
        egui::ComboBox::from_id_salt("fps").width(240.0).selected_text(format!("{} fps", r.fps)).show_ui(ui, |ui| {
            for f in [15u32, 24, 30, 60] {
                ui.selectable_value(&mut r.fps, f, format!("{f} fps"));
            }
        });
    });
    row(ui, t("Record system audio"), t("What you hear"), |ui| {
        toggle(ui, &mut r.record_system_audio);
    });
    let mics = app.settings_state.mics.get_or_insert_with(crate::audio::input_devices).clone();
    row(ui, t("Record microphone"), "", |ui| {
        ui.checkbox(&mut r.record_microphone, "");
        ui.add_enabled_ui(r.record_microphone, |ui| {
            egui::ComboBox::from_id_salt("mic").width(220.0).selected_text(if r.microphone_device.is_empty() { t("Default microphone").to_string() } else { r.microphone_device.clone() }).show_ui(ui, |ui| {
                ui.selectable_value(&mut r.microphone_device, String::new(), t("Default microphone"));
                for m in mics {
                    ui.selectable_value(&mut r.microphone_device, m.clone(), m);
                }
            });
        });
    });
    row(ui, t("Show the mouse pointer"), "", |ui| {
        toggle(ui, &mut r.show_cursor);
    });
    row(ui, t("Countdown before recording"), "", |ui| {
        toggle(ui, &mut r.show_countdown);
    });
    let was_replay = r.instant_replay;
    row(ui, t("Instant replay"), t("Keeps the last seconds so you can save a moment after it happened"), |ui| {
        ui.checkbox(&mut r.instant_replay, "");
        ui.add_enabled(r.instant_replay, egui::Slider::new(&mut r.instant_replay_seconds, 5..=300).suffix(" s"));
    });
    if was_replay != app.cfg.record.instant_replay {
        app.start_replay_if_enabled();
    }
    let ff = crate::paths::find_ffmpeg(&app.cfg.general.ffmpeg_path);
    more(ui, "rec", t("More options"), |ui| {
        let r = &mut app.cfg.record;
        sub(ui, t("Behaviour"));
        row(ui, t("Border around the recorded area"), "", |ui| {
            toggle(ui, &mut r.show_region_border);
        });
        row(ui, t("Show mouse clicks"), "", |ui| {
            toggle(ui, &mut r.show_click_effects);
        });
        row(ui, t("Stop automatically after"), t("0 = never"), |ui| {
            ui.add(egui::DragValue::new(&mut r.duration_limit_s).range(0.0..=36000.0).suffix(" s"));
        });
        row(ui, t("Ask before discarding"), "", |ui| {
            toggle(ui, &mut r.confirm_abort);
        });
        row(ui, t("Custom frame rate"), "", |ui| {
            ui.add(egui::Slider::new(&mut r.fps, 5..=144).suffix(" fps"));
        });
        row(ui, t("Screen capture method"), "", |ui| {
            combo(ui, "src", &mut r.source, CaptureSource::ALL);
        });
        sub(ui, "GIF");
        row(ui, t("Frame rate"), "", |ui| {
            ui.add(egui::Slider::new(&mut r.gif_fps, 5..=50).suffix(" fps"));
        });
        row(ui, t("Smooth gradients (dithering)"), "", |ui| {
            toggle(ui, &mut r.gif_dither);
        });
        row(ui, t("Maximum width"), t("0 = original size"), |ui| {
            ui.add(egui::DragValue::new(&mut r.gif_max_width).range(0..=3840).suffix(" px"));
        });
        sub(ui, "FFmpeg");
        ui.label(RichText::new(t("Only needed for the \"via FFmpeg\" formats, the video converter and video stickers.")).small().color(tk.muted));
        row(ui, t("Status"), "", |ui| match &ff {
            Some(p) => {
                theme::tag(ui, t("Found"), tk.green);
                ui.label(RichText::new(p.display().to_string()).small().color(tk.muted));
            }
            None => theme::tag(ui, t("Not installed"), tk.amber),
        });
        row(ui, t("Codec"), "", |ui| {
            combo(ui, "codec", &mut r.codec, VideoCodec::ALL);
        });
        row(ui, t("Quality (CRF)"), t("Lower is better"), |ui| {
            ui.add(egui::Slider::new(&mut r.quality, 0..=51));
        });
        row(ui, t("Extra arguments"), "", |ui| {
            ui.text_edit_singleline(&mut r.extra_ffmpeg_args);
        });
        row(ui, t("FFmpeg location"), "", |ui| {
            ui.add(egui::TextEdit::singleline(&mut app.cfg.general.ffmpeg_path).hint_text(t("Found automatically")).desired_width(220.0));
        });
        let busy = app.settings_state.ffmpeg_progress.clone();
        match busy {
            Some(st) => {
                let (p, msg) = st.lock().clone();
                ui.add(egui::ProgressBar::new(p).text(msg));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                if p >= 1.0 && ui.button(t("OK")).clicked() {
                    app.settings_state.ffmpeg_progress = None;
                }
            }
            None => {
                if ff.is_none() && icons::labeled(ui, Ic::Download, t("Download FFmpeg (about 30 MB)")).clicked() {
                    let st = Arc::new(parking_lot::Mutex::new((0.0f32, t("Downloading").to_string())));
                    app.settings_state.ffmpeg_progress = Some(st.clone());
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let r = download_ffmpeg(&st, &ctx);
                        *st.lock() = (1.0, match r {
                            Ok(p) => tf("Installed {0}", &[&p.display().to_string()]),
                            Err(e) => format!("{}: {e}", t("Failed")),
                        });
                        ctx.request_repaint();
                    });
                }
            }
        }
        sub(ui, t("Lossless BTV"));
        row(ui, t("Also save an MP4 copy"), t("BTV files open only in BTShareX"), |ui| {
            toggle(ui, &mut app.cfg.record.convert_btv_to_mp4);
        });
    });
}

fn download_ffmpeg(st: &parking_lot::Mutex<(f32, String)>, ctx: &egui::Context) -> Result<std::path::PathBuf, String> {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    let url = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";
    let client = reqwest::blocking::Client::builder().user_agent("BTShareX/1.0").timeout(std::time::Duration::from_secs(600)).build().map_err(|e| e.to_string())?;
    let mut resp = client.get(url).send().and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let total = resp.content_length().unwrap_or(0);
    let zip = crate::paths::temp_dir().join("ffmpeg.zip");
    let mut f = std::fs::File::create(&zip).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 1 << 16];
    let mut done = 0u64;
    loop {
        let n = resp.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if total > 0 {
            *st.lock() = (done as f32 / total as f32 * 0.9, format!("{} {}", t("Downloading"), crate::paths::human_size(done)));
            ctx.request_repaint();
        }
    }
    drop(f);
    *st.lock() = (0.92, t("Extracting").into());
    let out = crate::paths::temp_dir().join("ffmpeg_extract");
    let _ = std::fs::remove_dir_all(&out);
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &format!("Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", zip.display(), out.display())])
        .creation_flags(platform::CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("extract failed".into());
    }
    fn find(dir: &std::path::Path) -> Option<std::path::PathBuf> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(x) = find(&p) {
                    return Some(x);
                }
            } else if p.file_name().map(|n| n.eq_ignore_ascii_case("ffmpeg.exe")).unwrap_or(false) {
                return Some(p);
            }
        }
        None
    }
    let exe = find(&out).ok_or("ffmpeg.exe not found in archive")?;
    let dst = crate::paths::tools_dir().join("ffmpeg.exe");
    std::fs::copy(&exe, &dst).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_file(&zip);
    Ok(dst)
}

// ------------------------------------------------------------------ uploads

fn uploads(app: &mut App, ui: &mut egui::Ui) {
    use crate::upload::{destinations as dests, DestKind};
    let custom = app.cfg.custom_uploaders.clone();
    for (label, hint, kind, id) in [(t("Images"), "", DestKind::Image, "di"), (t("Text"), "", DestKind::Text, "dt"), (t("Other files"), "", DestKind::File, "df"), (t("Link shortener"), "", DestKind::UrlShortener, "ds")] {
        let v = match kind {
            DestKind::Image => &mut app.cfg.upload.image_destination,
            DestKind::Text => &mut app.cfg.upload.text_destination,
            DestKind::File => &mut app.cfg.upload.file_destination,
            _ => &mut app.cfg.upload.url_shortener,
        };
        row(ui, label, hint, |ui| {
            egui::ComboBox::from_id_salt(id).width(240.0).selected_text(v.clone()).show_ui(ui, |ui| {
                for d in dests(kind, &custom) {
                    ui.selectable_value(v, d.clone(), d);
                }
            });
        });
    }
    row(ui, t("Copied link format"), "$url  $shorturl  $filename", |ui| {
        ui.text_edit_singleline(&mut app.cfg.upload.clipboard_url_format);
    });
    more(ui, "accounts", t("Accounts and keys"), |ui| crate::upload::accounts_ui(ui, &mut app.cfg.accounts));
    more(ui, "custom", t("Custom uploaders (ShareX .sxcu compatible)"), |ui| {
        if icons::labeled(ui, Ic::Download, t("Import .sxcu files")).clicked() {
            if let Some(files) = rfd::FileDialog::new().add_filter("ShareX custom uploader", &["sxcu"]).pick_files() {
                for f in files {
                    match crate::upload::custom::import_sxcu(&f) {
                        Ok(u) => app.cfg.custom_uploaders.push(u),
                        Err(e) => app.settings_state.message = e,
                    }
                }
            }
        }
        if !app.settings_state.message.is_empty() {
            ui.label(RichText::new(&app.settings_state.message).color(tokens(ui.ctx()).red.1));
        }
        crate::upload::custom::custom_uploaders_ui(ui, &mut app.cfg.custom_uploaders);
    });
    more(ui, "upmore", t("More options"), |ui| {
        let u = &mut app.cfg.upload;
        sub(ui, t("After upload"));
        task_checks(ui, &mut app.cfg.after_upload, AfterUploadTask::ALL);
        row(ui, t("Share service"), "", |ui| {
            egui::ComboBox::from_id_salt("share").width(240.0).selected_text(u.url_sharing.clone()).show_ui(ui, |ui| {
                for d in dests(DestKind::UrlSharing, &custom) {
                    ui.selectable_value(&mut u.url_sharing, d.clone(), d);
                }
            });
        });
        sub(ui, t("Clipboard upload"));
        row(ui, t("Links: download and upload the file"), "", |ui| {
            toggle(ui, &mut u.clipboard_upload_url_contents);
        });
        row(ui, t("Links: shorten instead"), "", |ui| {
            toggle(ui, &mut u.clipboard_upload_shorten_url);
        });
        row(ui, t("Random file names"), "", |ui| {
            toggle(ui, &mut u.file_upload_random_name);
        });
        row(ui, t("Retries"), "", |ui| {
            ui.add(egui::Slider::new(&mut u.retry_count, 0..=5));
        });
        row(ui, t("Timeout"), "", |ui| {
            ui.add(egui::Slider::new(&mut u.timeout_s, 10..=600).suffix(" s"));
        });
        row(ui, t("Proxy"), "http://host:port", |ui| {
            ui.text_edit_singleline(&mut app.cfg.general.proxy);
        });
        sub(ui, t("Per file type"));
        let file_dests = dests(DestKind::File, &custom);
        let mut del = None;
        for (i, f) in u.uploader_filters.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut f.extensions).hint_text("mp4, zip").desired_width(140.0));
                egui::ComboBox::from_id_salt(("flt", i)).selected_text(f.destination.clone()).show_ui(ui, |ui| {
                    for d in &file_dests {
                        ui.selectable_value(&mut f.destination, d.clone(), d);
                    }
                });
                if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            u.uploader_filters.remove(i);
        }
        if icons::labeled(ui, Ic::Plus, t("Add rule")).clicked() {
            u.uploader_filters.push(Default::default());
        }
        sub(ui, t("Watch folders"));
        ui.label(RichText::new(t("New files in these folders are uploaded automatically.")).small().color(tokens(ui.ctx()).muted));
        let mut del = None;
        let mut changed = false;
        for (i, w) in app.cfg.watch_folders.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut w.enabled, "").changed();
                changed |= ui.add(egui::TextEdit::singleline(&mut w.folder).desired_width(220.0)).changed();
                changed |= ui.add(egui::TextEdit::singleline(&mut w.filter).desired_width(100.0)).changed();
                if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            app.cfg.watch_folders.remove(i);
            changed = true;
        }
        if icons::labeled(ui, Ic::Plus, t("Add folder")).clicked() {
            if let Some(p) = rfd::FileDialog::new().pick_folder() {
                app.cfg.watch_folders.push(WatchFolder { folder: p.display().to_string(), ..Default::default() });
                changed = true;
            }
        }
        if changed {
            app.restart_watchers();
        }
    });
}

// ------------------------------------------------------------------ advanced

fn advanced(app: &mut App, ui: &mut egui::Ui) {
    let tk = tokens(ui.ctx());
    sub(ui, t("Sticker packs"));
    ui.label(RichText::new(t("Downloaded from their original sources. Animated stickers turn a screenshot into a looping GIF.")).small().color(tk.muted));
    let installed: Vec<String> = app.settings_state.sticker_list.get_or_insert_with(|| crate::stickers::installed_packs().into_iter().map(|p| p.manifest.id).collect()).clone();
    let busy = app.settings_state.sticker_busy.is_some();
    if let Some((p, msg)) = &app.settings_state.sticker_progress {
        ui.add(egui::ProgressBar::new(*p).text(msg.clone()));
        if *p >= 1.0 && busy {
            app.settings_state.sticker_busy = None;
            app.settings_state.sticker_list = None;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    for def in crate::stickers::PACKS {
        let is_in = installed.iter().any(|i| i == def.id);
        row(ui, def.name, &format!("{} · ~{:.1} MB · {}", if def.animated { t("Animated") } else { t("Static") }, def.approx_mb, def.credit), |ui| {
            if is_in {
                theme::tag(ui, t("Installed"), tk.green);
                if ui.add_enabled(!busy, egui::Button::new(t("Remove"))).clicked() {
                    let _ = crate::stickers::remove_pack(def.id);
                    app.settings_state.sticker_list = None;
                }
            } else if ui.add_enabled(!busy, egui::Button::new(t("Install"))).clicked() {
                let cancel = Arc::new(AtomicBool::new(false));
                app.settings_state.sticker_busy = Some(cancel.clone());
                let ui_h = app.ui.clone();
                let def = *def;
                std::thread::spawn(move || {
                    let h2 = ui_h.clone();
                    let r = crate::stickers::install_pack(&def, &crate::stickers::user_root(), &move |p, m| h2.send(Cmd::StickerProgress(p.min(0.99), m.to_string())), &cancel);
                    ui_h.send(Cmd::StickerProgress(1.0, match r {
                        Ok(()) => tf("{0} installed", &[def.name]),
                        Err(e) => e,
                    }));
                });
            }
        });
    }
    sub(ui, t("Pinned images"));
    let tl = &mut app.cfg.tools;
    row(ui, t("Opacity"), t("Ctrl + wheel changes it on a pin"), |ui| {
        ui.add(egui::Slider::new(&mut tl.pin_opacity, 0.1..=1.0));
    });
    row(ui, t("Always on top"), "", |ui| {
        toggle(ui, &mut tl.pin_top_most);
    });
    sub(ui, t("Image analysis (AI)"));
    row(ui, t("Provider"), "", |ui| {
        egui::ComboBox::from_id_salt("ai").width(240.0).selected_text(tl.ai_provider.clone()).show_ui(ui, |ui| {
            for p in ["OpenAI", "OpenRouter", "Gemini", "Ollama"] {
                ui.selectable_value(&mut tl.ai_provider, p.to_string(), p);
            }
        });
    });
    row(ui, t("API key"), "", |ui| {
        ui.add(egui::TextEdit::singleline(&mut tl.ai_api_key).password(true).desired_width(240.0));
    });
    row(ui, t("Model"), "", |ui| {
        ui.text_edit_singleline(&mut tl.ai_model);
    });
    more(ui, "adv_tools", t("More tool options"), |ui| {
        let tl = &mut app.cfg.tools;
        row(ui, t("Custom AI endpoint"), "", |ui| {
            ui.text_edit_singleline(&mut tl.ai_base_url);
        });
        ui.label(t("AI prompt"));
        ui.add(egui::TextEdit::multiline(&mut tl.ai_prompt).desired_width(f32::INFINITY).desired_rows(3));
        sub(ui, t("Text recognition search links"));
        let mut del = None;
        for (i, (name, url)) in tl.ocr_service_links.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(name).desired_width(120.0));
                ui.add(egui::TextEdit::singleline(url).desired_width(320.0));
                if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            tl.ocr_service_links.remove(i);
        }
        sub(ui, t("Color formats"));
        let mut del = None;
        for (i, f) in tl.color_formats.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.text_edit_singleline(f);
                if icons::button(ui, Ic::Trash, t("Delete")).clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            tl.color_formats.remove(i);
        }
    });
    sub(ui, t("History and data"));
    row(ui, t("Keep a history"), "", |ui| {
        toggle(ui, &mut app.cfg.history.enabled);
    });
    row(ui, t("History limit"), t("0 = unlimited"), |ui| {
        ui.add(egui::DragValue::new(&mut app.cfg.history.max_items).range(0..=100000));
    });
    row(ui, t("Settings and data"), if crate::paths::is_portable() { t("Portable mode") } else { "" }, |ui| {
        if icons::button(ui, Ic::Folder, t("Open data folder")).clicked() {
            platform::open_path(&crate::paths::data_dir());
        }
        if icons::button(ui, Ic::File, t("Open logs")).clicked() {
            platform::open_path(&crate::paths::logs_dir());
        }
        if icons::button(ui, Ic::Upload, t("Export settings")).clicked() {
            if let Some(p) = rfd::FileDialog::new().set_file_name("BTShareX-Settings.json").save_file() {
                let _ = app.cfg.save(&p);
            }
        }
        if icons::button(ui, Ic::Download, t("Import settings")).clicked() {
            if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                app.cfg = Config::load(&p);
                app.apply_hotkeys();
                super::theme::apply(ui.ctx(), &app.cfg);
            }
        }
    });
    row(ui, t("Clear history"), t("Files are kept"), |ui| {
        if ui.button(t("Clear")).clicked() && rfd::MessageDialog::new().set_title("BTShareX").set_description(t("Delete all history entries? Files are not deleted.")).set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes {
            app.history.clear();
        }
    });
    row(ui, t("Reset all settings"), "", |ui| {
        if ui.button(t("Reset")).clicked() && rfd::MessageDialog::new().set_title("BTShareX").set_description(t("Reset every setting to its default value?")).set_buttons(rfd::MessageButtons::YesNo).show() == rfd::MessageDialogResult::Yes {
            app.cfg = Config::default();
            app.apply_hotkeys();
            super::theme::apply(ui.ctx(), &app.cfg);
        }
    });
    more(ui, "log", t("Log"), |ui| {
        let lines = crate::config::log::lines();
        egui::ScrollArea::vertical().id_salt("log").max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
            for l in lines.iter().rev().take(300).rev() {
                ui.label(RichText::new(l).monospace().small().color(tk.muted));
            }
        });
    });
}
