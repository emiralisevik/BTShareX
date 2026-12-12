//! MP4 (H.264 + AAC) writer using Windows Media Foundation, which ships with every
//! Windows 10/11 PC. Uses the GPU encoder (NVENC / AMF / Quick Sync via MFT) when present
//! and falls back to Microsoft's software encoder - no FFmpeg needed.

use windows::core::{Interface, HSTRING};
use windows::Win32::Media::MediaFoundation::*;

pub struct Mp4Writer {
    writer: IMFSinkWriter,
    video: u32,
    audio: Option<(u32, u32, u16)>, // stream, rate, channels
    w: u32,
    h: u32,
    last_ts: Option<i64>,
    frame_dur: i64,
}

unsafe impl Send for Mp4Writer {}

fn com_init() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        let _ = MFStartup(MF_VERSION, MFSTARTUP_FULL);
    }
}

fn pack(a: u32, b: u32) -> u64 {
    ((a as u64) << 32) | b as u64
}

/// Bitrate for a quality preset (0 = smaller, 1 = balanced, 2 = best).
pub fn bitrate_for(w: u32, h: u32, fps: u32, preset: u32) -> u32 {
    let bpp = match preset {
        0 => 0.05,
        1 => 0.09,
        _ => 0.16,
    };
    ((w as f64 * h as f64 * fps.clamp(5, 120) as f64 * bpp) as u32).clamp(1_000_000, 80_000_000)
}

impl Mp4Writer {
    /// `audio` = (sample rate, channels, kbps). AAC supports 44100/48000 Hz, 1-2 channels.
    pub fn create(path: &std::path::Path, w: u32, h: u32, fps: u32, bitrate: u32, audio: Option<(u32, u16, u32)>) -> Result<Self, String> {
        com_init();
        let e = |x: windows::core::Error| format!("Media Foundation: {x}");
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 2).map_err(e)?;
            let attrs = attrs.ok_or("attributes")?;
            attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1).map_err(e)?;
            attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1).map_err(e)?;
            let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attrs).map_err(e)?;

            // ---- video
            let out = MFCreateMediaType().map_err(e)?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264).map_err(e)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate).map_err(e)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(e)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32).map_err(e)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h)).map_err(e)?;
            out.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.max(1), 1)).map_err(e)?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).map_err(e)?;
            let video = writer.AddStream(&out).map_err(e)?;

            let inp = MFCreateMediaType().map_err(e)?;
            inp.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(e)?;
            inp.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(e)?;
            inp.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32).map_err(e)?;
            inp.SetUINT64(&MF_MT_FRAME_SIZE, pack(w, h)).map_err(e)?;
            inp.SetUINT64(&MF_MT_FRAME_RATE, pack(fps.max(1), 1)).map_err(e)?;
            inp.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1)).map_err(e)?;
            // positive stride = top-down rows (our capture buffers are top-down)
            inp.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4).map_err(e)?;
            writer.SetInputMediaType(video, &inp, None).map_err(e)?;

            // ---- audio
            let mut audio_stream = None;
            if let Some((rate, ch, kbps)) = audio {
                let rate = if rate == 44100 { 44100 } else { 48000 };
                let ch = ch.clamp(1, 2);
                let aout = MFCreateMediaType().map_err(e)?;
                aout.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(e)?;
                aout.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC).map_err(e)?;
                aout.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(e)?;
                aout.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate).map_err(e)?;
                aout.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, ch as u32).map_err(e)?;
                // AAC encoder accepts 12000/16000/20000/24000 bytes per second
                let bps = match kbps {
                    0..=111 => 12000,
                    112..=143 => 16000,
                    144..=175 => 20000,
                    _ => 24000,
                };
                aout.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bps).map_err(e)?;
                let astream = writer.AddStream(&aout).map_err(e)?;
                let ain = MFCreateMediaType().map_err(e)?;
                ain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio).map_err(e)?;
                ain.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM).map_err(e)?;
                ain.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16).map_err(e)?;
                ain.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate).map_err(e)?;
                ain.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, ch as u32).map_err(e)?;
                ain.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, ch as u32 * 2).map_err(e)?;
                ain.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * ch as u32 * 2).map_err(e)?;
                match writer.SetInputMediaType(astream, &ain, None) {
                    Ok(()) => audio_stream = Some((astream, rate, ch)),
                    Err(err) => crate::config::log::warn(&format!("AAC encoder unavailable, recording without audio: {err}")),
                }
            }
            writer.BeginWriting().map_err(e)?;
            Ok(Mp4Writer { writer, video, audio: audio_stream, w, h, last_ts: None, frame_dur: 10_000_000 / fps.max(1) as i64 })
        }
    }

    /// Sample rate / channel count the audio track expects (None = no audio track).
    pub fn audio_format(&self) -> Option<(u32, u16)> {
        self.audio.map(|a| (a.1, a.2))
    }

    fn sample(data: &[u8], ts: i64, dur: i64) -> windows::core::Result<IMFSample> {
        unsafe {
            let buf = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut p: *mut u8 = std::ptr::null_mut();
            buf.Lock(&mut p, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(data.len() as u32)?;
            let s = MFCreateSample()?;
            s.AddBuffer(&buf)?;
            s.SetSampleTime(ts)?;
            s.SetSampleDuration(dur.max(1))?;
            Ok(s)
        }
    }

    /// Writes a top-down BGRA frame captured at `ts_us`.
    pub fn write_video(&mut self, bgra: &[u8], ts_us: u64) -> Result<(), String> {
        if bgra.len() != (self.w * self.h * 4) as usize {
            return Err("frame size mismatch".into());
        }
        let ts = ts_us as i64 * 10;
        // timestamps must increase strictly
        let ts = match self.last_ts {
            Some(l) if ts <= l => l + 1,
            _ => ts,
        };
        self.last_ts = Some(ts);
        let s = Self::sample(bgra, ts, self.frame_dur).map_err(|e| e.to_string())?;
        unsafe { self.writer.WriteSample(self.video, &s).map_err(|e| e.to_string()) }
    }

    /// Writes interleaved 16-bit PCM starting at `ts_us`.
    pub fn write_audio(&mut self, pcm: &[i16], ts_us: u64) -> Result<(), String> {
        let Some((stream, rate, ch)) = self.audio else { return Ok(()) };
        if pcm.is_empty() {
            return Ok(());
        }
        let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        let dur = (pcm.len() as i64 / ch as i64) * 10_000_000 / rate as i64;
        let s = Self::sample(&bytes, ts_us as i64 * 10, dur).map_err(|e| e.to_string())?;
        unsafe { self.writer.WriteSample(stream, &s).map_err(|e| e.to_string()) }
    }

    pub fn finish(self) -> Result<(), String> {
        unsafe { self.writer.Finalize().map_err(|e| format!("Media Foundation finalize: {e}")) }
    }
}

/// Live audio mixer: aligns sources to the wall clock (WASAPI loopback sends nothing during
/// silence, so gaps are filled with zeros), resamples to the output rate and mixes.
pub struct AudioMixer {
    pub rate: u32,
    pub channels: u16,
    sources: Vec<MixSource>,
    pub written_frames: u64,
}

struct MixSource {
    rate: u32,
    channels: u16,
    /// interleaved, already converted to output rate/channels
    buf: std::collections::VecDeque<i16>,
    resample_pos: f64,
    last_in: Vec<i16>,
}

impl AudioMixer {
    pub fn new(rate: u32, channels: u16, inputs: &[(u32, u16)]) -> Self {
        AudioMixer {
            rate,
            channels,
            sources: inputs.iter().map(|&(r, c)| MixSource { rate: r, channels: c.max(1), buf: Default::default(), resample_pos: 0.0, last_in: vec![0; c.max(1) as usize] }).collect(),
            written_frames: 0,
        }
    }

    /// Feeds raw interleaved samples from source `i`.
    pub fn push(&mut self, i: usize, data: &[i16]) {
        let (out_rate, out_ch) = (self.rate, self.channels as usize);
        let Some(s) = self.sources.get_mut(i) else { return };
        let ich = s.channels as usize;
        let frames = data.len() / ich;
        let step = s.rate as f64 / out_rate as f64;
        // linear resampling frame by frame
        let get = |f: isize, c: usize, last: &Vec<i16>| -> f32 {
            if f < 0 {
                last[c.min(last.len() - 1)] as f32
            } else {
                data[(f as usize) * ich + c.min(ich - 1)] as f32
            }
        };
        while s.resample_pos < frames as f64 {
            let f0 = s.resample_pos.floor() as isize - 1;
            let frac = (s.resample_pos - s.resample_pos.floor()) as f32;
            for c in 0..out_ch {
                let sc = if ich == 1 { 0 } else { c.min(ich - 1) };
                let a = get(f0, sc, &s.last_in);
                let b = get(f0 + 1, sc, &s.last_in);
                s.buf.push_back((a + (b - a) * frac) as i16);
            }
            s.resample_pos += step;
        }
        s.resample_pos -= frames as f64;
        if frames > 0 {
            s.last_in = data[(frames - 1) * ich..frames * ich].to_vec();
        }
    }

    /// Returns mixed samples up to `elapsed_us`, padding silent sources.
    pub fn pull(&mut self, elapsed_us: u64) -> Vec<i16> {
        let ch = self.channels as usize;
        let target = elapsed_us * self.rate as u64 / 1_000_000;
        let lag = (self.rate as u64) / 5; // keep 200 ms of slack for jittery sources
        if target <= self.written_frames + lag {
            return vec![];
        }
        let want = (target - lag - self.written_frames) as usize;
        for s in &mut self.sources {
            let have = s.buf.len() / ch;
            if have < want {
                // source silent / late: pad with zeros so the timeline stays in sync
                s.buf.extend(std::iter::repeat(0).take((want - have) * ch));
            }
        }
        let mut out = vec![0i32; want * ch];
        for s in &mut self.sources {
            for o in out.iter_mut() {
                *o += s.buf.pop_front().unwrap_or(0) as i32;
            }
        }
        self.written_frames += want as u64;
        out.into_iter().map(|v| v.clamp(-32768, 32767) as i16).collect()
    }
}

#[allow(dead_code)]
fn _assert_interface() {
    let _ = <IMFSinkWriter as Interface>::IID;
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_playable_mp4() {
        let path = std::env::temp_dir().join("btsharex_mf_test.mp4");
        let _ = std::fs::remove_file(&path);
        let (w, h) = (320u32, 240u32);
        let mut wr = super::Mp4Writer::create(&path, w, h, 30, 2_000_000, Some((48000, 2, 128))).expect("create");
        let (rate, ch) = wr.audio_format().expect("audio track");
        let mut mixer = super::AudioMixer::new(rate, ch, &[(44100, 1)]);
        for f in 0..60u32 {
            let mut buf = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    let on = x >= f * 4 && x < f * 4 + 40 && y > 100 && y < 140;
                    buf[i..i + 4].copy_from_slice(&if on { [40, 80, 230, 255] } else { [(x / 2) as u8, (y / 2) as u8, 60, 255] });
                }
            }
            wr.write_video(&buf, f as u64 * 33_333).expect("video");
            // 1/30 s of a 440 Hz mono tone at 44.1 kHz, resampled to the track format by the mixer
            let tone: Vec<i16> = (0..1470).map(|k| (((f * 1470 + k) as f32 / 44100.0 * 440.0 * std::f32::consts::TAU).sin() * 8000.0) as i16).collect();
            mixer.push(0, &tone);
            let ts = mixer.written_frames * 1_000_000 / rate as u64;
            let pcm = mixer.pull((f as u64 + 1) * 33_333 + 300_000);
            wr.write_audio(&pcm, ts).expect("audio");
        }
        wr.finish().expect("finish");
        let data = std::fs::read(&path).unwrap();
        assert!(data.len() > 5_000, "file too small: {}", data.len());
        assert_eq!(&data[4..8], b"ftyp", "not an MP4");
        assert!(data.windows(4).any(|w| w == b"avc1"), "no H.264 track");
        assert!(data.windows(4).any(|w| w == b"mp4a"), "no AAC track");
        eprintln!("mp4 ok: {} bytes at {}", data.len(), path.display());
    }
}
