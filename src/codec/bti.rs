//! BTI - BTShareX lossless image format.
//!
//! * Reversible YCoCg-R colour transform (decorrelates RGB without any loss).
//! * LOCO-I / JPEG-LS median edge detector (MED) prediction per plane.
//! * Context modelling: each residual is coded with an adaptive model chosen by the
//!   local gradient activity, and chroma models are additionally conditioned on the
//!   luma residual of the same pixel.
//! * Adaptive binary range coding (see `rc.rs`) - no tables stored in the file.
//! * The image is split into horizontal stripes that are coded independently, so
//!   encoding and decoding use every CPU core.
//!
//! Layout: "BTI1" | w u32 | h u32 | flags u8 | stripe_h u32 | n u32 | n × size u32 | data

use super::rc::{unzigzag, zigzag, Decoder, Encoder, UIntModel};
use image::RgbaImage;
use rayon::prelude::*;

pub const MAGIC: &[u8; 4] = b"BTI1";
const STRIPE_H: u32 = 96;
const NQ: usize = 12;

#[inline]
fn qa(v: i32) -> usize {
    match v {
        0 => 0,
        1 => 1,
        2 => 2,
        3..=4 => 3,
        5..=7 => 4,
        8..=11 => 5,
        12..=17 => 6,
        18..=26 => 7,
        27..=40 => 8,
        41..=63 => 9,
        64..=100 => 10,
        _ => 11,
    }
}

#[inline]
fn qr(v: u32) -> usize {
    match v {
        0 => 0,
        1..=6 => 1,
        _ => 2,
    }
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

struct Models {
    y: Vec<UIntModel>,
    co: Vec<UIntModel>,
    cg: Vec<UIntModel>,
    a: Vec<UIntModel>,
}

impl Models {
    fn new() -> Self {
        Models { y: vec![UIntModel::default(); NQ * 3], co: vec![UIntModel::default(); NQ * 3 * 3], cg: vec![UIntModel::default(); NQ * 3 * 3], a: vec![UIntModel::default(); NQ] }
    }
}

/// Neighbourhood of plane `p` at (x, y) for a stripe starting at row `y0`.
#[inline]
fn neigh(p: &[i32], w: usize, x: usize, y: usize, y0: usize) -> (i32, i32, i32, i32) {
    let idx = y * w + x;
    if y == y0 {
        let a = if x > 0 { p[idx - 1] } else { 0 };
        return (a, a, a, a);
    }
    let b = p[idx - w];
    let a = if x > 0 { p[idx - 1] } else { b };
    let c = if x > 0 { p[idx - w - 1] } else { b };
    let d = if x + 1 < w { p[idx - w + 1] } else { b };
    (a, b, c, d)
}

#[inline]
fn ctx_of(a: i32, b: i32, c: i32, d: i32) -> usize {
    qa((a - c).abs() + (b - c).abs() + (d - b).abs())
}

fn to_planes(img: &RgbaImage) -> (Vec<i32>, Vec<i32>, Vec<i32>, Vec<i32>) {
    let n = (img.width() * img.height()) as usize;
    let mut y = vec![0i32; n];
    let mut co = vec![0i32; n];
    let mut cg = vec![0i32; n];
    let mut a = vec![0i32; n];
    for (i, px) in img.as_raw().chunks_exact(4).enumerate() {
        let (r, g, b) = (px[0] as i32, px[1] as i32, px[2] as i32);
        let o = r - b;
        let t = b + (o >> 1);
        let gg = g - t;
        y[i] = t + (gg >> 1);
        co[i] = o;
        cg[i] = gg;
        a[i] = px[3] as i32;
    }
    (y, co, cg, a)
}

fn encode_stripe(w: usize, y0: usize, y1: usize, planes: &(Vec<i32>, Vec<i32>, Vec<i32>, Vec<i32>), alpha: bool) -> Vec<u8> {
    let (py, pco, pcg, pa) = planes;
    let mut m = Models::new();
    let mut enc = Encoder::new();
    let mut prev_ry = vec![0u32; w];
    for y in y0..y1 {
        let mut left_rc = 0u32;
        for x in 0..w {
            let i = y * w + x;
            // luma (with the previous row's residual at this column as an extra context)
            let (a, b, c, d) = neigh(py, w, x, y, y0);
            let r = zigzag(py[i] - med(a, b, c));
            let up_r = if x > 0 { prev_ry[x - 1].max(prev_ry[x]) } else { prev_ry[x] };
            m.y[ctx_of(a, b, c, d) * 3 + qr(up_r)].encode(&mut enc, r);
            prev_ry[x] = r;
            let lq = qr(r);
            let (a, b, c, d) = neigh(pco, w, x, y, y0);
            let rc = zigzag(pco[i] - med(a, b, c));
            m.co[(ctx_of(a, b, c, d) * 3 + lq) * 3 + qr(left_rc)].encode(&mut enc, rc);
            left_rc = rc;
            let (a, b, c, d) = neigh(pcg, w, x, y, y0);
            let rg = zigzag(pcg[i] - med(a, b, c));
            m.cg[(ctx_of(a, b, c, d) * 3 + lq) * 3 + qr(rc)].encode(&mut enc, rg);
            if alpha {
                let (a, b, c, d) = neigh(pa, w, x, y, y0);
                m.a[ctx_of(a, b, c, d)].encode(&mut enc, zigzag(pa[i] - med(a, b, c)));
            }
        }
    }
    enc.finish()
}

fn decode_stripe(data: &[u8], w: usize, y0: usize, y1: usize, alpha: bool) -> Vec<u8> {
    let rows = y1 - y0;
    // local planes with stripe-relative rows
    let n = rows * w;
    let mut py = vec![0i32; n];
    let mut pco = vec![0i32; n];
    let mut pcg = vec![0i32; n];
    let mut pa = vec![255i32; n];
    let mut m = Models::new();
    let mut dec = Decoder::new(data);
    let mut prev_ry = vec![0u32; w];
    for y in 0..rows {
        let mut left_rc = 0u32;
        for x in 0..w {
            let i = y * w + x;
            let (a, b, c, d) = neigh(&py, w, x, y, 0);
            let up_r = if x > 0 { prev_ry[x - 1].max(prev_ry[x]) } else { prev_ry[x] };
            let r = m.y[ctx_of(a, b, c, d) * 3 + qr(up_r)].decode(&mut dec);
            prev_ry[x] = r;
            py[i] = med(a, b, c) + unzigzag(r);
            let lq = qr(r);
            let (a, b, c, d) = neigh(&pco, w, x, y, 0);
            let rc = m.co[(ctx_of(a, b, c, d) * 3 + lq) * 3 + qr(left_rc)].decode(&mut dec);
            left_rc = rc;
            pco[i] = med(a, b, c) + unzigzag(rc);
            let (a, b, c, d) = neigh(&pcg, w, x, y, 0);
            let rg = m.cg[(ctx_of(a, b, c, d) * 3 + lq) * 3 + qr(rc)].decode(&mut dec);
            pcg[i] = med(a, b, c) + unzigzag(rg);
            if alpha {
                let (a, b, c, d) = neigh(&pa, w, x, y, 0);
                let ra = m.a[ctx_of(a, b, c, d)].decode(&mut dec);
                pa[i] = med(a, b, c) + unzigzag(ra);
            }
        }
    }
    let mut out = vec![0u8; n * 4];
    for i in 0..n {
        let t = py[i] - (pcg[i] >> 1);
        let g = pcg[i] + t;
        let b = t - (pco[i] >> 1);
        let r = b + pco[i];
        out[i * 4] = r.clamp(0, 255) as u8;
        out[i * 4 + 1] = g.clamp(0, 255) as u8;
        out[i * 4 + 2] = b.clamp(0, 255) as u8;
        out[i * 4 + 3] = pa[i].clamp(0, 255) as u8;
    }
    out
}

pub fn encode(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let alpha = img.as_raw().chunks_exact(4).any(|p| p[3] != 255);
    let planes = to_planes(img);
    let stripes: Vec<(usize, usize)> = (0..h).step_by(STRIPE_H as usize).map(|y0| (y0, (y0 + STRIPE_H as usize).min(h))).collect();
    let blobs: Vec<Vec<u8>> = stripes.par_iter().map(|&(y0, y1)| encode_stripe(w, y0, y1, &planes, alpha)).collect();
    let mut out = Vec::with_capacity(blobs.iter().map(|b| b.len()).sum::<usize>() + 64);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(w as u32).to_le_bytes());
    out.extend_from_slice(&(h as u32).to_le_bytes());
    out.push(alpha as u8);
    out.extend_from_slice(&STRIPE_H.to_le_bytes());
    out.extend_from_slice(&(blobs.len() as u32).to_le_bytes());
    for b in &blobs {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    }
    for b in &blobs {
        out.extend_from_slice(b);
    }
    out
}

pub fn is_bti(data: &[u8]) -> bool {
    data.len() >= 4 && &data[..4] == MAGIC
}

fn rd_u32(d: &[u8], p: usize) -> Result<u32, String> {
    d.get(p..p + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated BTI file".to_string())
}

pub fn decode(data: &[u8]) -> Result<RgbaImage, String> {
    if !is_bti(data) {
        return Err("not a BTI file".into());
    }
    let w = rd_u32(data, 4)? as usize;
    let h = rd_u32(data, 8)? as usize;
    let alpha = *data.get(12).ok_or("truncated BTI file")? != 0;
    let sh = rd_u32(data, 13)? as usize;
    let n = rd_u32(data, 17)? as usize;
    if w == 0 || h == 0 || sh == 0 || w > 65536 || h > 65536 || n != h.div_ceil(sh) {
        return Err("corrupt BTI header".into());
    }
    let mut pos = 21 + n * 4;
    let mut parts = Vec::with_capacity(n);
    for i in 0..n {
        let len = rd_u32(data, 21 + i * 4)? as usize;
        let slice = data.get(pos..pos + len).ok_or("truncated BTI data")?;
        parts.push((i, slice));
        pos += len;
    }
    let decoded: Vec<Vec<u8>> = parts.par_iter().map(|&(i, s)| decode_stripe(s, w, i * sh, ((i + 1) * sh).min(h), alpha)).collect();
    let mut raw = Vec::with_capacity(w * h * 4);
    for d in decoded {
        raw.extend_from_slice(&d);
    }
    RgbaImage::from_raw(w as u32, h as u32, raw).ok_or_else(|| "BTI size mismatch".into())
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip() {
        let mut img = image::RgbaImage::new(301, 203);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 3 ^ y) as u8, (y * 7) as u8, ((x + y) / 3) as u8, if x % 50 == 0 { 128 } else { 255 }]);
        }
        let enc = super::encode(&img);
        let dec = super::decode(&enc).unwrap();
        assert_eq!(dec.as_raw(), img.as_raw());
    }
}

#[cfg(test)]
mod bench {
    #[test]
    #[ignore]
    fn bti_vs_png_on_screen() {
        let (img, _) = crate::capture::capture_fullscreen(false).unwrap();
        let t = std::time::Instant::now();
        let bti = super::encode(&img);
        let enc_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        let back = super::decode(&bti).unwrap();
        let dec_ms = t.elapsed().as_millis();
        assert_eq!(back.as_raw(), img.as_raw(), "BTI must be lossless");
        let png_fast = crate::app::tasks::encode_image(&img, crate::config::ImageFormat::Png, 90, false).unwrap();
        let t = std::time::Instant::now();
        let png_best = crate::app::tasks::encode_image(&img, crate::config::ImageFormat::Png, 90, true).unwrap();
        let png_ms = t.elapsed().as_millis();
        let webp = crate::app::tasks::encode_image(&img, crate::config::ImageFormat::WebP, 90, false).unwrap();
        eprintln!("{}x{}: BTI {} KB (enc {enc_ms} ms, dec {dec_ms} ms) | PNG fast {} KB | PNG best {} KB ({png_ms} ms) | WebP lossless {} KB", img.width(), img.height(), bti.len() / 1024, png_fast.len() / 1024, png_best.len() / 1024, webp.len() / 1024);
    }
}
