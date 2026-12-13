//! On-demand playback for the capture gallery. Decoding and frame conversion run
//! off the UI thread, with just the most recent image kept for upload to egui.

use crossbeam_channel::{Receiver, Sender};
use egui::{Color32, ColorImage};
use parking_lot::Mutex;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{Interface, BSTR, HSTRING};
use windows::Win32::Foundation::{RECT, S_OK};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8X8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, IWICBitmap, IWICImagingFactory,
    WICBitmapCacheOnLoad,
};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

const TICK: Duration = Duration::from_millis(32);
const LOAD_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Audio {
    #[default]
    None,
    Native { muted: bool },
    ExportOnly,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Playback {
    pub size: [u32; 2],
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub audio: Audio,
}

pub(super) enum Command {
    TogglePlay,
    Pause,
    Seek(f64),
    ToggleMute,
}

#[derive(Default)]
struct Pending {
    playback: Playback,
    frame: Option<ColorImage>,
    error: Option<String>,
}

struct Output {
    pending: Arc<Mutex<Pending>>,
    ctx: Option<egui::Context>,
}

impl Output {
    fn update(&self, playback: Playback, frame: Option<ColorImage>) {
        let changed = {
            let mut pending = self.pending.lock();
            let changed = pending.playback != playback || frame.is_some();
            pending.playback = playback;
            if frame.is_some() {
                pending.frame = frame;
            }
            changed
        };
        if changed {
            self.wake();
        }
    }

    fn error(&self, error: String) {
        self.pending.lock().error = Some(error);
        self.wake();
    }

    fn wake(&self) {
        if let Some(ctx) = &self.ctx {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
    }
}

pub(super) struct VideoPreview {
    commands: Option<Sender<Command>>,
    worker: Option<JoinHandle<()>>,
    pending: Arc<Mutex<Pending>>,
    pub playback: Playback,
    pub texture: Option<egui::TextureHandle>,
    pub error: Option<String>,
    pub scrubbing: Option<f64>,
}

impl VideoPreview {
    pub fn open(path: PathBuf, ctx: &egui::Context) -> Self {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let output = Output { pending: pending.clone(), ctx: Some(ctx.clone()) };
        let (commands, rx) = crossbeam_channel::unbounded();
        let worker = std::thread::Builder::new().name("video-preview".into()).spawn(move || {
            let result = decode(&path, rx, &output);
            if let Err(error) = result {
                crate::config::log::info(&format!("Video preview unavailable: {error}"));
                output.error(error);
            }
        });
        let (worker, error) = match worker {
            Ok(worker) => (Some(worker), None),
            Err(error) => (None, Some(error.to_string())),
        };
        Self { commands: Some(commands), worker, pending, playback: Playback::default(), texture: None, error, scrubbing: None }
    }

    pub fn update(&mut self, ctx: &egui::Context) {
        let (playback, frame, error) = {
            let mut pending = self.pending.lock();
            (pending.playback, pending.frame.take(), pending.error.take())
        };
        self.playback = playback;
        if let Some(frame) = frame {
            if let Some(texture) = &mut self.texture {
                texture.set(frame, egui::TextureOptions::LINEAR);
            } else {
                self.texture = Some(ctx.load_texture("video preview", frame, egui::TextureOptions::LINEAR));
            }
        }
        if error.is_some() {
            self.error = error;
        }
    }

    pub fn send(&self, command: Command) {
        if let Some(sender) = &self.commands {
            let _ = sender.send(command);
        }
    }

    /// Signals the decoder to release the file before an operation such as deletion.
    pub fn stop(mut self) -> Option<JoinHandle<()>> {
        drop(self.commands.take());
        self.worker.take()
    }
}

fn decode(path: &Path, commands: Receiver<Command>, output: &Output) -> Result<(), String> {
    if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("btv")) {
        run_btv(path, commands, output)
    } else {
        run_native(path, commands, output)
    }
}

/// Runs on the gallery worker. A thumbnail has no repaint target or playback clock.
pub(super) fn first_frame(path: &Path) -> Option<image::RgbaImage> {
    let output = Output { pending: Default::default(), ctx: None };
    let (_sender, commands) = crossbeam_channel::bounded(1);
    decode(path, commands, &output).ok()?;
    let frame = output.pending.lock().frame.take()?;
    let [w, h] = frame.size;
    let bytes = frame.pixels.iter().flat_map(|p| p.to_array()).collect();
    image::RgbaImage::from_raw(w as u32, h as u32, bytes)
}

fn preview_size([w, h]: [u32; 2], output: &Output) -> [u32; 2] {
    let (width, height) = if output.ctx.is_some() { (1280.0, 720.0) } else { (112.0, 72.0) };
    let scale = (width / f64::from(w)).min(height / f64::from(h)).min(1.0);
    [(f64::from(w) * scale).round().max(1.0) as u32, (f64::from(h) * scale).round().max(1.0) as u32]
}

fn color_image(bgra: &[u8], [w, h]: [u32; 2], [out_w, out_h]: [u32; 2]) -> ColorImage {
    let size = [out_w as usize, out_h as usize];
    let pixels = if [w, h] == [out_w, out_h] {
        bgra.chunks_exact(4).map(|p| Color32::from_rgb(p[2], p[1], p[0])).collect()
    } else {
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for y in 0..out_h {
            let row = (y * h / out_h * w * 4) as usize;
            for x in 0..out_w {
                let i = row + (x * w / out_w * 4) as usize;
                pixels.push(Color32::from_rgb(bgra[i + 2], bgra[i + 1], bgra[i]));
            }
        }
        pixels
    };
    ColorImage { size, pixels }
}

fn run_btv(path: &Path, commands: Receiver<Command>, output: &Output) -> Result<(), String> {
    let mut reader = crate::codec::btv::Reader::open_with_pixel_limit(path, 4096 * 4096).map_err(|e| e.to_string())?;
    let Some(first) = reader.frames.first() else { return Err("The recording has no video frames.".into()) };
    let start_us = first.ts_us;
    let length_us = reader.duration_us().saturating_sub(start_us);
    let mut playback = Playback {
        size: [reader.header.width, reader.header.height],
        duration: length_us as f64 / 1e6,
        audio: if reader.audio.is_empty() { Audio::None } else { Audio::ExportOnly },
        ..Default::default()
    };
    let preview = preview_size(playback.size, output);
    let mut shown = None;
    let mut clock: Option<(Instant, f64)> = None;
    loop {
        if let Some((began, position)) = clock {
            playback.position = (position + began.elapsed().as_secs_f64()).min(playback.duration);
            if playback.position >= playback.duration {
                clock = None;
            }
        }
        playback.playing = clock.is_some();
        let ts = start_us.saturating_add((playback.position * 1e6).round() as u64);
        let wanted = reader.frame_at_time(ts);
        let frame = if shown != Some(wanted) {
            let bgra = reader.frame(wanted).map_err(|e| e.to_string())?;
            shown = Some(wanted);
            Some(color_image(bgra, playback.size, preview))
        } else {
            None
        };
        let done = output.ctx.is_none() && frame.is_some();
        output.update(playback, frame);
        if done {
            return Ok(());
        }
        let waiting = if clock.is_some() { crossbeam_channel::after(TICK) } else { crossbeam_channel::never() };
        crossbeam_channel::select_biased! {
            recv(commands) -> command => match command {
                Ok(Command::TogglePlay) if clock.is_some() => clock = None,
                Ok(Command::TogglePlay) if length_us > 0 => {
                    if playback.position >= playback.duration {
                        playback.position = 0.0;
                    }
                    clock = Some((Instant::now(), playback.position));
                }
                Ok(Command::Pause) => clock = None,
                Ok(Command::Seek(position)) => {
                    playback.position = position.clamp(0.0, playback.duration);
                    clock = clock.map(|_| (Instant::now(), playback.position));
                }
                Ok(_) => {}
                Err(_) => return Ok(()),
            },
            recv(waiting) -> _ => {}
        }
    }
}

struct MediaSession;

impl MediaSession {
    fn start() -> windows::core::Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(e);
            }
        }
        Ok(Self)
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

#[windows::core::implement(IMFMediaEngineNotify)]
struct MediaEvents(Sender<()>);

impl IMFMediaEngineNotify_Impl for MediaEvents_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> windows::core::Result<()> {
        if matches!(MF_MEDIA_ENGINE_EVENT(event as i32),
            MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA | MF_MEDIA_ENGINE_EVENT_LOADEDDATA |
            MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY | MF_MEDIA_ENGINE_EVENT_CANPLAY |
            MF_MEDIA_ENGINE_EVENT_SEEKED | MF_MEDIA_ENGINE_EVENT_ENDED | MF_MEDIA_ENGINE_EVENT_ERROR)
        {
            let _ = self.0.try_send(());
        }
        Ok(())
    }
}

struct MediaEngine(IMFMediaEngine);

impl MediaEngine {
    fn open(path: &Path, notify: Sender<()>) -> windows::core::Result<Self> {
        unsafe {
            let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 2)?;
            let attrs = attrs.expect("Media Foundation returned attributes on success");
            let events: IMFMediaEngineNotify = MediaEvents(notify).into();
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &events)?;
            attrs.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8X8_UNORM.0 as u32)?;
            let player = Self(factory.CreateInstance(MF_MEDIA_ENGINE_DISABLE_LOCAL_PLUGINS.0 as u32, &attrs)?);
            player.0.SetPreload(MF_MEDIA_ENGINE_PRELOAD_AUTOMATIC)?;
            let stream = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, &HSTRING::from(path.as_os_str()))?;
            let name: Vec<u16> = path.as_os_str().encode_wide().collect();
            player.0.cast::<IMFMediaEngineEx>()?.SetSourceFromByteStream(&stream, &BSTR::from_wide(&name)?)?;
            Ok(player)
        }
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        unsafe { let _ = self.0.Shutdown(); }
    }
}

struct Surface {
    bitmap: IWICBitmap,
    size: [u32; 2],
    pixels: Vec<u8>,
}

impl Surface {
    fn new(size: [u32; 2]) -> windows::core::Result<Self> {
        let [w, h] = size;
        let bitmap = unsafe {
            let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            factory.CreateBitmap(w, h, &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?
        };
        Ok(Self { bitmap, size, pixels: vec![0; (w * h * 4) as usize] })
    }

    fn read(&mut self, player: &IMFMediaEngine) -> windows::core::Result<ColorImage> {
        let [w, h] = self.size;
        let rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let border = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
        unsafe {
            player.TransferVideoFrame(&self.bitmap, None, &rect, Some(&border))?;
            self.bitmap.CopyPixels(std::ptr::null(), w * 4, &mut self.pixels)?;
        }
        Ok(color_image(&self.pixels, self.size, self.size))
    }
}

fn run_native(path: &Path, commands: Receiver<Command>, output: &Output) -> Result<(), String> {
    let native_error = |e: windows::core::Error| format!("Media Foundation: {e}");
    let _session = MediaSession::start().map_err(native_error)?;
    let (notify, events) = crossbeam_channel::bounded(1);
    let engine = MediaEngine::open(path, notify).map_err(native_error)?;
    let player = &engine.0;
    let mut surface: Option<Surface> = None;
    let mut playback = Playback::default();
    let mut waiting_since = Some(Instant::now());
    loop {
        let frame = unsafe {
            if let Ok(error) = player.GetError() {
                if let Err(error) = error.GetExtendedErrorCode() {
                    return Err(native_error(error));
                }
                return Err(format!("Windows could not play this video (media error {}).", error.GetErrorCode()));
            }
            let ready = player.GetReadyState();
            if ready >= MF_MEDIA_ENGINE_READY_HAVE_METADATA.0 as u16 {
                if !player.HasVideo().as_bool() {
                    return Err("This file has no video track.".into());
                }
                let [mut w, mut h] = playback.size;
                player.GetNativeVideoSize(Some(&mut w), Some(&mut h)).map_err(native_error)?;
                playback.size = [w, h];
                let duration = player.GetDuration();
                playback.duration = if duration.is_finite() { duration.max(0.0) } else { 0.0 };
                playback.position = player.GetCurrentTime().max(0.0);
                playback.playing = !player.IsPaused().as_bool() && !player.IsEnded().as_bool();
                playback.audio = if player.HasAudio().as_bool() { Audio::Native { muted: player.GetMuted().as_bool() } } else { Audio::None };
                if w != 0 && h != 0 && ready >= MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16 {
                    let mut pts = 0;
                    // Keep ticking during a paused seek so the engine can complete it.
                    // The generated wrapper maps both S_OK and S_FALSE to Ok.
                    let status = (player.vtable().OnVideoStreamTick)(player.as_raw(), &mut pts);
                    let seek_completed = surface.is_some() && waiting_since.is_some();
                    if !player.IsSeeking().as_bool() && (status == S_OK || seek_completed) {
                        let size = preview_size([w, h], output);
                        if surface.as_ref().is_none_or(|surface| surface.size != size) {
                            surface = Some(Surface::new(size).map_err(native_error)?);
                        }
                        match surface.as_mut().expect("frame surface initialized").read(player) {
                            Ok(image) => {
                                waiting_since = None;
                                Some(image)
                            }
                            Err(error) if status == S_OK => return Err(native_error(error)),
                            Err(_) => None,
                        }
                    } else { None }
                } else { None }
            } else { None }
        };
        let done = output.ctx.is_none() && frame.is_some();
        output.update(playback, frame);
        if done {
            return Ok(());
        }
        if waiting_since.is_some_and(|start| start.elapsed() >= LOAD_TIMEOUT) {
            return Err("Windows did not return a video frame in time.".into());
        }
        let waiting = if playback.playing || waiting_since.is_some() { crossbeam_channel::after(TICK) } else { crossbeam_channel::never() };
        crossbeam_channel::select_biased! {
            recv(commands) -> command => unsafe {
                match command {
                    Ok(Command::TogglePlay) if playback.playing => player.Pause().map_err(native_error)?,
                    Ok(Command::TogglePlay) => {
                        if player.IsEnded().as_bool() {
                            player.SetCurrentTime(0.0).map_err(native_error)?;
                        }
                        player.Play().map_err(native_error)?;
                    }
                    Ok(Command::Pause) => player.Pause().map_err(native_error)?,
                    Ok(Command::Seek(position)) => {
                        player.SetCurrentTime(position.clamp(0.0, playback.duration)).map_err(native_error)?;
                        waiting_since = Some(Instant::now());
                    }
                    Ok(Command::ToggleMute) => player.SetMuted(!player.GetMuted().as_bool()).map_err(native_error)?,
                    Err(_) => return Ok(()),
                }
            },
            recv(events) -> _ => {},
            recv(waiting) -> _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_preview_decodes_and_seeks() {
        let path = std::env::temp_dir().join(format!("preview-{}.mp4", rand::random::<u64>()));
        let mut writer = crate::mfenc::Mp4Writer::create(&path, 320, 240, 30, 2_000_000, None).unwrap();
        for n in 0..60 {
            let frame = if n < 30 { [30, 30, 220, 255] } else { [220, 30, 30, 255] };
            writer.write_video(&frame.repeat(320 * 240), n * 33_333).unwrap();
        }
        writer.finish().unwrap();
        let thumb = first_frame(&path).expect("first frame thumbnail");
        assert_eq!(thumb.dimensions(), (96, 72));
        assert!(thumb.get_pixel(10, 10)[0] > 150);
        let ctx = egui::Context::default();
        let preview = VideoPreview::open(path.clone(), &ctx);
        let wait_for = |blue: bool| {
            let start = Instant::now();
            while start.elapsed() < LOAD_TIMEOUT {
                {
                    let pending = preview.pending.lock();
                    assert!(pending.error.is_none(), "{:?}", pending.error);
                    if let Some(frame) = &pending.frame {
                        let pixel = frame.pixels[100];
                        if if blue { pixel.b() > 150 } else { pixel.r() > 150 } {
                            return true;
                        }
                    }
                }
                std::thread::sleep(TICK);
            }
            false
        };
        assert!(wait_for(false), "missing initial frame");
        preview.send(Command::Seek(1.5));
        assert!(wait_for(true), "missing frame after seek");
        preview.send(Command::Seek(0.0));
        assert!(wait_for(false), "missing frame after rewind");
        preview.send(Command::TogglePlay);
        assert!(wait_for(true), "playback did not advance");
        preview.stop().unwrap().join().unwrap();
        std::fs::remove_file(path).unwrap();
    }
}
