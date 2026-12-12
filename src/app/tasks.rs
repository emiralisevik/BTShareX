//! Capture / upload job pipeline. Jobs run on worker threads; interactive steps ask the
//! UI thread through `UiHandle::ask` and block until the user answers.

use super::{Cmd, TaskInfo, TaskStatus, UiHandle, UiRequest};
use crate::config::{log, AfterCaptureTask as AC, AfterUploadTask as AU, FileExistAction, ImageFormat, TaskSettings};
use crate::editor::EditorAction;
use crate::history::{History, HistoryItem};
use crate::i18n::{t, tf};
use crate::platform::{self, SoundKind};
use crate::upload::{self, DestKind, UploadCtx, UploadResult};
use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct CaptureMeta {
    pub window_title: String,
    pub process: String,
}

impl CaptureMeta {
    pub fn from_foreground() -> Self {
        let h = platform::foreground_window();
        if h == 0 {
            return Self::default();
        }
        let w = platform::window_info(h);
        CaptureMeta { window_title: w.title, process: w.process }
    }
}

#[derive(Clone)]
pub struct JobCtx {
    pub ui: UiHandle,
    pub ts: TaskSettings,
    pub history: Arc<History>,
    pub cancel: Arc<AtomicBool>,
    pub info: TaskInfo,
}

impl JobCtx {
    pub fn new(ui: UiHandle, ts: TaskSettings, history: Arc<History>, title: &str) -> Self {
        let info = TaskInfo { id: rand::random(), title: title.to_string(), status: TaskStatus::Working, time: chrono::Local::now().format("%H:%M:%S").to_string(), ..Default::default() };
        let cancel = Arc::new(AtomicBool::new(false));
        ui.register_cancel(info.id, cancel.clone());
        let c = JobCtx { ui, ts, history, cancel, info };
        c.update();
        c
    }
    fn update(&self) {
        self.ui.send(Cmd::Task(self.info.clone()));
    }
    fn status(&mut self, s: impl Into<String>) {
        self.info.message = s.into();
        self.update();
    }
    fn fail(&mut self, e: &str) {
        log::error(e);
        self.info.status = TaskStatus::Failed;
        self.info.error = e.to_string();
        self.update();
        if self.ts.cfg.general.play_sounds {
            platform::play_sound(SoundKind::Error);
        }
        self.ui.toast(super::Toast { title: t("Task failed").into(), text: e.to_string(), ..Default::default() });
    }
}

// ------------------------------------------------------------------ encoding / saving

pub fn encode_image(img: &RgbaImage, fmt: ImageFormat, jpeg_q: u8, max_png: bool) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;
    let mut out = Vec::new();
    let (w, h) = (img.width(), img.height());
    match fmt {
        ImageFormat::Png => {
            let (ct, ft) = if max_png { (image::codecs::png::CompressionType::Best, image::codecs::png::FilterType::Adaptive) } else { (image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Adaptive) };
            let opaque = img.pixels().all(|p| p[3] == 255);
            let enc = image::codecs::png::PngEncoder::new_with_quality(&mut out, ct, ft);
            if opaque {
                let rgb: Vec<u8> = img.pixels().flat_map(|p| [p[0], p[1], p[2]]).collect();
                enc.write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
            } else {
                enc.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?;
            }
        }
        ImageFormat::Jpeg => {
            let rgb: Vec<u8> = img.pixels().flat_map(|p| {
                let a = p[3] as u32;
                // flatten onto white
                [((p[0] as u32 * a + 255 * (255 - a)) / 255) as u8, ((p[1] as u32 * a + 255 * (255 - a)) / 255) as u8, ((p[2] as u32 * a + 255 * (255 - a)) / 255) as u8]
            }).collect();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, jpeg_q.clamp(1, 100)).write_image(&rgb, w, h, image::ExtendedColorType::Rgb8).map_err(|e| e.to_string())?;
        }
        ImageFormat::Bti => out = crate::codec::bti::encode(img),
        ImageFormat::WebP => image::codecs::webp::WebPEncoder::new_lossless(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?,
        ImageFormat::Gif => {
            let mut g = gif::Encoder::new(&mut out, w as u16, h as u16, &[]).map_err(|e| e.to_string())?;
            let mut px = img.as_raw().clone();
            let f = gif::Frame::from_rgba_speed(w as u16, h as u16, &mut px, 10);
            g.write_frame(&f).map_err(|e| e.to_string())?;
        }
        ImageFormat::Bmp => image::codecs::bmp::BmpEncoder::new(&mut out).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?,
        ImageFormat::Tiff => image::codecs::tiff::TiffEncoder::new(std::io::Cursor::new(&mut out)).write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| e.to_string())?,
    }
    Ok(out)
}

fn file_name(ts: &TaskSettings, meta: &CaptureMeta, w: u32, h: u32, ext: &str) -> String {
    let cfg = &ts.cfg;
    let ctx = crate::namepattern::NameContext { window_title: &meta.window_title, process_name: &meta.process, width: w, height: h, auto_increment: next_increment(), max_title_len: cfg.naming.max_title_len as usize };
    let pat = if meta.window_title.is_empty() { &ts.name_pattern } else { &cfg.naming.pattern_window };
    let name = crate::paths::sanitize_file_name(&crate::namepattern::parse(pat, &ctx));
    format!("{name}.{ext}")
}

static INCREMENT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_increment(v: u64) {
    INCREMENT.store(v, Ordering::Relaxed);
}

pub fn increment() -> u64 {
    INCREMENT.load(Ordering::Relaxed)
}

fn next_increment() -> u64 {
    INCREMENT.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn target_folder(ts: &TaskSettings) -> PathBuf {
    let mut dir = ts.screenshots_folder.clone();
    if ts.cfg.general.use_subfolder_pattern && !ts.cfg.general.subfolder_pattern.trim().is_empty() {
        let sub = crate::namepattern::parse(&ts.cfg.general.subfolder_pattern, &Default::default());
        for part in sub.split(['/', '\\']) {
            if !part.trim().is_empty() {
                dir = dir.join(crate::paths::sanitize_file_name(part));
            }
        }
    }
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Writes bytes honouring the "file exists" policy. Returns the final path.
fn write_file(ui: &UiHandle, path: PathBuf, data: &[u8], policy: FileExistAction) -> Result<Option<PathBuf>, String> {
    let path = if path.exists() {
        match policy {
            FileExistAction::Overwrite => path,
            FileExistAction::UniqueName => crate::paths::unique_path(path),
            FileExistAction::Cancel => return Ok(None),
            FileExistAction::Ask => match ui.ask(|reply| UiRequest::FileExists { path: path.clone(), reply }) {
                Some(Some(p)) => p,
                _ => return Ok(None),
            },
        }
    } else {
        path
    };
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(&path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(Some(path))
}

pub fn copy_image_to_clipboard(img: &RgbaImage) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    cb.set_image(arboard::ImageData { width: img.width() as usize, height: img.height() as usize, bytes: std::borrow::Cow::Borrowed(img.as_raw()) }).map_err(|e| e.to_string())
}

pub fn copy_text(text: &str) {
    if let Ok(mut cb) = arboard::Clipboard::new() {
        let _ = cb.set_text(text.to_string());
    }
}

pub fn make_thumb(img: &RgbaImage, max: u32) -> RgbaImage {
    let (w, h) = (img.width().max(1), img.height().max(1));
    let s = (max as f32 / w.max(h) as f32).min(1.0);
    image::imageops::thumbnail(img, ((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1))
}

// ------------------------------------------------------------------ external actions

fn run_actions(ts: &TaskSettings, file: &Path) -> Option<PathBuf> {
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let mut current = file.to_path_buf();
    for a in ts.cfg.actions.iter().filter(|a| a.enabled && !a.path.is_empty()) {
        if !a.extensions.trim().is_empty() && !a.extensions.split([',', ';', ' ']).any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&ext)) {
            continue;
        }
        let output = if a.output_ext.trim().is_empty() { None } else { Some(current.with_extension(a.output_ext.trim().trim_start_matches('.'))) };
        let args = a.args.replace("%input", &current.display().to_string()).replace("%output", &output.as_ref().map(|o| o.display().to_string()).unwrap_or_default());
        let mut cmd = std::process::Command::new(&a.path);
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(&args);
        if a.hidden_window {
            cmd.creation_flags(platform::CREATE_NO_WINDOW);
        }
        match cmd.status() {
            Ok(_) => {
                if let Some(o) = output.filter(|o| o.exists()) {
                    if a.delete_input {
                        let _ = std::fs::remove_file(&current);
                    }
                    current = o;
                }
            }
            Err(e) => log::warn(&format!("Action {} failed: {e}", a.name)),
        }
    }
    (current != file).then_some(current)
}

// ------------------------------------------------------------------ upload

pub fn upload_ctx<'a>(ts: &'a TaskSettings, cancel: &'a AtomicBool, progress: &'a (dyn Fn(u64, u64) + Sync)) -> UploadCtx<'a> {
    UploadCtx { accounts: &ts.cfg.accounts, custom: &ts.cfg.custom_uploaders, timeout_s: ts.cfg.upload.timeout_s, proxy: &ts.cfg.general.proxy, cancel, progress }
}

fn destination_for(ts: &TaskSettings, path: &Path, default: &str) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    for f in &ts.cfg.upload.uploader_filters {
        if f.extensions.split([',', ';', ' ']).any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&ext)) && !f.destination.is_empty() {
            return f.destination.clone();
        }
    }
    default.to_string()
}

fn do_upload(job: &mut JobCtx, path: &Path, dest: &str) -> Result<UploadResult, String> {
    job.status(tf("Uploading to {0}...", &[dest]));
    let ui = job.ui.clone();
    let info = parking_lot::Mutex::new(job.info.clone());
    let last = parking_lot::Mutex::new(std::time::Instant::now());
    let progress = move |sent: u64, total: u64| {
        // throttle UI updates to ~15/s
        let mut l = last.lock();
        if l.elapsed().as_millis() < 66 && sent < total {
            return;
        }
        *l = std::time::Instant::now();
        let mut i = info.lock();
        i.progress = if total > 0 { sent as f32 / total as f32 } else { 0.0 };
        ui.send(Cmd::Task(i.clone()));
    };
    let name = if job.ts.cfg.upload.file_upload_random_name {
        format!("{}.{}", crate::namepattern::parse("%ra{12}", &Default::default()), path.extension().and_then(|e| e.to_str()).unwrap_or("bin"))
    } else {
        path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into())
    };
    let mut last = String::new();
    for attempt in 0..=job.ts.cfg.upload.retry_count {
        if job.cancel.load(Ordering::Relaxed) {
            return Err(t("Cancelled").into());
        }
        let ctx = upload_ctx(&job.ts, &job.cancel, &progress);
        match upload::upload_file(dest, path, &name, &ctx) {
            Ok(r) => return Ok(r),
            Err(e) => {
                last = e;
                if attempt < job.ts.cfg.upload.retry_count {
                    std::thread::sleep(std::time::Duration::from_millis(800));
                }
            }
        }
    }
    Err(last)
}

/// After-upload steps (shorten, share, copy, open, QR, window) + history + toast.
fn after_upload(job: &mut JobCtx, mut r: UploadResult, file: Option<&Path>, dest: &str, thumb: Option<RgbaImage>, dims: (u32, u32)) {
    let ts = job.ts.clone();
    if ts.has_up(AU::UseURLShortener) && !r.url.is_empty() {
        job.status(t("Shortening URL..."));
        let noop = |_: u64, _: u64| {};
        let ctx = upload_ctx(&ts, &job.cancel, &noop);
        match upload::shorten_url(&ts.cfg.upload.url_shortener, &r.url, &ctx) {
            Ok(s) => r.short_url = Some(s),
            Err(e) => log::warn(&format!("URL shortener: {e}")),
        }
    }
    let shown = crate::namepattern::format_result(&ts.cfg.upload.clipboard_url_format, &r, file);
    if ts.has_up(AU::ShareURL) {
        let _ = upload::share_url(&ts.cfg.upload.url_sharing, r.short_url.as_deref().unwrap_or(&r.url));
    }
    if ts.has_up(AU::CopyURLToClipboard) {
        copy_text(&shown);
    }
    if ts.has_up(AU::OpenURL) {
        platform::open_url(r.short_url.as_deref().unwrap_or(&r.url));
    }
    if ts.has_up(AU::ShowQRCode) {
        job.ui.send(Cmd::Ui(UiRequest::ShowQr(shown.clone())));
    }
    if ts.has_up(AU::ShowAfterUploadWindow) {
        job.ui.send(Cmd::Ui(UiRequest::AfterUpload { result: r.clone(), file: file.map(|p| p.to_path_buf()) }));
    }
    job.info.url = r.short_url.clone().unwrap_or_else(|| r.url.clone());
    if ts.cfg.history.enabled {
        let size = file.and_then(|f| std::fs::metadata(f).ok()).map(|m| m.len()).unwrap_or(0);
        job.history.add(HistoryItem {
            file_path: file.map(|f| f.display().to_string()).unwrap_or_default(),
            file_name: file.and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| job.info.title.clone()),
            kind: if dims.0 > 0 { "Image".into() } else { "File".into() },
            url: r.url.clone(),
            short_url: r.short_url.clone().unwrap_or_default(),
            thumbnail_url: r.thumbnail_url.clone().unwrap_or_default(),
            deletion_url: r.deletion_url.clone().unwrap_or_default(),
            host: dest.to_string(),
            width: dims.0,
            height: dims.1,
            size,
            ..Default::default()
        });
    }
    job.ui.toast(super::Toast { title: t("Upload completed").into(), text: shown, url: job.info.url.clone(), file: file.map(|p| p.to_path_buf()), thumb, ..Default::default() });
}

fn finish(job: &mut JobCtx) {
    if job.info.status == TaskStatus::Working {
        job.info.status = TaskStatus::Completed;
        job.info.progress = 1.0;
        job.info.message.clear();
        job.update();
    }
}

// ------------------------------------------------------------------ image job

/// Runs all after-capture tasks for an image.
pub fn run_image_job(mut job: JobCtx, mut img: RgbaImage, meta: CaptureMeta) {
    let mut ts = job.ts.clone();
    job.info.thumb = Some(Arc::new(make_thumb(&img, 256)));
    job.info.kind = "Image".into();
    job.update();
    // quick task menu / after capture window can replace the task list
    if ts.has(AC::ShowQuickTaskMenu) {
        match job.ui.ask(|reply| UiRequest::QuickTask { reply }) {
            Some(Some(q)) => {
                ts.after_capture = q.tasks;
                ts.after_upload = q.after_upload;
            }
            _ => return cancel_job(job),
        }
    }
    if ts.has(AC::ShowAfterCaptureWindow) {
        match job.ui.ask(|reply| UiRequest::AfterCapture { thumb: make_thumb(&img, 360), tasks: ts.after_capture.clone(), reply }) {
            Some(Some(list)) => ts.after_capture = list,
            _ => return cancel_job(job),
        }
    }
    if ts.has(AC::BeautifyImage) {
        job.status(t("Beautifying..."));
        img = crate::effects::beautify(&img, &ts.cfg.image.beautifier);
    }
    if ts.has(AC::AddImageEffects) {
        if let Some(p) = ts.cfg.image.effect_presets.iter().find(|p| p.name == ts.effect_preset).or_else(|| ts.cfg.image.effect_presets.first()) {
            job.status(t("Applying effects..."));
            img = crate::effects::apply_preset(img, p);
        }
    }
    let mut animated: Option<Vec<u8>> = None;
    if ts.has(AC::AnnotateImage) {
        job.status(t("Editing..."));
        match job.ui.ask(|reply| UiRequest::Edit { img: img.clone(), title: meta.window_title.clone(), reply }) {
            Some(Some(out)) => {
                if out.action == EditorAction::Cancel {
                    return cancel_job(job);
                }
                img = out.image;
                animated = out.animated_gif;
                let extra = match out.action {
                    EditorAction::Save => Some(AC::SaveImageToFile),
                    EditorAction::SaveAs => Some(AC::SaveImageToFileWithDialog),
                    EditorAction::Copy => Some(AC::CopyImageToClipboard),
                    EditorAction::Upload => Some(AC::UploadImageToHost),
                    EditorAction::Pin => Some(AC::PinToScreen),
                    EditorAction::Print => Some(AC::SendImageToPrinter),
                    _ => None,
                };
                if let Some(e) = extra {
                    if out.action != EditorAction::Done {
                        // the button replaces the configured tasks with exactly what was asked
                        ts.after_capture = vec![e];
                        if e == AC::UploadImageToHost || e == AC::SendImageToPrinter {
                            ts.after_capture.insert(0, AC::SaveImageToFile);
                        }
                    }
                }
                job.info.thumb = Some(Arc::new(make_thumb(&img, 256)));
                job.update();
            }
            _ => return cancel_job(job),
        }
    }
    let (w, h) = (img.width(), img.height());
    if ts.has(AC::CopyImageToClipboard) {
        if let Err(e) = copy_image_to_clipboard(&img) {
            log::warn(&format!("clipboard: {e}"));
        }
    }
    if ts.has(AC::PinToScreen) {
        job.ui.send(Cmd::Ui(UiRequest::Pin(img.clone())));
    }
    if ts.has(AC::DoOCR) {
        job.status(t("Recognizing text..."));
        match crate::ocr::recognize(&img, &ts.cfg.capture.ocr_language, ts.cfg.capture.ocr_single_line) {
            Ok(text) => {
                if ts.cfg.capture.ocr_auto_copy && !text.is_empty() {
                    copy_text(&text);
                }
                job.ui.send(Cmd::Ui(UiRequest::ShowText { title: t("OCR result").into(), text, ocr: true }));
            }
            Err(e) => job.ui.toast(super::Toast { title: t("OCR").into(), text: e, ..Default::default() }),
        }
    }
    if ts.has(AC::ScanQRCode) {
        let codes = crate::tools::qr::decode_qr(&img);
        let text = if codes.is_empty() { t("No QR code found.").to_string() } else { codes.join("\n\n") };
        job.ui.send(Cmd::Ui(UiRequest::ShowText { title: t("QR code").into(), text, ocr: false }));
    }
    if ts.has(AC::AnalyzeImage) {
        job.ui.send(Cmd::Ui(UiRequest::AiAnalyze(img.clone())));
    }
    // ----- files
    let needs_file = [AC::SaveImageToFile, AC::SaveImageToFileWithDialog, AC::SaveThumbnailImageToFile, AC::PerformActions, AC::CopyFileToClipboard, AC::CopyFilePathToClipboard, AC::CopyFolderPathToClipboard, AC::ShowInExplorer, AC::UploadImageToHost, AC::SendImageToPrinter]
        .iter()
        .any(|t| ts.has(*t));
    let mut file: Option<PathBuf> = None;
    if needs_file {
        let icfg = &ts.cfg.image;
        let (mut data, mut ext) = match &animated {
            Some(g) => (g.clone(), "gif"),
            None => match encode_image(&img, icfg.format, icfg.jpeg_quality, icfg.png_max_compression) {
                Ok(d) => (d, icfg.format.ext()),
                Err(e) => return job.fail(&e),
            },
        };
        if animated.is_none() && icfg.auto_convert_large && data.len() as u64 > icfg.auto_convert_threshold_kb as u64 * 1024 {
            if let Ok(d2) = encode_image(&img, icfg.auto_convert_format, icfg.jpeg_quality, false) {
                if d2.len() < data.len() {
                    data = d2;
                    ext = icfg.auto_convert_format.ext();
                }
            }
        }
        let name = file_name(&ts, &meta, w, h, ext);
        let save_local = ts.has(AC::SaveImageToFile) || ts.has(AC::SaveImageToFileWithDialog);
        if ts.has(AC::SaveImageToFileWithDialog) {
            let dir = target_folder(&ts);
            if let Some(p) = rfd::FileDialog::new().set_directory(&dir).set_file_name(&name).add_filter(ext.to_uppercase(), &[ext]).save_file() {
                match std::fs::write(&p, &data) {
                    Ok(()) => file = Some(p),
                    Err(e) => return job.fail(&e.to_string()),
                }
            }
        }
        if file.is_none() {
            let dir = if save_local { target_folder(&ts) } else { crate::paths::temp_dir() };
            match write_file(&job.ui, dir.join(&name), &data, if save_local { ts.cfg.image.file_exists } else { FileExistAction::UniqueName }) {
                Ok(Some(p)) => file = Some(p),
                Ok(None) => return cancel_job(job),
                Err(e) => return job.fail(&e),
            }
        }
        job.info.file = file.clone();
        job.update();
        if ts.has(AC::SaveThumbnailImageToFile) {
            if let Some(f) = &file {
                let tw = icfg.thumbnail_width.max(1);
                if !(icfg.thumbnail_only_if_larger && w <= tw) {
                    let th = if icfg.thumbnail_height > 0 { icfg.thumbnail_height } else { (h as f32 * tw as f32 / w as f32).max(1.0) as u32 };
                    let thumb = image::imageops::resize(&img, tw, th, image::imageops::FilterType::Lanczos3);
                    let stem = f.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let tp = f.with_file_name(format!("{stem}{}.{}", icfg.thumbnail_suffix, ext));
                    if let Ok(d) = encode_image(&thumb, if ext == "gif" { ImageFormat::Png } else { icfg.format }, icfg.jpeg_quality, false) {
                        let _ = std::fs::write(tp, d);
                    }
                }
            }
        }
        if ts.has(AC::PerformActions) {
            if let Some(f) = &file {
                job.status(t("Running actions..."));
                if let Some(newf) = run_actions(&ts, f) {
                    file = Some(newf);
                }
            }
        }
        if let Some(f) = &file {
            if ts.has(AC::SendImageToPrinter) {
                platform::print_file(f);
            }
            if ts.has(AC::CopyFileToClipboard) {
                let _ = platform::clipboard_set_files(&[f.clone()]);
            }
            if ts.has(AC::CopyFilePathToClipboard) {
                copy_text(&f.display().to_string());
            }
            if ts.has(AC::CopyFolderPathToClipboard) {
                copy_text(&f.parent().map(|p| p.display().to_string()).unwrap_or_default());
            }
            if ts.has(AC::ShowInExplorer) {
                platform::show_in_explorer(f);
            }
        }
    }
    let saved_locally = file.is_some() && (ts.has(AC::SaveImageToFile) || ts.has(AC::SaveImageToFileWithDialog));
    if ts.has(AC::UploadImageToHost) {
        if let Some(f) = file.clone() {
            let mut dest = destination_for(&ts, &f, &ts.image_destination);
            if ts.has(AC::ShowBeforeUploadWindow) {
                match job.ui.ask(|reply| UiRequest::BeforeUpload { name: f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), kind: DestKind::Image, current: dest.clone(), reply }) {
                    Some(Some(d)) => dest = d,
                    _ => return cancel_job(job),
                }
            }
            match do_upload(&mut job, &f, &dest) {
                Ok(r) => after_upload(&mut job, r, Some(&f), &dest, Some(make_thumb(&img, 256)), (w, h)),
                Err(e) => return job.fail(&tf("Upload to {0} failed: {1}", &[&dest, &e])),
            }
            if ts.has(AC::DeleteFile) || !saved_locally {
                let _ = std::fs::remove_file(&f);
                if !saved_locally {
                    job.info.file = None;
                }
            }
        }
    } else {
        // local-only capture: record in history and notify
        if ts.cfg.history.enabled {
            if let Some(f) = &file {
                job.history.add(HistoryItem {
                    file_path: f.display().to_string(),
                    file_name: f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                    kind: "Image".into(),
                    width: w,
                    height: h,
                    size: std::fs::metadata(f).map(|m| m.len()).unwrap_or(0),
                    window_title: meta.window_title.clone(),
                    process: meta.process.clone(),
                    ..Default::default()
                });
            }
        }
        let text = if let Some(f) = &file {
            f.display().to_string()
        } else if ts.has(AC::CopyImageToClipboard) {
            t("Image copied to clipboard").to_string()
        } else {
            String::new()
        };
        if !text.is_empty() {
            job.ui.toast(super::Toast { title: t("Screenshot captured").into(), text, file: file.clone(), thumb: Some(make_thumb(&img, 256)), image: Some(Arc::new(img.clone())), ..Default::default() });
        }
        if ts.has(AC::DeleteFile) {
            if let Some(f) = &file {
                let _ = std::fs::remove_file(f);
            }
        }
    }
    finish(&mut job);
    if ts.cfg.general.play_sounds {
        platform::play_sound(SoundKind::TaskDone);
    }
}

fn cancel_job(mut job: JobCtx) {
    job.info.status = TaskStatus::Stopped;
    job.info.message = t("Cancelled").into();
    job.update();
}

// ------------------------------------------------------------------ file / text / url jobs

pub fn run_file_job(mut job: JobCtx, path: PathBuf, after_recording: bool) {
    let ts = job.ts.clone();
    job.info.kind = if crate::codec::is_video_ext(path.extension().and_then(|e| e.to_str()).unwrap_or("")) { "Video".into() } else { "File".into() };
    job.info.file = Some(path.clone());
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_string();
    if crate::codec::is_image_ext(&ext) {
        if let Ok(img) = crate::codec::load_image(&path) {
            job.info.thumb = Some(Arc::new(make_thumb(&img, 256)));
        }
    }
    job.update();
    let mut path = path;
    if after_recording {
        if ts.has(AC::PerformActions) {
            if let Some(n) = run_actions(&ts, &path) {
                path = n;
            }
        }
        if ts.has(AC::CopyFileToClipboard) {
            let _ = platform::clipboard_set_files(&[path.clone()]);
        }
        if ts.has(AC::CopyFilePathToClipboard) {
            copy_text(&path.display().to_string());
        }
        if ts.has(AC::ShowInExplorer) {
            platform::show_in_explorer(&path);
        }
        if ts.cfg.history.enabled {
            job.history.add(HistoryItem { file_path: path.display().to_string(), file_name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), kind: "Video".into(), size: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0), ..Default::default() });
        }
        if !ts.has(AC::UploadImageToHost) {
            job.ui.toast(super::Toast { title: t("Recording saved").into(), text: path.display().to_string(), file: Some(path.clone()), ..Default::default() });
            return finish(&mut job);
        }
    }
    let default = if crate::codec::is_image_ext(&ext) { &ts.image_destination } else if crate::codec::is_text_ext(&ext) { &ts.cfg.upload.text_destination } else { &ts.file_destination };
    let mut dest = destination_for(&ts, &path, default);
    if ts.has(AC::ShowBeforeUploadWindow) && !after_recording {
        match job.ui.ask(|reply| UiRequest::BeforeUpload { name: path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), kind: DestKind::File, current: dest.clone(), reply }) {
            Some(Some(d)) => dest = d,
            _ => return cancel_job(job),
        }
    }
    let thumb = job.info.thumb.as_ref().map(|t| (**t).clone());
    match do_upload(&mut job, &path, &dest) {
        Ok(r) => after_upload(&mut job, r, Some(&path), &dest, thumb, (0, 0)),
        Err(e) => return job.fail(&tf("Upload to {0} failed: {1}", &[&dest, &e])),
    }
    finish(&mut job);
}

pub fn run_text_job(mut job: JobCtx, text: String) {
    let ts = job.ts.clone();
    job.info.kind = "Text".into();
    let dest = ts.cfg.upload.text_destination.clone();
    job.status(tf("Uploading to {0}...", &[&dest]));
    let noop = |_: u64, _: u64| {};
    let ctx = upload_ctx(&ts, &job.cancel, &noop);
    let name = format!("{}.{}", crate::namepattern::parse(&ts.name_pattern, &Default::default()), ts.cfg.upload.text_ext);
    match upload::upload_text(&dest, &text, &name, &ctx) {
        Ok(r) => after_upload(&mut job, r, None, &dest, None, (0, 0)),
        Err(e) => return job.fail(&tf("Upload to {0} failed: {1}", &[&dest, &e])),
    }
    finish(&mut job);
}

pub fn run_shorten_job(mut job: JobCtx, url: String) {
    let ts = job.ts.clone();
    job.info.kind = "URL".into();
    let noop = |_: u64, _: u64| {};
    let ctx = upload_ctx(&ts, &job.cancel, &noop);
    match upload::shorten_url(&ts.cfg.upload.url_shortener, &url, &ctx) {
        Ok(s) => {
            copy_text(&s);
            job.info.url = s.clone();
            job.ui.toast(super::Toast { title: t("URL shortened").into(), text: s.clone(), url: s, ..Default::default() });
            finish(&mut job);
        }
        Err(e) => job.fail(&e),
    }
}

/// Downloads a URL to temp and uploads it (ShareX "Upload from URL").
pub fn run_url_upload_job(mut job: JobCtx, url: String) {
    job.status(t("Downloading..."));
    let name = url.rsplit('/').next().unwrap_or("download").split('?').next().unwrap_or("download").to_string();
    let path = crate::paths::temp_dir().join(crate::paths::sanitize_file_name(if name.is_empty() { "download" } else { &name }));
    let res = reqwest::blocking::Client::builder().user_agent("BTShareX/1.0").build().and_then(|c| c.get(&url).send()).and_then(|r| r.error_for_status()).and_then(|r| r.bytes());
    match res {
        Ok(b) => {
            if std::fs::write(&path, &b).is_err() {
                return job.fail(t("Could not write download"));
            }
            run_file_job(job, path, false);
        }
        Err(e) => job.fail(&e.to_string()),
    }
}
