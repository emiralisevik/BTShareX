//! Audio capture through WASAPI (via cpal): system audio loopback and microphones.
//! Samples arrive as interleaved i16 on a channel; no virtual audio driver needed.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::{unbounded, Receiver};
use std::io::Write;
use std::path::Path;

pub struct AudioCapture {
    _stream: cpal::Stream,
    pub rx: Receiver<Vec<i16>>,
    pub rate: u32,
    pub channels: u16,
    pub name: String,
}

pub fn input_devices() -> Vec<String> {
    let host = cpal::default_host();
    host.input_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
}

fn build(device: cpal::Device, loopback: bool) -> Result<AudioCapture, String> {
    let name = device.name().unwrap_or_default();
    let cfg = if loopback { device.default_output_config() } else { device.default_input_config() }.map_err(|e| e.to_string())?;
    let rate = cfg.sample_rate().0;
    let channels = cfg.channels();
    let (tx, rx) = unbounded::<Vec<i16>>();
    let err = |e: cpal::StreamError| crate::config::log::warn(&format!("audio stream error: {e}"));
    let sc: cpal::StreamConfig = cfg.clone().into();
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => {
            let tx = tx.clone();
            device.build_input_stream(&sc, move |d: &[f32], _: &_| {
                let _ = tx.send(d.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect());
            }, err, None)
        }
        cpal::SampleFormat::I16 => {
            let tx = tx.clone();
            device.build_input_stream(&sc, move |d: &[i16], _: &_| {
                let _ = tx.send(d.to_vec());
            }, err, None)
        }
        cpal::SampleFormat::I32 => {
            let tx = tx.clone();
            device.build_input_stream(&sc, move |d: &[i32], _: &_| {
                let _ = tx.send(d.iter().map(|s| (s >> 16) as i16).collect());
            }, err, None)
        }
        cpal::SampleFormat::U16 => {
            let tx = tx.clone();
            device.build_input_stream(&sc, move |d: &[u16], _: &_| {
                let _ = tx.send(d.iter().map(|s| (*s as i32 - 32768) as i16).collect());
            }, err, None)
        }
        f => return Err(format!("unsupported sample format {f:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(AudioCapture { _stream: stream, rx, rate, channels, name })
}

/// Captures what is playing on the default speakers (WASAPI loopback).
pub fn start_loopback() -> Result<AudioCapture, String> {
    let host = cpal::default_host();
    let dev = host.default_output_device().ok_or("No output audio device")?;
    build(dev, true)
}

/// Captures a microphone by (partial) name, or the default input when empty.
pub fn start_mic(name: &str) -> Result<AudioCapture, String> {
    let host = cpal::default_host();
    let dev = if name.trim().is_empty() {
        host.default_input_device()
    } else {
        host.input_devices().ok().and_then(|mut it| it.find(|d| d.name().map(|n| n.contains(name)).unwrap_or(false))).or_else(|| host.default_input_device())
    }
    .ok_or("No microphone found")?;
    build(dev, false)
}

/// Incremental 16-bit PCM WAV writer (header patched on finish).
pub struct WavWriter {
    f: std::io::BufWriter<std::fs::File>,
    rate: u32,
    channels: u16,
    data_len: u32,
}

impl WavWriter {
    pub fn create(path: &Path, rate: u32, channels: u16) -> std::io::Result<Self> {
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        f.write_all(&[0u8; 44])?;
        Ok(WavWriter { f, rate, channels, data_len: 0 })
    }
    pub fn write(&mut self, s: &[i16]) -> std::io::Result<()> {
        for v in s {
            self.f.write_all(&v.to_le_bytes())?;
        }
        self.data_len += s.len() as u32 * 2;
        Ok(())
    }
    pub fn finish(mut self) -> std::io::Result<()> {
        use std::io::{Seek, SeekFrom};
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + self.data_len).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&self.channels.to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * self.channels as u32 * 2).to_le_bytes());
        h.extend_from_slice(&(self.channels * 2).to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&self.data_len.to_le_bytes());
        self.f.flush()?;
        let mut f = self.f.into_inner().map_err(|e| e.into_error())?;
        f.seek(SeekFrom::Start(0))?;
        f.write_all(&h)?;
        Ok(())
    }
}
