//! Animated GIF encoder with frame differencing.
//!
//! Each frame only encodes the bounding box of pixels that changed since the previous
//! frame; unchanged pixels inside that box become transparent, which makes LZW runs
//! much longer. Colours are reduced with NeuQuant (per frame local palette, 255
//! colours + 1 transparent) with optional Floyd-Steinberg dithering.

use color_quant::NeuQuant;
use std::borrow::Cow;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

pub struct GifWriter {
    enc: gif::Encoder<BufWriter<File>>,
    w: usize,
    h: usize,
    prev: Option<Vec<u8>>,
    pub quality: i32,
    pub dither: bool,
}

impl GifWriter {
    pub fn create(path: &Path, w: u32, h: u32, quality: i32, dither: bool) -> Result<Self, String> {
        let f = File::create(path).map_err(|e| e.to_string())?;
        let mut enc = gif::Encoder::new(BufWriter::new(f), w as u16, h as u16, &[]).map_err(|e| e.to_string())?;
        enc.set_repeat(gif::Repeat::Infinite).map_err(|e| e.to_string())?;
        Ok(GifWriter { enc, w: w as usize, h: h as usize, prev: None, quality: quality.clamp(1, 30), dither })
    }

    /// Adds an RGBA frame shown for `delay_cs` hundredths of a second.
    pub fn add_frame(&mut self, rgba: &[u8], delay_cs: u16) -> Result<(), String> {
        let (w, h) = (self.w, self.h);
        // bounding box of change
        let (mut x0, mut y0, mut x1, mut y1) = (0usize, 0usize, w, h);
        if let Some(prev) = &self.prev {
            let (mut minx, mut miny, mut maxx, mut maxy) = (w, h, 0usize, 0usize);
            for y in 0..h {
                let row = &rgba[y * w * 4..(y + 1) * w * 4];
                let prow = &prev[y * w * 4..(y + 1) * w * 4];
                if row == prow {
                    continue;
                }
                miny = miny.min(y);
                maxy = maxy.max(y + 1);
                let mut x = 0;
                while x < w && row[x * 4..x * 4 + 4] == prow[x * 4..x * 4 + 4] {
                    x += 1;
                }
                minx = minx.min(x);
                let mut x = w;
                while x > 0 && row[(x - 1) * 4..x * 4] == prow[(x - 1) * 4..x * 4] {
                    x -= 1;
                }
                maxx = maxx.max(x);
            }
            if maxx <= minx || maxy <= miny {
                // identical frame: emit a 1x1 transparent frame carrying the delay
                (x0, y0, x1, y1) = (0, 0, 1, 1);
            } else {
                (x0, y0, x1, y1) = (minx, miny, maxx, maxy);
            }
        }
        let (cw, ch) = (x1 - x0, y1 - y0);
        let mut crop = Vec::with_capacity(cw * ch * 4);
        let mut same = Vec::with_capacity(cw * ch);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = (y * w + x) * 4;
                let px = &rgba[i..i + 4];
                let unchanged = self.prev.as_ref().map(|p| &p[i..i + 4] == px).unwrap_or(false);
                same.push(unchanged);
                crop.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        // quantize only the changed pixels (fallback: everything)
        let sample: Vec<u8> = {
            let v: Vec<u8> = crop.chunks_exact(4).zip(&same).filter(|(_, s)| !**s).flat_map(|(p, _)| p.iter().copied()).collect();
            if v.len() < 4 {
                vec![0, 0, 0, 255]
            } else {
                v
            }
        };
        let colors = 255usize;
        let nq = NeuQuant::new(self.quality, colors, &sample);
        let pal_rgba = nq.color_map_rgba();
        let mut palette = Vec::with_capacity(256 * 3);
        for c in pal_rgba.chunks_exact(4) {
            palette.extend_from_slice(&c[..3]);
        }
        while palette.len() < 255 * 3 {
            palette.extend_from_slice(&[0, 0, 0]);
        }
        palette.extend_from_slice(&[0, 0, 0]);
        let transparent = 255u8;
        let mut indices = vec![0u8; cw * ch];
        if self.dither {
            let mut err = vec![[0f32; 3]; (cw + 2) * 2];
            for y in 0..ch {
                let (cur_row, next_row) = if y % 2 == 0 { (0, 1) } else { (1, 0) };
                for e in err[next_row * (cw + 2)..(next_row + 1) * (cw + 2)].iter_mut() {
                    *e = [0.0; 3];
                }
                for x in 0..cw {
                    let k = y * cw + x;
                    if same[k] {
                        indices[k] = transparent;
                        continue;
                    }
                    let e = err[cur_row * (cw + 2) + x + 1];
                    let c = [
                        (crop[k * 4] as f32 + e[0]).clamp(0.0, 255.0),
                        (crop[k * 4 + 1] as f32 + e[1]).clamp(0.0, 255.0),
                        (crop[k * 4 + 2] as f32 + e[2]).clamp(0.0, 255.0),
                    ];
                    let idx = nq.index_of(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
                    indices[k] = idx as u8;
                    let p = &palette[idx * 3..idx * 3 + 3];
                    let d = [c[0] - p[0] as f32, c[1] - p[1] as f32, c[2] - p[2] as f32];
                    let mut add = |row: usize, col: usize, f: f32| {
                        let t = &mut err[row * (cw + 2) + col];
                        for j in 0..3 {
                            t[j] += d[j] * f;
                        }
                    };
                    add(cur_row, x + 2, 7.0 / 16.0);
                    add(next_row, x, 3.0 / 16.0);
                    add(next_row, x + 1, 5.0 / 16.0);
                    add(next_row, x + 2, 1.0 / 16.0);
                }
            }
        } else {
            for k in 0..cw * ch {
                indices[k] = if same[k] { transparent } else { nq.index_of(&crop[k * 4..k * 4 + 4]) as u8 };
            }
        }
        let frame = gif::Frame {
            width: cw as u16,
            height: ch as u16,
            left: x0 as u16,
            top: y0 as u16,
            delay: delay_cs,
            dispose: gif::DisposalMethod::Keep,
            transparent: if self.prev.is_some() { Some(transparent) } else { None },
            palette: Some(palette),
            buffer: Cow::Owned(indices),
            ..Default::default()
        };
        self.enc.write_frame(&frame).map_err(|e| e.to_string())?;
        match &mut self.prev {
            Some(p) => p.copy_from_slice(rgba),
            None => self.prev = Some(rgba.to_vec()),
        }
        Ok(())
    }
}
