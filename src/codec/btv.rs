//! BTV - BTShareX lossless screen video format.
//!
//! Designed for screen content on weak hardware:
//! * Frames are cut into 64x64 tiles. Tiles identical to the previous frame cost ~0 bits
//!   (a mode byte that compresses to nothing), which is the common case for desktops.
//! * Changed tiles are predicted either temporally (difference to previous frame) or
//!   spatially (MED predictor), whichever is cheaper, after a reversible G/R-G/B-G
//!   colour decorrelation.
//! * Residuals are entropy coded with BTPack (RLE0 + interleaved rANS); every tile row
//!   ("band") is coded independently so all CPU cores are used.
//! * Variable frame rate: each frame stores its own timestamp, so dropped/duplicated
//!   capture frames never desynchronise audio and video.
//! * The stream is a plain sequence of chunks, so a recording interrupted by a crash
//!   or power loss is still playable up to the last complete frame.
//! * Optional PCM audio tracks (delta + BTPack coded, lossless).

use super::pack::{self, get_varint, put_varint};
use rayon::prelude::*;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;

pub const MAGIC: &[u8; 4] = b"BTV1";
const END_MAGIC: &[u8; 4] = b"BTVE";
pub const TILE: usize = 64;
const CH_VIDEO: u8 = 1;
const CH_AUDIO: u8 = 2;
const CH_INDEX: u8 = 3;

const MODE_SKIP: u8 = 0;
const MODE_TEMPORAL: u8 = 1;
const MODE_SPATIAL: u8 = 2;

#[derive(Clone, Copy, Debug)]
pub struct AudioTrack {
    pub sample_rate: u32,
    pub channels: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct Header {
    pub width: u32,
    pub height: u32,
    pub fps_hint: f32,
}

#[inline]
fn dc(p: &[u8]) -> [u8; 3] {
    // input is BGRA
    let (b, g, r) = (p[0], p[1], p[2]);
    [g, r.wrapping_sub(g), b.wrapping_sub(g)]
}

#[inline]
fn undc(v: [u8; 3], out: &mut [u8]) {
    let g = v[0];
    out[0] = v[2].wrapping_add(g);
    out[1] = g;
    out[2] = v[1].wrapping_add(g);
    out[3] = 255;
}

#[inline]
fn med(a: i32, b: i32, c: i32) -> i32 {
    let (mn, mx) = if a < b { (a, b) } else { (b, a) };
    if c >= mx {
        mn
    } else if c <= mn {
        mx
    } else {
        a + b - c
    }
}

struct Geo {
    w: usize,
    h: usize,
    tx: usize,
    ty: usize,
}

impl Geo {
    fn new(w: usize, h: usize) -> Self {
        Geo { w, h, tx: w.div_ceil(TILE), ty: h.div_ceil(TILE) }
    }
    fn tile_rect(&self, tx: usize, ty: usize) -> (usize, usize, usize, usize) {
        let x0 = tx * TILE;
        let y0 = ty * TILE;
        (x0, y0, (x0 + TILE).min(self.w), (y0 + TILE).min(self.h))
    }
}

fn tile_equal(g: &Geo, a: &[u8], b: &[u8], tx: usize, ty: usize) -> bool {
    let (x0, y0, x1, y1) = g.tile_rect(tx, ty);
    let stride = g.w * 4;
    (y0..y1).all(|y| {
        let s = y * stride + x0 * 4;
        let e = y * stride + x1 * 4;
        a[s..e] == b[s..e]
    })
}

fn choose_mode(g: &Geo, cur: &[u8], prev: &[u8], tx: usize, ty: usize) -> u8 {
    let (x0, y0, x1, y1) = g.tile_rect(tx, ty);
    let stride = g.w * 4;
    let mut t_cost = 0u32;
    let mut s_cost = 0u32;
    for y in (y0..y1).step_by(3) {
        for x in (x0..x1).step_by(2) {
            let i = y * stride + x * 4;
            let c = dc(&cur[i..]);
            let p = dc(&prev[i..]);
            let l = if x > x0 { dc(&cur[i - 4..]) } else { c };
            for k in 0..3 {
                t_cost += (c[k].wrapping_sub(p[k]) as i8).unsigned_abs() as u32;
                s_cost += (c[k].wrapping_sub(l[k]) as i8).unsigned_abs() as u32;
            }
        }
    }
    if t_cost <= s_cost {
        MODE_TEMPORAL
    } else {
        MODE_SPATIAL
    }
}

fn encode_band(g: &Geo, cur: &[u8], prev: &[u8], ty: usize, modes: &[u8]) -> Vec<u8> {
    let stride = g.w * 4;
    let mut luma = Vec::new();
    let mut chroma_r = Vec::new();
    let mut chroma_b = Vec::new();
    for tx in 0..g.tx {
        let m = modes[ty * g.tx + tx];
        if m == MODE_SKIP {
            continue;
        }
        let (x0, y0, x1, y1) = g.tile_rect(tx, ty);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = y * stride + x * 4;
                let c = dc(&cur[i..]);
                let p = if m == MODE_TEMPORAL {
                    dc(&prev[i..])
                } else {
                    let a = if x > x0 { Some(dc(&cur[i - 4..])) } else { None };
                    let b = if y > y0 { Some(dc(&cur[i - stride..])) } else { None };
                    match (a, b) {
                        (Some(a), Some(b)) => {
                            let cc = dc(&cur[i - stride - 4..]);
                            [0, 1, 2].map(|k| med(a[k] as i32, b[k] as i32, cc[k] as i32) as u8)
                        }
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => [0, 0, 0],
                    }
                };
                luma.push(c[0].wrapping_sub(p[0]));
                chroma_r.push(c[1].wrapping_sub(p[1]));
                chroma_b.push(c[2].wrapping_sub(p[2]));
            }
        }
    }
    let mut out = Vec::with_capacity(luma.len());
    pack::compress_into(&mut out, &luma);
    chroma_r.extend_from_slice(&chroma_b);
    pack::compress_into(&mut out, &chroma_r);
    out
}

fn decode_band(g: &Geo, band: &mut [u8], band_y0: usize, ty: usize, modes: &[u8], data: &[u8]) -> Option<()> {
    let stride = g.w * 4;
    let mut pos = 0;
    let luma = pack::decompress_from(data, &mut pos)?;
    let chroma = pack::decompress_from(data, &mut pos)?;
    let half = chroma.len() / 2;
    let (cr, cb) = chroma.split_at(half);
    let mut k = 0usize;
    for tx in 0..g.tx {
        let m = modes[ty * g.tx + tx];
        if m == MODE_SKIP {
            continue;
        }
        let (x0, y0, x1, y1) = g.tile_rect(tx, ty);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y - band_y0) * stride + x * 4;
                let res = [*luma.get(k)?, *cr.get(k)?, *cb.get(k)?];
                k += 1;
                let p = if m == MODE_TEMPORAL {
                    dc(&band[i..])
                } else {
                    let a = if x > x0 { Some(dc(&band[i - 4..])) } else { None };
                    let b = if y > y0 { Some(dc(&band[i - stride..])) } else { None };
                    match (a, b) {
                        (Some(a), Some(b)) => {
                            let cc = dc(&band[i - stride - 4..]);
                            [0, 1, 2].map(|k| med(a[k] as i32, b[k] as i32, cc[k] as i32) as u8)
                        }
                        (Some(a), None) => a,
                        (None, Some(b)) => b,
                        (None, None) => [0, 0, 0],
                    }
                };
                let v = [p[0].wrapping_add(res[0]), p[1].wrapping_add(res[1]), p[2].wrapping_add(res[2])];
                undc(v, &mut band[i..i + 4]);
            }
        }
    }
    Some(())
}

/// Encodes one frame. `prev` is None for keyframes.
pub fn encode_frame(w: usize, h: usize, cur: &[u8], prev: Option<&[u8]>) -> (Vec<u8>, bool) {
    let g = Geo::new(w, h);
    let n = g.tx * g.ty;
    let modes: Vec<u8> = (0..n)
        .into_par_iter()
        .map(|t| {
            let (tx, ty) = (t % g.tx, t / g.tx);
            match prev {
                None => MODE_SPATIAL,
                Some(p) => {
                    if tile_equal(&g, cur, p, tx, ty) {
                        MODE_SKIP
                    } else {
                        choose_mode(&g, cur, p, tx, ty)
                    }
                }
            }
        })
        .collect();
    let mut out = vec![prev.is_none() as u8];
    pack::compress_into(&mut out, &modes);
    if modes.iter().all(|&m| m == MODE_SKIP) {
        return (out, false);
    }
    let empty: &[u8] = &[];
    let prev_s = prev.unwrap_or(empty);
    let bands: Vec<Option<Vec<u8>>> = (0..g.ty)
        .into_par_iter()
        .map(|ty| {
            let row = &modes[ty * g.tx..(ty + 1) * g.tx];
            if row.iter().all(|&m| m == MODE_SKIP) {
                None
            } else {
                Some(encode_band(&g, cur, prev_s, ty, &modes))
            }
        })
        .collect();
    for b in bands.into_iter().flatten() {
        put_varint(&mut out, b.len() as u64);
        out.extend_from_slice(&b);
    }
    (out, true)
}

/// Encodes an unchanged frame without comparing or reading any pixels.
pub fn encode_unchanged_frame(w: usize, h: usize) -> Vec<u8> {
    let g = Geo::new(w, h);
    let mut out = vec![0];
    pack::compress_into(&mut out, &vec![MODE_SKIP; g.tx * g.ty]);
    out
}

/// Decodes a frame payload into `buf` (BGRA), which must hold the previous frame.
pub fn decode_frame(w: usize, h: usize, payload: &[u8], buf: &mut [u8]) -> Option<bool> {
    let g = Geo::new(w, h);
    let key = *payload.first()? != 0;
    let mut pos = 1;
    let modes = pack::decompress_from(payload, &mut pos)?;
    if modes.len() != g.tx * g.ty {
        return None;
    }
    let mut jobs: Vec<(usize, &[u8])> = Vec::new();
    for ty in 0..g.ty {
        if modes[ty * g.tx..(ty + 1) * g.tx].iter().all(|&m| m == MODE_SKIP) {
            continue;
        }
        let len = get_varint(payload, &mut pos)? as usize;
        let d = payload.get(pos..pos + len)?;
        pos += len;
        jobs.push((ty, d));
    }
    if jobs.is_empty() {
        return Some(key);
    }
    let stride = w * 4;
    let band_bytes = TILE * stride;
    let mut bands: Vec<(usize, &mut [u8])> = buf.chunks_mut(band_bytes).enumerate().collect();
    let ok = bands
        .par_iter_mut()
        .map(|(ty, band)| match jobs.iter().find(|j| j.0 == *ty) {
            Some(&(_, d)) => decode_band(&g, band, *ty * TILE, *ty, &modes, d).is_some(),
            None => true,
        })
        .all(|x| x);
    ok.then_some(key)
}

// ------------------------------------------------------------------ writer

pub struct Writer {
    out: BufWriter<File>,
    w: usize,
    h: usize,
    prev: Vec<u8>,
    unchanged: Vec<u8>,
    have_prev: bool,
    last_key_us: u64,
    key_interval_us: u64,
    offset: u64,
    index: Vec<(u64, u64)>,
    pub frames: u64,
    pub bytes_written: u64,
}

impl Writer {
    pub fn create(path: &Path, header: Header, audio: &[AudioTrack]) -> io::Result<Self> {
        let f = File::create(path)?;
        let mut out = BufWriter::with_capacity(1 << 20, f);
        let mut hdr = Vec::new();
        hdr.extend_from_slice(MAGIC);
        hdr.extend_from_slice(&header.width.to_le_bytes());
        hdr.extend_from_slice(&header.height.to_le_bytes());
        hdr.extend_from_slice(&((header.fps_hint * 1000.0) as u32).to_le_bytes());
        hdr.extend_from_slice(&(TILE as u16).to_le_bytes());
        hdr.push(audio.len() as u8);
        for a in audio {
            hdr.extend_from_slice(&a.sample_rate.to_le_bytes());
            hdr.push(a.channels);
        }
        out.write_all(&hdr)?;
        Ok(Writer {
            out,
            w: header.width as usize,
            h: header.height as usize,
            prev: Vec::new(),
            unchanged: encode_unchanged_frame(header.width as usize, header.height as usize),
            have_prev: false,
            last_key_us: 0,
            key_interval_us: 4_000_000,
            offset: hdr.len() as u64,
            index: Vec::new(),
            frames: 0,
            bytes_written: hdr.len() as u64,
        })
    }

    fn chunk(&mut self, kind: u8, payload: &[u8]) -> io::Result<u64> {
        let at = self.offset;
        self.out.write_all(&[kind])?;
        self.out.write_all(&(payload.len() as u32).to_le_bytes())?;
        self.out.write_all(payload)?;
        self.offset += 5 + payload.len() as u64;
        self.bytes_written = self.offset;
        Ok(at)
    }

    /// Adds a BGRA frame captured at `ts_us` microseconds from the recording start.
    pub fn write_frame(&mut self, bgra: &[u8], ts_us: u64) -> io::Result<()> {
        self.write_captured_frame(bgra, ts_us, true)
    }

    pub fn write_captured_frame(&mut self, bgra: &[u8], ts_us: u64, may_have_changed: bool) -> io::Result<()> {
        if bgra.len() != self.w * self.h * 4 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "frame size mismatch"));
        }
        let key = !self.have_prev || ts_us.saturating_sub(self.last_key_us) >= self.key_interval_us;
        let encoded = (key || may_have_changed).then(|| {
            encode_frame(self.w, self.h, bgra, if key { None } else { Some(&self.prev) })
        });
        let (data, changed) = encoded.as_ref().map_or((&self.unchanged[..], false), |(data, changed)| (&data[..], *changed));
        let mut payload = Vec::with_capacity(data.len() + 10);
        put_varint(&mut payload, ts_us);
        payload.extend_from_slice(data);
        let at = self.chunk(CH_VIDEO, &payload)?;
        if key {
            self.index.push((ts_us, at));
            self.last_key_us = ts_us;
        }
        if changed || key {
            self.prev.clear();
            self.prev.extend_from_slice(bgra);
        }
        self.have_prev = true;
        self.frames += 1;
        Ok(())
    }

    /// Writes a frame already produced by `encode_frame` (used by the instant replay buffer).
    pub fn write_encoded(&mut self, data: &[u8], ts_us: u64, key: bool) -> io::Result<()> {
        let mut payload = Vec::with_capacity(data.len() + 10);
        put_varint(&mut payload, ts_us);
        payload.extend_from_slice(data);
        let at = self.chunk(CH_VIDEO, &payload)?;
        if key {
            self.index.push((ts_us, at));
        }
        self.have_prev = false;
        self.frames += 1;
        Ok(())
    }

    /// Interleaved i16 PCM for an audio track.
    pub fn write_audio(&mut self, track: u8, ts_us: u64, pcm: &[i16], channels: usize) -> io::Result<()> {
        let mut payload = vec![track];
        put_varint(&mut payload, ts_us);
        let ch = channels.max(1);
        let mut lo = Vec::with_capacity(pcm.len());
        let mut hi = Vec::with_capacity(pcm.len());
        for i in 0..pcm.len() {
            let p = if i >= ch { pcm[i - ch] } else { 0 };
            let d = pcm[i].wrapping_sub(p) as u16;
            lo.push(d as u8);
            hi.push((d >> 8) as u8);
        }
        pack::compress_into(&mut payload, &lo);
        pack::compress_into(&mut payload, &hi);
        self.chunk(CH_AUDIO, &payload)?;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<u64> {
        let mut idx = Vec::new();
        put_varint(&mut idx, self.index.len() as u64);
        for &(ts, off) in &self.index {
            put_varint(&mut idx, ts);
            put_varint(&mut idx, off);
        }
        let at = self.chunk(CH_INDEX, &idx)?;
        self.out.write_all(&at.to_le_bytes())?;
        self.out.write_all(END_MAGIC)?;
        self.out.flush()?;
        Ok(self.offset + 12)
    }
}

// ------------------------------------------------------------------ reader

#[derive(Clone, Copy, Debug)]
pub struct FrameEntry {
    pub ts_us: u64,
    pub offset: u64,
    pub len: u32,
    pub key: bool,
}

pub struct Reader {
    file: BufReader<File>,
    pub header: Header,
    pub audio: Vec<AudioTrack>,
    pub frames: Vec<FrameEntry>,
    audio_chunks: Vec<(u64, u32)>,
    buf: Vec<u8>,
    pos: Option<usize>,
}

impl Reader {
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::open_with_pixel_limit(path, usize::MAX)
    }

    pub fn open_with_pixel_limit(path: &Path, max_pixels: usize) -> io::Result<Self> {
        let mut file = BufReader::with_capacity(1 << 20, File::open(path)?);
        let mut hdr = [0u8; 19];
        file.read_exact(&mut hdr)?;
        if &hdr[..4] != MAGIC {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "not a BTV file"));
        }
        let width = u32::from_le_bytes(hdr[4..8].try_into().unwrap());
        let height = u32::from_le_bytes(hdr[8..12].try_into().unwrap());
        let fps = u32::from_le_bytes(hdr[12..16].try_into().unwrap()) as f32 / 1000.0;
        let ntracks = hdr[18] as usize;
        if width == 0 || height == 0 || width > 32768 || height > 32768 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "bad BTV dimensions"));
        }
        let pixels = width as usize * height as usize;
        if pixels > max_pixels {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "BTV dimensions exceed the preview limit"));
        }
        let mut audio = Vec::new();
        for _ in 0..ntracks {
            let mut t = [0u8; 5];
            file.read_exact(&mut t)?;
            audio.push(AudioTrack { sample_rate: u32::from_le_bytes(t[..4].try_into().unwrap()), channels: t[4] });
        }
        let mut offset = 19 + 5 * ntracks as u64;
        let total = file.get_ref().metadata()?.len();
        let mut frames = Vec::new();
        let mut audio_chunks = Vec::new();
        // sequential scan: robust against missing index (crash-safe)
        while offset + 5 <= total {
            file.seek(SeekFrom::Start(offset))?;
            let mut ch = [0u8; 5];
            if file.read_exact(&mut ch).is_err() {
                break;
            }
            let len = u32::from_le_bytes(ch[1..5].try_into().unwrap());
            if offset + 5 + len as u64 > total {
                break; // truncated tail
            }
            match ch[0] {
                CH_VIDEO => {
                    let mut head = [0u8; 12];
                    let n = (len as usize).min(12);
                    file.read_exact(&mut head[..n])?;
                    let mut p = 0;
                    let ts = get_varint(&head[..n], &mut p).unwrap_or(0);
                    let key = head.get(p).copied().unwrap_or(0) != 0;
                    frames.push(FrameEntry { ts_us: ts, offset, len, key });
                }
                CH_AUDIO => audio_chunks.push((offset, len)),
                CH_INDEX => {}
                _ => break,
            }
            offset += 5 + len as u64;
        }
        Ok(Reader { file, header: Header { width, height, fps_hint: fps }, audio, frames, audio_chunks, buf: vec![0; pixels * 4], pos: None })
    }

    pub fn duration_us(&self) -> u64 {
        self.frames.last().map(|f| f.ts_us).unwrap_or(0)
    }

    fn read_payload(&mut self, offset: u64, len: u32) -> io::Result<Vec<u8>> {
        self.file.seek(SeekFrom::Start(offset + 5))?;
        let mut v = vec![0u8; len as usize];
        self.file.read_exact(&mut v)?;
        Ok(v)
    }

    /// Decodes frame `n` and returns the BGRA buffer. Sequential access is fast;
    /// random access decodes from the nearest preceding keyframe.
    pub fn frame(&mut self, n: usize) -> io::Result<&[u8]> {
        if n >= self.frames.len() {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "frame out of range"));
        }
        let start = match self.pos {
            Some(p) if p == n => return Ok(&self.buf),
            Some(p) if p < n && !(p + 1..=n).any(|i| self.frames[i].key) => p + 1,
            _ => (0..=n).rev().find(|&i| self.frames[i].key).unwrap_or(0),
        };
        for i in start..=n {
            let fe = self.frames[i];
            let payload = self.read_payload(fe.offset, fe.len)?;
            let mut p = 0;
            get_varint(&payload, &mut p);
            let (w, h) = (self.header.width as usize, self.header.height as usize);
            if decode_frame(w, h, &payload[p..], &mut self.buf).is_none() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, format!("corrupt frame {i}")));
            }
            self.pos = Some(i);
        }
        Ok(&self.buf)
    }

    pub fn frame_at_time(&self, ts_us: u64) -> usize {
        match self.frames.binary_search_by_key(&ts_us, |f| f.ts_us) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        }
    }

    /// Returns (start_ts_us, interleaved samples) for every audio track.
    pub fn read_audio(&mut self) -> io::Result<Vec<(u64, Vec<i16>)>> {
        let mut tracks: Vec<(u64, Vec<i16>)> = vec![(u64::MAX, Vec::new()); self.audio.len()];
        let chunks = self.audio_chunks.clone();
        for (off, len) in chunks {
            let payload = self.read_payload(off, len)?;
            let track = payload[0] as usize;
            if track >= tracks.len() {
                continue;
            }
            let mut p = 1;
            let ts = get_varint(&payload, &mut p).unwrap_or(0);
            let (Some(lo), Some(hi)) = (pack::decompress_from(&payload, &mut p), pack::decompress_from(&payload, &mut p)) else { continue };
            let ch = self.audio[track].channels.max(1) as usize;
            let mut pcm = Vec::with_capacity(lo.len());
            for i in 0..lo.len().min(hi.len()) {
                let d = (lo[i] as u16 | ((hi[i] as u16) << 8)) as i16;
                let prev = if i >= ch { pcm[i - ch] } else { 0i16 };
                pcm.push(prev.wrapping_add(d));
            }
            let t = &mut tracks[track];
            if t.0 == u64::MAX {
                t.0 = ts;
            }
            t.1.extend_from_slice(&pcm);
        }
        for t in tracks.iter_mut() {
            if t.0 == u64::MAX {
                t.0 = 0;
            }
        }
        Ok(tracks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unchanged_frame_decodes_without_touching_pixels() {
        let (w, h) = (70, 65);
        let mut pixels = vec![63; w * h * 4];
        let repeat = encode_unchanged_frame(w, h);
        assert_eq!(repeat, encode_frame(w, h, &pixels, Some(&pixels)).0);
        assert_eq!(decode_frame(w, h, &repeat, &mut pixels), Some(false));
        assert!(pixels.iter().all(|&p| p == 63));
    }

    #[test]
    fn roundtrip_frames() {
        let (w, h) = (200usize, 130usize);
        let dir = std::env::temp_dir().join("btv_test.btv");
        let mut frames = Vec::new();
        for f in 0..6u32 {
            let mut b = vec![0u8; w * h * 4];
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    let moving = x as u32 > f * 20 && (x as u32) < f * 20 + 30;
                    b[i] = if moving { 200 } else { (x ^ y) as u8 };
                    b[i + 1] = (y * 2) as u8;
                    b[i + 2] = (x + f as usize) as u8 / 3;
                    b[i + 3] = 255;
                }
            }
            frames.push(b);
        }
        let mut wtr = Writer::create(&dir, Header { width: w as u32, height: h as u32, fps_hint: 30.0 }, &[AudioTrack { sample_rate: 48000, channels: 2 }]).unwrap();
        for (i, f) in frames.iter().enumerate() {
            wtr.write_frame(f, i as u64 * 33_333).unwrap();
        }
        let pcm: Vec<i16> = (0..9600).map(|i| ((i as f32 * 0.05).sin() * 10000.0) as i16).collect();
        wtr.write_audio(0, 0, &pcm, 2).unwrap();
        wtr.finish().unwrap();
        let mut r = Reader::open(&dir).unwrap();
        assert_eq!(r.frames.len(), frames.len());
        for (i, f) in frames.iter().enumerate() {
            assert_eq!(r.frame(i).unwrap(), &f[..], "frame {i}");
        }
        assert_eq!(r.frame(2).unwrap(), &frames[2][..]);
        let a = r.read_audio().unwrap();
        assert_eq!(a[0].1, pcm);
    }
}
