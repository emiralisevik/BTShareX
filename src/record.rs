//! Screen recorder.
//!
//! Outputs:
//! * BTV  - built-in lossless codec, no external tools, crash-safe, variable frame rate.
//! * MP4 / WebM / MKV - frames captured by BTShareX (DXGI/GDI) are piped into FFmpeg,
//!   or FFmpeg captures by itself (ddagrab GPU path / gdigrab). Hardware encoders
//!   (NVENC/AMF/QSV) keep CPU usage low on weak machines.
//! * GIF  - recorded losslessly to a temporary BTV first, then encoded with the built-in
//!   frame-differencing GIF encoder (high quality palettes, small files).
//! Audio (system loopback / microphone) is captured with WASAPI to WAV and muxed at the end.
//! Instant replay keeps the last N seconds compressed in RAM and saves them on demand.

use crate::capture::Grabber;
use crate::codec::btv;
use crate::config::{log, CaptureSource, RecordOutput, RecordSettings, VideoCodec};
use crate::platform::{self, Rect, CREATE_NO_WINDOW};
use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender, TrySendError};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct RecControl {
    pub stop: AtomicBool,
    pub pause: AtomicBool,
    pub abort: AtomicBool,
    pub elapsed_ms: AtomicU64,
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    pub bytes: AtomicU64,
    pub finished: AtomicBool,
    /// 0..1000 while post-processing (encoding GIF / muxing)
    pub post_progress: AtomicU64,
    pub status: Mutex<String>,
}

impl RecControl {
    fn set_status(&self, s: impl Into<String>) {
        *self.status.lock() = s.into();
    }
}

#[derive(Clone)]
pub struct RecordRequest {
    pub region: Rect,
    pub output: RecordOutput,
    pub settings: RecordSettings,
    pub out_path: PathBuf,
    pub ffmpeg: Option<PathBuf>,
}

pub fn output_ext(out: RecordOutput, codec: VideoCodec) -> &'static str {
    match out {
        RecordOutput::Mp4 => "mp4",
        RecordOutput::FfmpegMp4 if codec == VideoCodec::Ffv1 => "mkv",
        RecordOutput::FfmpegMp4 => "mp4",
        RecordOutput::WebM => "webm",
        RecordOutput::Mkv => "mkv",
        RecordOutput::Btv => "btv",
        RecordOutput::Gif => "gif",
    }
}

fn hidden(cmd: &mut Command) -> &mut Command {
    cmd.creation_flags(CREATE_NO_WINDOW)
}

/// FFmpeg encoder arguments for a codec at a quality level (CRF-like, lower = better).
pub fn codec_args(codec: VideoCodec, q: u32, preset: &str, webm: bool) -> Vec<String> {
    use VideoCodec::*;
    let codec = if webm && !matches!(codec, Vp8 | Vp9 | Av1) { Vp9 } else { codec };
    let q = q.to_string();
    let preset = if preset.is_empty() { "veryfast" } else { preset };
    let v: Vec<&str> = match codec {
        X264 => vec!["-c:v", "libx264", "-preset", preset, "-crf", &q, "-pix_fmt", "yuv420p", "-tune", "zerolatency"],
        X265 => vec!["-c:v", "libx265", "-preset", preset, "-crf", &q, "-pix_fmt", "yuv420p"],
        Vp8 => vec!["-c:v", "libvpx", "-deadline", "realtime", "-cpu-used", "8", "-crf", &q, "-b:v", "8M", "-pix_fmt", "yuv420p"],
        Vp9 => vec!["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-row-mt", "1", "-crf", &q, "-b:v", "0", "-pix_fmt", "yuv420p"],
        Av1 => vec!["-c:v", "libsvtav1", "-preset", "10", "-crf", &q, "-pix_fmt", "yuv420p"],
        H264Nvenc => vec!["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &q, "-pix_fmt", "yuv420p"],
        HevcNvenc => vec!["-c:v", "hevc_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &q, "-pix_fmt", "yuv420p"],
        Av1Nvenc => vec!["-c:v", "av1_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", &q, "-pix_fmt", "yuv420p"],
        H264Amf => vec!["-c:v", "h264_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-pix_fmt", "yuv420p"],
        HevcAmf => vec!["-c:v", "hevc_amf", "-quality", "speed", "-rc", "cqp", "-qp_i", &q, "-qp_p", &q, "-pix_fmt", "yuv420p"],
        H264Qsv => vec!["-c:v", "h264_qsv", "-preset", "veryfast", "-global_quality", &q, "-pix_fmt", "nv12"],
        HevcQsv => vec!["-c:v", "hevc_qsv", "-preset", "veryfast", "-global_quality", &q, "-pix_fmt", "nv12"],
        X264Lossless => vec!["-c:v", "libx264rgb", "-preset", "ultrafast", "-qp", "0"],
        Ffv1 => vec!["-c:v", "ffv1", "-level", "3", "-slices", "8", "-pix_fmt", "bgr0"],
    };
    let mut out: Vec<String> = v.into_iter().map(String::from).collect();
    if !webm {
        out.extend(["-movflags".to_string(), "+faststart".to_string()]);
    }
    out
}

fn audio_codec_args(webm: bool, kbps: u32) -> Vec<String> {
    if webm {
        vec!["-c:a".into(), "libopus".into(), "-b:a".into(), format!("{kbps}k")]
    } else {
        vec!["-c:a".into(), "aac".into(), "-b:a".into(), format!("{kbps}k")]
    }
}

// ------------------------------------------------------------------ audio recording thread

struct AudioRecording {
    stop: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<Vec<(PathBuf, u32, u16)>>,
}

fn start_audio(s: &RecordSettings, tag: &str) -> Option<AudioRecording> {
    if !s.record_system_audio && !s.record_microphone {
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let st = stop.clone();
    let (sys, mic, mic_name, tag) = (s.record_system_audio, s.record_microphone, s.microphone_device.clone(), tag.to_string());
    let handle = std::thread::spawn(move || {
        let mut caps = Vec::new();
        if sys {
            match crate::audio::start_loopback() {
                Ok(c) => caps.push(c),
                Err(e) => log::warn(&format!("System audio unavailable: {e}")),
            }
        }
        if mic {
            match crate::audio::start_mic(&mic_name) {
                Ok(c) => caps.push(c),
                Err(e) => log::warn(&format!("Microphone unavailable: {e}")),
            }
        }
        let mut writers = Vec::new();
        for (i, c) in caps.iter().enumerate() {
            let p = crate::paths::temp_dir().join(format!("{tag}-audio{i}.wav"));
            if let Ok(w) = crate::audio::WavWriter::create(&p, c.rate, c.channels) {
                writers.push(Some((w, p, c.rate, c.channels)));
            }
        }
        while !st.load(Ordering::Relaxed) {
            for (c, w) in caps.iter().zip(writers.iter_mut()) {
                while let Ok(buf) = c.rx.try_recv() {
                    if let Some((w, ..)) = w {
                        let _ = w.write(&buf);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let mut out = Vec::new();
        for (c, w) in caps.iter().zip(writers.into_iter()) {
            if let Some((mut w, p, r, ch)) = w {
                while let Ok(buf) = c.rx.try_recv() {
                    let _ = w.write(&buf);
                }
                if w.finish().is_ok() {
                    out.push((p, r, ch));
                }
            }
        }
        out
    });
    Some(AudioRecording { stop, handle })
}

fn finish_audio(a: Option<AudioRecording>) -> Vec<(PathBuf, u32, u16)> {
    match a {
        Some(a) => {
            a.stop.store(true, Ordering::Relaxed);
            a.handle.join().unwrap_or_default()
        }
        None => vec![],
    }
}

fn read_wav(p: &Path) -> Option<Vec<i16>> {
    let d = std::fs::read(p).ok()?;
    if d.len() < 44 {
        return None;
    }
    Some(d[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect())
}

// ------------------------------------------------------------------ capture loop

fn timer_begin() {
    unsafe {
        windows::Win32::Media::timeBeginPeriod(1);
    }
}

fn timer_end() {
    unsafe {
        windows::Win32::Media::timeEndPeriod(1);
    }
}

fn active_click(r: Rect) -> Option<(i32, i32, [u8; 3])> {
    let left = platform::key_down(0x01);
    if !left && !platform::key_down(0x02) {
        return None;
    }
    let (cx, cy) = platform::cursor_pos();
    let ring = Rect::new(cx - 21, cy - 21, 43, 43);
    let color = if left { [0, 200, 255] } else { [255, 120, 0] };
    (!r.intersect(&ring).is_empty()).then_some((cx - r.x, cy - r.y, color))
}

fn draw_click(buf: &mut [u8], r: Rect, (cx, cy, color): (i32, i32, [u8; 3])) {
    for dy in -21..=21 {
        for dx in -21..=21 {
            if !(16 * 16..=21 * 21).contains(&(dx * dx + dy * dy)) {
                continue;
            }
            let (x, y) = (cx + dx, cy + dy);
            if x < 0 || y < 0 || x >= r.w || y >= r.h {
                continue;
            }
            let i = ((y * r.w + x) * 4) as usize;
            for k in 0..3 {
                buf[i + k] = ((buf[i + k] as u32 + color[k] as u32 * 3) / 4) as u8;
            }
        }
    }
}

enum FrameDelivery {
    Accepted,
    Dropped,
    Closed,
}

struct CapturedFrame {
    pixels: Vec<u8>,
    revision: u64,
    recycle: Sender<Vec<u8>>,
}

impl Drop for CapturedFrame {
    fn drop(&mut self) {
        let _ = self.recycle.try_send(std::mem::take(&mut self.pixels));
    }
}

fn frame_queue(r: Rect, max_frames: usize) -> (
    Receiver<(Arc<CapturedFrame>, u64)>,
    impl FnMut(&[u8], u64, bool) -> FrameDelivery,
) {
    const QUEUE_BYTES: usize = 64 * 1024 * 1024;
    let frame_bytes = r.area().saturating_mul(4).max(1) as usize;
    // Keep room for brief encoder stalls without queuing hundreds of MiB at 4K.
    let (tx, rx) = bounded(max_frames.min((QUEUE_BYTES / frame_bytes).max(4)));
    let (recycle, recycled) = bounded::<Vec<u8>>(2);
    let mut latest: Option<Arc<CapturedFrame>> = None;
    let mut needs_pixels = true;
    let mut revision = 0;
    let send = move |pixels: &[u8], ts, changed| {
        needs_pixels |= changed;
        if tx.is_full() {
            return FrameDelivery::Dropped;
        }
        if needs_pixels {
            let mut buffer = recycled.try_recv().unwrap_or_default();
            buffer.clear();
            buffer.extend_from_slice(pixels);
            revision += 1;
            latest = Some(Arc::new(CapturedFrame { pixels: buffer, revision, recycle: recycle.clone() }));
            needs_pixels = false;
        }
        let frame = latest.as_ref().expect("first frame initializes the queue");
        match tx.try_send((Arc::clone(frame), ts)) {
            Ok(()) => FrameDelivery::Accepted,
            Err(TrySendError::Full(_)) => FrameDelivery::Dropped,
            Err(TrySendError::Disconnected(_)) => FrameDelivery::Closed,
        }
    };
    (rx, send)
}

/// Runs the frame clock with BGRA pixels, timestamps, and a change flag.
fn capture_loop(req: &RecordRequest, fps: u32, ctl: &RecControl, mut sink: impl FnMut(&[u8], u64, bool) -> FrameDelivery) -> Result<(), String> {
    let r = req.region;
    let s = &req.settings;
    let mut grab = Grabber::new(r, s.source != CaptureSource::Gdi, s.source == CaptureSource::Gdi)?;
    log::info(&format!("Recording {}x{} @ {} fps using {}", r.w, r.h, fps, grab.name()));
    let mut click_pixels = Vec::new();
    let mut last_click = None;
    let mut last_capture_error = None;
    let frame = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    let start = Instant::now();
    let mut paused_total = Duration::ZERO;
    let mut next = start;
    let limit = if s.duration_limit_s > 0.0 { Some(Duration::from_secs_f32(s.duration_limit_s)) } else { None };
    timer_begin();
    let result = (|| {
        loop {
            if ctl.stop.load(Ordering::Relaxed) || ctl.abort.load(Ordering::Relaxed) {
                break;
            }
            if ctl.pause.load(Ordering::Relaxed) {
                let p0 = Instant::now();
                while ctl.pause.load(Ordering::Relaxed) && !ctl.stop.load(Ordering::Relaxed) && !ctl.abort.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(30));
                }
                paused_total += p0.elapsed();
                next = Instant::now();
                continue;
            }
            let now = Instant::now();
            if now < next {
                std::thread::sleep(next - now);
            }
            next += frame;
            // fell far behind (slow PC): skip ahead instead of bursting
            if Instant::now() > next + frame * 4 {
                let skipped = ((Instant::now() - next).as_secs_f64() / frame.as_secs_f64()) as u64;
                ctl.dropped.fetch_add(skipped, Ordering::Relaxed);
                next = Instant::now() + frame;
            }
            let elapsed = start.elapsed().saturating_sub(paused_total);
            if let Some(l) = limit {
                if elapsed >= l {
                    break;
                }
            }
            let changed = match grab.grab(s.show_cursor, 0) {
                Ok(changed) => {
                    last_capture_error = None;
                    changed
                }
                Err(e) => {
                    if last_capture_error.as_ref() != Some(&e) {
                        log::warn(&e);
                        last_capture_error = Some(e);
                    }
                    false
                }
            };
            let click = if s.show_click_effects { active_click(r) } else { None };
            let changed = changed || click != last_click;
            last_click = click;
            let mut pixels = grab.frame();
            if let Some(click) = click {
                if changed {
                    click_pixels.clear();
                    click_pixels.extend_from_slice(pixels);
                    draw_click(&mut click_pixels, r, click);
                }
                pixels = &click_pixels;
            }
            ctl.elapsed_ms.store(elapsed.as_millis() as u64, Ordering::Relaxed);
            match sink(pixels, elapsed.as_micros() as u64, changed) {
                FrameDelivery::Accepted => { ctl.frames.fetch_add(1, Ordering::Relaxed); }
                FrameDelivery::Dropped => { ctl.dropped.fetch_add(1, Ordering::Relaxed); }
                FrameDelivery::Closed => break,
            }
        }
        Ok(())
    })();
    timer_end();
    result
}


// ------------------------------------------------------------------ built-in MP4 (Media Foundation)

fn record_mp4_native(req: &RecordRequest, out: &Path, ctl: &Arc<RecControl>) -> Result<(), String> {
    let r = req.region;
    let s = req.settings.clone();
    let fps = s.fps.clamp(5, 120);
    let (w, h) = (r.w as u32, r.h as u32);
    let bitrate = crate::mfenc::bitrate_for(w, h, fps, s.quality_preset);
    let (rx, send) = frame_queue(r, fps.clamp(4, 30) as usize);
    let out_p = out.to_path_buf();
    let c2 = ctl.clone();
    let enc = std::thread::Builder::new()
        .name("mp4-encoder".into())
        .spawn(move || -> Result<(), String> {
            // audio devices are opened on this thread (WASAPI streams are thread-bound)
            let mut caps = Vec::new();
            if s.record_system_audio {
                match crate::audio::start_loopback() {
                    Ok(c) => caps.push(c),
                    Err(e) => log::warn(&format!("System audio unavailable: {e}")),
                }
            }
            if s.record_microphone {
                match crate::audio::start_mic(&s.microphone_device) {
                    Ok(c) => caps.push(c),
                    Err(e) => log::warn(&format!("Microphone unavailable: {e}")),
                }
            }
            let afmt = caps.first().map(|c| (if c.rate == 44100 { 44100 } else { 48000 }, caps.iter().map(|c| c.channels).max().unwrap_or(2).min(2), s.audio_bitrate_kbps));
            let mut wr = crate::mfenc::Mp4Writer::create(&out_p, w, h, fps, bitrate, afmt)?;
            let mut mixer = wr.audio_format().map(|(rate, ch)| crate::mfenc::AudioMixer::new(rate, ch, &caps.iter().map(|c| (c.rate, c.channels)).collect::<Vec<_>>()));
            loop {
                let frame = if caps.is_empty() {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                } else {
                    rx.recv_timeout(Duration::from_millis(20))
                };
                match frame {
                    Ok((frame, ts)) => wr.write_video(&frame.pixels, ts)?,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let paused = c2.pause.load(Ordering::Relaxed);
                for (i, c) in caps.iter().enumerate() {
                    while let Ok(buf) = c.rx.try_recv() {
                        if let (false, Some(m)) = (paused, mixer.as_mut()) {
                            m.push(i, &buf);
                        }
                    }
                }
                if let Some(m) = mixer.as_mut() {
                    let ts = m.written_frames * 1_000_000 / m.rate as u64;
                    let pcm = m.pull(c2.elapsed_ms.load(Ordering::Relaxed) * 1000);
                    if !pcm.is_empty() {
                        wr.write_audio(&pcm, ts)?;
                    }
                }
            }
            drop(caps);
            wr.finish()
        })
        .map_err(|e| e.to_string())?;
    let res = capture_loop(req, fps, ctl, send);
    let r2 = enc.join().map_err(|_| "encoder thread panicked".to_string())?;
    res?;
    r2
}

/// Converts a BTV recording (incl. audio) to MP4 with the built-in encoder.
pub fn export_btv_to_mp4(btv_path: &Path, out: &Path, s: &RecordSettings, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut rd = btv::Reader::open(btv_path).map_err(|e| e.to_string())?;
    let (w, h) = (rd.header.width & !1, rd.header.height & !1);
    let full_w = rd.header.width as usize;
    let full_h = rd.header.height;
    let fps = if rd.header.fps_hint > 0.0 { rd.header.fps_hint.round() as u32 } else { s.fps };
    let audio = rd.read_audio().map_err(|e| e.to_string())?;
    let tracks: Vec<(u32, u16)> = rd.audio.iter().map(|a| (a.sample_rate, a.channels as u16)).collect();
    let afmt = tracks.first().map(|t| (if t.0 == 44100 { 44100 } else { 48000 }, tracks.iter().map(|t| t.1).max().unwrap_or(2).min(2), s.audio_bitrate_kbps));
    let mut wr = crate::mfenc::Mp4Writer::create(out, w, h, fps, crate::mfenc::bitrate_for(w, h, fps, s.quality_preset.max(1)), afmt)?;
    if let Some((rate, ch)) = wr.audio_format() {
        let mut m = crate::mfenc::AudioMixer::new(rate, ch, &tracks);
        for (i, (_, pcm)) in audio.iter().enumerate() {
            m.push(i, pcm);
        }
        let total = audio.iter().zip(&tracks).map(|((_, p), t)| p.len() as u64 * 1_000_000 / (t.0 as u64 * t.1.max(1) as u64)).max().unwrap_or(0);
        let pcm = m.pull(total + 400_000);
        for (k, chunk) in pcm.chunks((rate as usize * ch as usize).max(1)).enumerate() {
            wr.write_audio(chunk, k as u64 * 1_000_000)?;
        }
    }
    let n = rd.frames.len();
    for i in 0..n {
        let ts = rd.frames[i].ts_us;
        let f = rd.frame(i).map_err(|e| e.to_string())?;
        if w as usize == full_w && h == full_h {
            wr.write_video(f, ts)?;
        } else {
            let mut crop = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h as usize {
                crop.extend_from_slice(&f[y * full_w * 4..y * full_w * 4 + w as usize * 4]);
            }
            wr.write_video(&crop, ts)?;
        }
        progress(i as f32 / n.max(1) as f32);
    }
    wr.finish()
}

// ------------------------------------------------------------------ BTV recording

fn record_btv(req: &RecordRequest, fps: u32, out: &Path, ctl: &RecControl, audio_tag: &str) -> Result<(), String> {
    let r = req.region;
    let audio = start_audio(&req.settings, audio_tag);
    let (rx, send) = frame_queue(r, fps.clamp(4, 30) as usize);
    let out_p = out.to_path_buf();
    let (w, h) = (r.w as u32, r.h as u32);
    let enc = std::thread::spawn(move || -> Result<btv::Writer, String> {
        let mut wr = btv::Writer::create(&out_p, btv::Header { width: w, height: h, fps_hint: fps as f32 }, &[]).map_err(|e| e.to_string())?;
        let mut last_revision = 0;
        for (frame, ts) in rx {
            wr.write_captured_frame(&frame.pixels, ts, frame.revision != last_revision).map_err(|e| e.to_string())?;
            last_revision = frame.revision;
        }
        Ok(wr)
    });
    let res = capture_loop(req, fps, ctl, send);
    let wavs = finish_audio(audio);
    let wr = enc.join().map_err(|_| "encoder thread panicked".to_string())??;
    res?;
    // BTV headers declare audio tracks up front, so re-wrap when audio exists
    let wr_bytes = wr.bytes_written;
    ctl.bytes.store(wr_bytes, Ordering::Relaxed);
    wr.finish().map_err(|e| e.to_string())?;
    if !wavs.is_empty() {
        add_audio_to_btv(out, &wavs)?;
    }
    for (p, ..) in wavs {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Rewrites a BTV file adding audio tracks (header must list tracks).
fn add_audio_to_btv(path: &Path, wavs: &[(PathBuf, u32, u16)]) -> Result<(), String> {
    let tmp = path.with_extension("btv.tmp");
    let mut rd = btv::Reader::open(path).map_err(|e| e.to_string())?;
    let tracks: Vec<btv::AudioTrack> = wavs.iter().map(|(_, r, c)| btv::AudioTrack { sample_rate: *r, channels: *c as u8 }).collect();
    let mut wr = btv::Writer::create(&tmp, rd.header, &tracks).map_err(|e| e.to_string())?;
    let n = rd.frames.len();
    for i in 0..n {
        let ts = rd.frames[i].ts_us;
        let f = rd.frame(i).map_err(|e| e.to_string())?.to_vec();
        wr.write_frame(&f, ts).map_err(|e| e.to_string())?;
    }
    for (ti, (p, rate, ch)) in wavs.iter().enumerate() {
        if let Some(pcm) = read_wav(p) {
            let chunk = (*rate as usize) * (*ch as usize);
            for (k, c) in pcm.chunks(chunk.max(1)).enumerate() {
                wr.write_audio(ti as u8, k as u64 * 1_000_000, c, *ch as usize).map_err(|e| e.to_string())?;
            }
        }
    }
    wr.finish().map_err(|e| e.to_string())?;
    drop(rd);
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ FFmpeg recording

fn ffmpeg_pipe_cmd(ff: &Path, w: i32, h: i32, fps: u32, s: &RecordSettings, out: &Path, webm: bool) -> Command {
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-thread_queue_size", "512", "-use_wallclock_as_timestamps", "1", "-f", "rawvideo", "-pix_fmt", "bgra"])
        .args(["-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
        .args(codec_args(s.codec, s.quality, &s.preset, webm))
        .args(["-fps_mode", "cfr", "-r", &fps.to_string()]);
    for a in s.extra_ffmpeg_args.split_whitespace() {
        c.arg(a);
    }
    c.arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    hidden(&mut c);
    c
}

fn dxgi_output_index(r: Rect) -> Option<(u32, Rect)> {
    use windows::Win32::Graphics::Dxgi::*;
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let adapter = factory.EnumAdapters1(0).ok()?;
        let mut i = 0;
        while let Ok(o) = adapter.EnumOutputs(i) {
            if let Ok(d) = o.GetDesc() {
                let or = Rect::from_ltrb(d.DesktopCoordinates.left, d.DesktopCoordinates.top, d.DesktopCoordinates.right, d.DesktopCoordinates.bottom);
                if r.intersect(&or) == r {
                    return Some((i, or));
                }
            }
            i += 1;
        }
    }
    None
}

fn wait_ffmpeg(mut child: Child, what: &str) -> Result<(), String> {
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    let st = child.wait().map_err(|e| e.to_string())?;
    if st.success() {
        Ok(())
    } else {
        Err(format!("FFmpeg {what} failed: {}", err.lines().rev().take(4).collect::<Vec<_>>().join(" | ")))
    }
}

fn record_ffmpeg(req: &RecordRequest, ff: &Path, out: &Path, ctl: &RecControl) -> Result<(), String> {
    let s = &req.settings;
    let r = req.region;
    let webm = req.output == RecordOutput::WebM;
    let tag = format!("rec-{}", std::process::id());
    let video_tmp = crate::paths::temp_dir().join(format!("{tag}-video.{}", out.extension().and_then(|e| e.to_str()).unwrap_or("mp4")));
    let audio = start_audio(s, &tag);
    match s.source {
        CaptureSource::FfmpegDdagrab | CaptureSource::FfmpegGdigrab => {
            let mut c = Command::new(ff);
            c.args(["-hide_banner", "-loglevel", "error", "-y"]);
            let dd = if s.source == CaptureSource::FfmpegDdagrab { dxgi_output_index(r) } else { None };
            if let Some((idx, or)) = dd {
                let f = format!(
                    "ddagrab=output_idx={idx}:framerate={}:offset_x={}:offset_y={}:video_size={}x{}:draw_mouse={},hwdownload,format=bgra",
                    s.fps,
                    r.x - or.x,
                    r.y - or.y,
                    r.w,
                    r.h,
                    s.show_cursor as u8
                );
                c.args(["-f", "lavfi", "-i", &f]);
            } else {
                c.args(["-f", "gdigrab", "-thread_queue_size", "1024", "-rtbufsize", "256M", "-framerate", &s.fps.to_string()])
                    .args(["-offset_x", &r.x.to_string(), "-offset_y", &r.y.to_string(), "-video_size", &format!("{}x{}", r.w, r.h)])
                    .args(["-draw_mouse", if s.show_cursor { "1" } else { "0" }, "-i", "desktop"]);
            }
            c.args(codec_args(s.codec, s.quality, &s.preset, webm));
            if s.duration_limit_s > 0.0 {
                c.args(["-t", &s.duration_limit_s.to_string()]);
            }
            c.arg(&video_tmp).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
            hidden(&mut c);
            let mut child = c.spawn().map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
            let start = Instant::now();
            loop {
                if ctl.stop.load(Ordering::Relaxed) || ctl.abort.load(Ordering::Relaxed) {
                    if let Some(mut i) = child.stdin.take() {
                        let _ = i.write_all(b"q");
                    }
                    break;
                }
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                ctl.elapsed_ms.store(start.elapsed().as_millis() as u64, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(100));
            }
            wait_ffmpeg(child, "recording")?;
        }
        _ => {
            let mut child = ffmpeg_pipe_cmd(ff, r.w, r.h, s.fps, s, &video_tmp, webm).spawn().map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
            let mut stdin = child.stdin.take().ok_or("no ffmpeg stdin")?;
            let (rx, send) = frame_queue(r, 6);
            let writer = std::thread::spawn(move || {
                for (frame, _) in rx {
                    if stdin.write_all(&frame.pixels).is_err() {
                        return false;
                    }
                }
                stdin.flush().is_ok()
            });
            let res = capture_loop(req, s.fps, ctl, send);
            let _ = writer.join();
            let w = wait_ffmpeg(child, "encoding");
            res?;
            w?;
        }
    }
    let wavs = finish_audio(audio);
    if ctl.abort.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&video_tmp);
        for (p, ..) in wavs {
            let _ = std::fs::remove_file(p);
        }
        return Ok(());
    }
    if wavs.is_empty() {
        move_file(&video_tmp, out)?;
    } else {
        ctl.set_status("Adding audio...");
        let r = mux_audio(ff, &video_tmp, &wavs.iter().map(|w| w.0.clone()).collect::<Vec<_>>(), out, webm, s.audio_bitrate_kbps);
        for (p, ..) in &wavs {
            let _ = std::fs::remove_file(p);
        }
        match r {
            Ok(()) => {
                let _ = std::fs::remove_file(&video_tmp);
            }
            Err(e) => {
                log::warn(&e);
                move_file(&video_tmp, out)?;
            }
        }
    }
    Ok(())
}

fn move_file(a: &Path, b: &Path) -> Result<(), String> {
    if std::fs::rename(a, b).is_err() {
        std::fs::copy(a, b).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(a);
    }
    Ok(())
}

fn mux_audio(ff: &Path, video: &Path, wavs: &[PathBuf], out: &Path, webm: bool, kbps: u32) -> Result<(), String> {
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(video);
    for w in wavs {
        c.arg("-i").arg(w);
    }
    if wavs.len() > 1 {
        let inputs: String = (1..=wavs.len()).map(|i| format!("[{i}:a]")).collect();
        c.args(["-filter_complex", &format!("{inputs}amix=inputs={}:duration=longest:normalize=0[a]", wavs.len()), "-map", "0:v", "-map", "[a]"]);
    } else {
        c.args(["-map", "0:v", "-map", "1:a"]);
    }
    c.args(["-c:v", "copy"]).args(audio_codec_args(webm, kbps)).arg(out).stderr(Stdio::piped()).stdout(Stdio::null());
    hidden(&mut c);
    wait_ffmpeg(c.spawn().map_err(|e| e.to_string())?, "audio mux")
}

// ------------------------------------------------------------------ exports

/// Converts a BTV recording to an animated GIF with the built-in encoder.
pub fn export_btv_to_gif(btv_path: &Path, out: &Path, s: &RecordSettings, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut rd = btv::Reader::open(btv_path).map_err(|e| e.to_string())?;
    let (w, h) = (rd.header.width, rd.header.height);
    let (ow, oh) = if s.gif_max_width > 0 && w > s.gif_max_width { (s.gif_max_width, (h as u64 * s.gif_max_width as u64 / w as u64).max(1) as u32) } else { (w, h) };
    let mut gw = crate::codec::gifenc::GifWriter::create(out, ow, oh, s.gif_quality, s.gif_dither)?;
    let n = rd.frames.len();
    let mut carry_us = 0u64;
    for i in 0..n {
        let ts = rd.frames[i].ts_us;
        let next = rd.frames.get(i + 1).map(|f| f.ts_us).unwrap_or(ts + 1_000_000 / s.gif_fps.max(1) as u64);
        let mut dur_us = next.saturating_sub(ts) + carry_us;
        let cs = (dur_us / 10_000) as u16;
        if cs < 2 && i + 1 < n {
            carry_us = dur_us; // GIF delays below 2cs are clamped by browsers; merge
            continue;
        }
        dur_us -= cs as u64 * 10_000;
        carry_us = dur_us;
        let bgra = rd.frame(i).map_err(|e| e.to_string())?;
        let mut rgba: Vec<u8> = bgra.to_vec();
        for p in rgba.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        let rgba = if (ow, oh) != (w, h) {
            let img = image::RgbaImage::from_raw(w, h, rgba).ok_or("bad frame")?;
            image::imageops::resize(&img, ow, oh, image::imageops::FilterType::Triangle).into_raw()
        } else {
            rgba
        };
        gw.add_frame(&rgba, cs.max(2))?;
        progress(i as f32 / n.max(1) as f32);
    }
    Ok(())
}

/// Converts a BTV recording (with its audio) to MP4/WebM/MKV through FFmpeg.
pub fn export_btv_to_video(btv_path: &Path, out: &Path, ff: &Path, s: &RecordSettings, progress: &dyn Fn(f32)) -> Result<(), String> {
    let mut rd = btv::Reader::open(btv_path).map_err(|e| e.to_string())?;
    let (w, h) = (rd.header.width as i32 & !1, rd.header.height as i32 & !1);
    let fps = if rd.header.fps_hint > 0.0 { rd.header.fps_hint.round() as u32 } else { s.fps };
    let webm = out.extension().map(|e| e.eq_ignore_ascii_case("webm")).unwrap_or(false);
    let tag = format!("exp-{}", rand::random::<u32>());
    let audio = rd.read_audio().map_err(|e| e.to_string())?;
    let mut wavs = Vec::new();
    for (i, (_, pcm)) in audio.iter().enumerate() {
        if pcm.is_empty() {
            continue;
        }
        let p = crate::paths::temp_dir().join(format!("{tag}-a{i}.wav"));
        let t = rd.audio[i];
        let mut ww = crate::audio::WavWriter::create(&p, t.sample_rate, t.channels as u16).map_err(|e| e.to_string())?;
        ww.write(pcm).map_err(|e| e.to_string())?;
        ww.finish().map_err(|e| e.to_string())?;
        wavs.push(p);
    }
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "bgra", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"]);
    for wv in &wavs {
        c.arg("-i").arg(wv);
    }
    if wavs.len() > 1 {
        let inputs: String = (1..=wavs.len()).map(|i| format!("[{i}:a]")).collect();
        c.args(["-filter_complex", &format!("{inputs}amix=inputs={}:duration=longest:normalize=0[a]", wavs.len()), "-map", "0:v", "-map", "[a]"]);
    }
    c.args(codec_args(s.codec, s.quality, &s.preset, webm));
    if !wavs.is_empty() {
        c.args(audio_codec_args(webm, s.audio_bitrate_kbps));
    }
    c.arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    hidden(&mut c);
    let mut child = c.spawn().map_err(|e| format!("Cannot start FFmpeg: {e}"))?;
    let mut stdin = std::io::BufWriter::with_capacity(1 << 22, child.stdin.take().ok_or("no stdin")?);
    let dur = rd.duration_us();
    let step = 1_000_000 / fps.max(1) as u64;
    let full_w = rd.header.width as usize;
    let full_h = rd.header.height;
    let mut t = 0u64;
    let mut ok = true;
    while t <= dur {
        let i = rd.frame_at_time(t);
        let f = rd.frame(i).map_err(|e| e.to_string())?;
        let res = if w as usize == full_w && h as u32 == full_h {
            stdin.write_all(f)
        } else {
            (0..h as usize).try_for_each(|y| stdin.write_all(&f[y * full_w * 4..y * full_w * 4 + w as usize * 4]))
        };
        if res.is_err() {
            ok = false;
            break;
        }
        progress(t as f32 / dur.max(1) as f32);
        t += step;
    }
    let _ = stdin.flush();
    drop(stdin);
    let r = wait_ffmpeg(child, "export");
    for wv in wavs {
        let _ = std::fs::remove_file(wv);
    }
    if !ok && r.is_ok() {
        return Err("FFmpeg closed the pipe early".into());
    }
    r
}

// ------------------------------------------------------------------ entry point

/// Records according to `req`. Blocks until finished; returns the output file (None if aborted).
pub fn run(req: RecordRequest, ctl: Arc<RecControl>) -> Result<Option<PathBuf>, String> {
    let mut req = req;
    if req.settings.fix_even_size || req.output != RecordOutput::Btv {
        req.region.w &= !1;
        req.region.h &= !1;
    }
    if req.region.w < 2 || req.region.h < 2 {
        return Err("Recording area is too small".into());
    }
    ctl.set_status("Recording");
    let out = req.out_path.clone();
    let res = match req.output {
        RecordOutput::Mp4 => record_mp4_native(&req, &out, &ctl),
        RecordOutput::Btv => record_btv(&req, req.settings.fps, &out, &ctl, &format!("btv-{}", std::process::id())),
        RecordOutput::Gif => {
            let tmp = crate::paths::temp_dir().join(format!("gif-{}.btv", rand::random::<u32>()));
            let mut r2 = req.clone();
            r2.settings.record_system_audio = false;
            r2.settings.record_microphone = false;
            let r = record_btv(&r2, req.settings.gif_fps, &tmp, &ctl, "gif");
            let r = r.and_then(|_| {
                if ctl.abort.load(Ordering::Relaxed) {
                    return Ok(());
                }
                ctl.set_status("Encoding GIF...");
                export_btv_to_gif(&tmp, &out, &req.settings, &|p| ctl.post_progress.store((p * 1000.0) as u64, Ordering::Relaxed))
            });
            let _ = std::fs::remove_file(&tmp);
            r
        }
        _ => {
            let ff = req.ffmpeg.clone().ok_or("FFmpeg not found. Download it in Settings > Recording, or use the built-in MP4 format which needs nothing extra.")?;
            record_ffmpeg(&req, &ff, &out, &ctl)
        }
    };
    ctl.finished.store(true, Ordering::Relaxed);
    if let Err(e) = res {
        ctl.set_status(format!("Error: {e}"));
        let _ = std::fs::remove_file(&out);
        return Err(e);
    }
    if ctl.abort.load(Ordering::Relaxed) {
        let _ = std::fs::remove_file(&out);
        return Ok(None);
    }
    // optional: also make an MP4 copy of a lossless BTV recording for sharing
    if req.output == RecordOutput::Btv && req.settings.convert_btv_to_mp4 {
        ctl.set_status("Converting to MP4...");
        let mp4 = out.with_extension("mp4");
        if export_btv_to_mp4(&out, &mp4, &req.settings, &|p| ctl.post_progress.store((p * 1000.0) as u64, Ordering::Relaxed)).is_ok() {
            return Ok(Some(mp4));
        }
    }
    Ok(out.exists().then_some(out))
}

// ------------------------------------------------------------------ instant replay

/// Keeps the last N seconds of the screen in RAM (BTV-compressed; a static desktop
/// costs almost nothing) so a moment can be saved after it happened.
pub struct InstantReplay {
    stop: Arc<AtomicBool>,
    buffer: Arc<Mutex<ReplayBuf>>,
    handle: Option<std::thread::JoinHandle<()>>,
    pub region: Rect,
    pub fps: u32,
}

struct ReplayBuf {
    frames: VecDeque<(u64, bool, Arc<Vec<u8>>)>,
    bytes: usize,
}

impl InstantReplay {
    pub fn start(region: Rect, fps: u32, seconds: u32, cursor: bool) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(ReplayBuf { frames: VecDeque::new(), bytes: 0 }));
        let (st, bf) = (stop.clone(), buffer.clone());
        let r = Rect { w: region.w & !1, h: region.h & !1, ..region };
        let handle = std::thread::Builder::new()
            .name("instant-replay".into())
            .spawn(move || {
                let Ok(mut grab) = Grabber::new(r, true, false) else { return };
                let (w, h) = (r.w as usize, r.h as usize);
                let unchanged = Arc::new(btv::encode_unchanged_frame(w, h));
                let mut prev = Vec::new();
                let mut key_data = None;
                let mut changed_since_key = false;
                let frame = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
                let start = Instant::now();
                let mut last_key = 0u64;
                let keep_us = seconds as u64 * 1_000_000;
                timer_begin();
                while !st.load(Ordering::Relaxed) {
                    let t0 = Instant::now();
                    let updated = grab.grab(cursor, 0).unwrap_or(false);
                    let cur = grab.frame();
                    let changed = prev.is_empty() || (updated && cur != prev);
                    let ts = start.elapsed().as_micros() as u64;
                    let key = key_data.is_none() || ts - last_key > 2_000_000;
                    changed_since_key |= changed;
                    let data = if key {
                        if changed_since_key {
                            key_data = Some(Arc::new(btv::encode_frame(w, h, cur, None).0));
                        }
                        last_key = ts;
                        changed_since_key = false;
                        Arc::clone(key_data.as_ref().expect("first frame initializes the replay"))
                    } else if changed {
                        Arc::new(btv::encode_frame(w, h, cur, Some(&prev)).0)
                    } else {
                        Arc::clone(&unchanged)
                    };
                    {
                        let mut b = bf.lock();
                        b.bytes += data.len();
                        b.frames.push_back((ts, key, data));
                        // drop whole GOPs from the front once older than the window
                        while b.frames.len() > 1 && ts.saturating_sub(b.frames[0].0) > keep_us {
                            let second_key = b.frames.iter().skip(1).position(|f| f.1).map(|p| p + 1);
                            match second_key {
                                Some(k) if ts.saturating_sub(b.frames[k].0) >= keep_us => {
                                    for _ in 0..k {
                                        if let Some(f) = b.frames.pop_front() {
                                            b.bytes -= f.2.len();
                                        }
                                    }
                                }
                                _ => break,
                            }
                        }
                    }
                    if changed {
                        prev.clear();
                        prev.extend_from_slice(cur);
                    }
                    let el = t0.elapsed();
                    if el < frame {
                        std::thread::sleep(frame - el);
                    }
                }
                timer_end();
            })
            .map_err(|e| e.to_string())?;
        Ok(InstantReplay { stop, buffer, handle: Some(handle), region: r, fps })
    }

    pub fn buffered_bytes(&self) -> usize {
        self.buffer.lock().bytes
    }

    /// Writes the buffered seconds to a BTV file.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let frames: Vec<_> = self.buffer.lock().frames.iter().cloned().collect();
        let first = frames.iter().position(|f| f.1).ok_or("Replay buffer is empty")?;
        let t0 = frames[first].0;
        let mut wr = btv::Writer::create(path, btv::Header { width: self.region.w as u32, height: self.region.h as u32, fps_hint: self.fps as f32 }, &[]).map_err(|e| e.to_string())?;
        for (ts, key, data) in &frames[first..] {
            wr.write_encoded(data, ts - t0, *key).map_err(|e| e.to_string())?;
        }
        wr.finish().map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl Drop for InstantReplay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_queue_shares_repeats_and_retries_dropped_changes() {
        let (rx, mut send) = frame_queue(Rect::new(0, 0, 1, 1), 1);
        let first = [1, 2, 3, 255];
        let changed = [4, 5, 6, 255];
        assert!(matches!(send(&first, 0, true), FrameDelivery::Accepted));
        let (a, _) = rx.try_recv().unwrap();
        assert!(matches!(send(&first, 1, false), FrameDelivery::Accepted));
        assert!(matches!(send(&changed, 2, true), FrameDelivery::Dropped));
        let (b, ts) = rx.try_recv().unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(ts, 1);
        assert!(matches!(send(&changed, 3, false), FrameDelivery::Accepted));
        let (c, ts) = rx.try_recv().unwrap();
        assert_eq!(c.pixels, changed);
        assert_eq!(ts, 3);
    }
}
