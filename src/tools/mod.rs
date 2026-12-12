pub mod ai;
pub mod hash;
pub mod imagetools;
pub mod indexer;
pub mod metadata;
pub mod qr;
pub mod video;

use crate::config::ToolSettings;
use eframe::egui;
use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    time::Duration,
};

type Res<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Default)]
struct Progress(Arc<Mutex<(f32, String)>>);
impl Progress {
    fn set(&self, f: f32, label: impl Into<String>) {
        if let Ok(mut p) = self.0.lock() {
            *p = (f.clamp(0., 1.), label.into());
        }
    }
}
struct Job<T> {
    rx: Option<mpsc::Receiver<Res<T>>>,
    progress: Progress,
    error: String,
}
impl<T> Default for Job<T> {
    fn default() -> Self {
        Self {
            rx: None,
            progress: Progress::default(),
            error: String::new(),
        }
    }
}
impl<T: Send + 'static> Job<T> {
    fn start(&mut self, work: impl FnOnce(Progress) -> Res<T> + Send + 'static) {
        if self.rx.is_some() {
            return;
        }
        self.error.clear();
        let (tx, rx) = mpsc::channel();
        self.progress = Progress::default();
        let progress = self.progress.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work(progress));
        });
        self.rx = Some(rx);
    }
    fn button(&self, ui: &mut egui::Ui, label: &str) -> bool {
        ui.add_enabled(self.rx.is_none(), egui::Button::new(label))
            .clicked()
    }
    fn poll(&mut self, ui: &mut egui::Ui) -> Option<T> {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(r) => {
                    self.rx = None;
                    match r {
                        Ok(v) => return Some(v),
                        Err(e) => self.error = e,
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    self.error = "Worker stopped unexpectedly".into()
                }
                Err(mpsc::TryRecvError::Empty) => {
                    if let Ok(p) = self.progress.0.lock() {
                        ui.add(
                            egui::ProgressBar::new(p.0)
                                .animate(true)
                                .text(if p.1.is_empty() { "Working…" } else { &p.1 }),
                        );
                    }
                    ui.ctx().request_repaint();
                }
            }
        }
        if !self.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.error);
        }
        None
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    File,
    Folder,
    Save,
}
fn drops(ui: &egui::Ui, rect: egui::Rect) -> Vec<PathBuf> {
    if !ui.rect_contains_pointer(rect) {
        return vec![];
    }
    ui.ctx()
        .input(|i| i.raw.dropped_files.clone())
        .into_iter()
        .filter_map(|f| f.path)
        .collect()
}
fn path_input(ui: &mut egui::Ui, label: &str, value: &mut String, kind: Pick) {
    ui.label(label);
    let response = ui
        .horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(value)
                    .desired_width((ui.available_width() - 92.).max(60.)),
            );
            if ui.button("Browse…").clicked() {
                let d = rfd::FileDialog::new();
                if let Some(p) = match kind {
                    Pick::File => d.pick_file(),
                    Pick::Folder => d.pick_folder(),
                    Pick::Save => d.save_file(),
                } {
                    *value = p.display().to_string();
                }
            }
        })
        .response;
    if let Some(p) = drops(ui, response.rect).into_iter().next() {
        *value = p.display().to_string();
    }
}
#[derive(Default)]
struct Files(Vec<String>);
impl Files {
    fn ui(&mut self, ui: &mut egui::Ui) {
        if self.0.is_empty() {
            self.0.push(String::new())
        }
        let mut action = None;
        let list = egui::ScrollArea::vertical()
            .id_salt("inputs")
            .max_height(160.)
            .show(ui, |ui| {
                for (i, p) in self.0.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(p)
                                .desired_width((ui.available_width() - 100.).max(60.)),
                        );
                        for (symbol, delta) in [("↑", -1), ("↓", 1), ("×", 0)] {
                            if ui.small_button(symbol).clicked() {
                                action = Some((i, delta));
                            }
                        }
                    });
                }
            });
        if let Some((i, d)) = action {
            if d == 0 {
                self.0.remove(i);
            } else if let Some(j) = i.checked_add_signed(d) {
                if j < self.0.len() {
                    self.0.swap(i, j);
                }
            }
        }
        let mut add = Vec::new();
        let buttons = ui.horizontal(|ui| {
            if ui.button("Browse…").clicked() {
                add.extend(rfd::FileDialog::new().pick_files().unwrap_or_default());
            }
            if ui.button("Add path").clicked() {
                self.0.push(String::new());
            }
        });
        add.extend(drops(ui, list.inner_rect.union(buttons.response.rect)));
        if !add.is_empty() {
            self.0.retain(|p| !p.trim().is_empty());
            self.0
                .extend(add.into_iter().map(|p| p.display().to_string()));
        }
    }
    fn paths(&self) -> Vec<PathBuf> {
        self.0
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect()
    }
}
// A same-directory move publishes the finished file on NTFS and removable media.
fn publish(tmp: &Path, path: &Path) -> Res<()> {
    use windows::{core::HSTRING, Win32::Storage::FileSystem::MoveFileW};
    let from = HSTRING::from(tmp.as_os_str());
    let to = HSTRING::from(path.as_os_str());
    if from.as_wide().contains(&0) || to.as_wide().contains(&0) {
        return Err("Invalid output path".into());
    }
    // Both strings are NUL-terminated and live through the synchronous call.
    unsafe { MoveFileW(&from, &to) }.map_err(|e| format!("{}: {e}", path.display()))
}
fn new_output(path: &Path, write: impl FnOnce(&mut File) -> Res<()>) -> Res<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    let tmp = parent.join(format!(".btsharex-{:016x}.tmp", rand::random::<u64>()));
    let mut f = File::create_new(&tmp).map_err(err)?;
    let result = write(&mut f).and_then(|_| f.sync_all().map_err(err));
    drop(f);
    let result = result.and_then(|_| publish(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    result
}
fn save_png(img: &image::RgbaImage, path: &Path) -> Res<()> {
    new_output(path, |f| {
        img.write_to(f, image::ImageFormat::Png).map_err(err)
    })
}
fn choice(ui: &mut egui::Ui, label: &str, value: &mut String, items: &[&str]) {
    egui::ComboBox::from_label(label)
        .selected_text(value.as_str())
        .show_ui(ui, |ui| {
            for &s in items {
                ui.selectable_value(value, s.to_owned(), s);
            }
        });
}
