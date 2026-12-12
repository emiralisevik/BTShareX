//! "BTPack" - a fast general purpose byte compressor tuned for prediction residuals.
//!
//! Pipeline: zero-run tokenisation (RLE0) splits the input into a literal/token stream
//! and a run-length stream; each stream is then entropy coded with a static order-0
//! rANS coder (interleaved x2 for speed). Encode/decode run at hundreds of MB/s which
//! is what makes real-time lossless screen recording possible on slow machines.

const SCALE_BITS: u32 = 12;
const SCALE: u32 = 1 << SCALE_BITS;
const RANS_L: u32 = 1 << 23;

// ---------- varints ----------
pub fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

pub fn get_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    let mut shift = 0;
    loop {
        let b = *data.get(*pos)?;
        *pos += 1;
        v |= ((b & 0x7F) as u64) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
        if shift > 63 {
            return None;
        }
    }
}

// ---------- frequency tables ----------
fn normalize(hist: &[u32; 256], total: usize) -> [u32; 256] {
    let mut freq = [0u32; 256];
    if total == 0 {
        return freq;
    }
    let mut sum = 0u32;
    let mut maxi = 0;
    for i in 0..256 {
        if hist[i] > 0 {
            let f = ((hist[i] as u64 * SCALE as u64) / total as u64).max(1) as u32;
            freq[i] = f;
            sum += f;
            if hist[i] > hist[maxi] {
                maxi = i;
            }
        }
    }
    // fix rounding so the total is exactly SCALE
    if sum > SCALE {
        let mut excess = sum - SCALE;
        // take from the biggest symbols first
        while excess > 0 {
            let best = (0..256).max_by_key(|&i| freq[i]).unwrap_or(0);
            let take = excess.min(freq[best].saturating_sub(1)).min((freq[best] / 8).max(1));
            if take == 0 {
                break;
            }
            freq[best] -= take;
            excess -= take;
        }
    } else if sum < SCALE {
        freq[maxi] += SCALE - sum;
    }
    freq
}

fn write_table(out: &mut Vec<u8>, freq: &[u32; 256]) {
    // presence bitmap then varint frequencies
    let mut bitmap = [0u8; 32];
    for i in 0..256 {
        if freq[i] > 0 {
            bitmap[i >> 3] |= 1 << (i & 7);
        }
    }
    out.extend_from_slice(&bitmap);
    for f in freq.iter().copied().filter(|&f| f > 0) {
        put_varint(out, f as u64);
    }
}

fn read_table(data: &[u8], pos: &mut usize) -> Option<[u32; 256]> {
    let bitmap = data.get(*pos..*pos + 32)?;
    let bitmap: [u8; 32] = bitmap.try_into().ok()?;
    *pos += 32;
    let mut freq = [0u32; 256];
    let mut sum = 0u32;
    for i in 0..256 {
        if bitmap[i >> 3] & (1 << (i & 7)) != 0 {
            freq[i] = get_varint(data, pos)? as u32;
            sum += freq[i];
        }
    }
    if sum != SCALE {
        return None;
    }
    Some(freq)
}

// ---------- rANS core (2-way interleaved) ----------
fn rans_encode(src: &[u8], out: &mut Vec<u8>) {
    let mut hist = [0u32; 256];
    for &b in src {
        hist[b as usize] += 1;
    }
    let freq = normalize(&hist, src.len());
    let mut cum = [0u32; 257];
    for i in 0..256 {
        cum[i + 1] = cum[i] + freq[i];
    }
    write_table(out, &freq);
    put_varint(out, src.len() as u64);

    let mut buf: Vec<u8> = Vec::with_capacity(src.len() / 2 + 16);
    let mut x = [RANS_L, RANS_L];
    // encode in reverse; symbol i uses state i & 1
    for i in (0..src.len()).rev() {
        let s = src[i] as usize;
        let f = freq[s];
        let st = &mut x[i & 1];
        let x_max = ((RANS_L >> SCALE_BITS) << 8) * f;
        while *st >= x_max {
            buf.push(*st as u8);
            *st >>= 8;
        }
        *st = ((*st / f) << SCALE_BITS) + (*st % f) + cum[s];
    }
    for st in [x[1], x[0]] {
        buf.push((st >> 24) as u8);
        buf.push((st >> 16) as u8);
        buf.push((st >> 8) as u8);
        buf.push(st as u8);
    }
    buf.reverse();
    put_varint(out, buf.len() as u64);
    out.extend_from_slice(&buf);
}

fn rans_decode(data: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    let freq = read_table(data, pos)?;
    let n = get_varint(data, pos)? as usize;
    let blen = get_varint(data, pos)? as usize;
    let buf = data.get(*pos..*pos + blen)?;
    *pos += blen;
    let mut cum = [0u32; 257];
    for i in 0..256 {
        cum[i + 1] = cum[i] + freq[i];
    }
    let mut lut = vec![0u8; SCALE as usize];
    for s in 0..256 {
        for j in cum[s]..cum[s + 1] {
            lut[j as usize] = s as u8;
        }
    }
    let mut p = 0usize;
    let rd = |p: &mut usize| -> u32 {
        let b = buf.get(*p).copied().unwrap_or(0);
        *p += 1;
        b as u32
    };
    let mut x = [0u32; 2];
    for st in x.iter_mut() {
        *st = rd(&mut p) | (rd(&mut p) << 8) | (rd(&mut p) << 16) | (rd(&mut p) << 24);
    }
    let mut out = vec![0u8; n];
    for (i, o) in out.iter_mut().enumerate() {
        let st = &mut x[i & 1];
        let slot = *st & (SCALE - 1);
        let s = lut[slot as usize] as usize;
        *o = s as u8;
        *st = freq[s] * (*st >> SCALE_BITS) + slot - cum[s];
        while *st < RANS_L {
            *st = (*st << 8) | rd(&mut p);
        }
    }
    Some(out)
}

// ---------- public API ----------
const MODE_RAW: u8 = 0;
const MODE_RANS: u8 = 1;
const MODE_RLE0_RANS: u8 = 2;
const MODE_ALL_ZERO: u8 = 3;

fn rle0(src: &[u8]) -> (Vec<u8>, Vec<u8>) {
    // tokens: nonzero bytes as-is; 0 = run of zeros, length in `runs` (varint of len-1)
    let mut tokens = Vec::with_capacity(src.len() / 2);
    let mut runs = Vec::new();
    let mut i = 0;
    while i < src.len() {
        if src[i] == 0 {
            let start = i;
            while i < src.len() && src[i] == 0 {
                i += 1;
            }
            tokens.push(0);
            put_varint(&mut runs, (i - start - 1) as u64);
        } else {
            tokens.push(src[i]);
            i += 1;
        }
    }
    (tokens, runs)
}

/// Compress a byte buffer. Picks the best of raw / rANS / RLE0+rANS automatically.
pub fn compress(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() / 3 + 64);
    put_varint(&mut out, src.len() as u64);
    if src.is_empty() {
        out.push(MODE_ALL_ZERO);
        return out;
    }
    if src.iter().all(|&b| b == 0) {
        out.push(MODE_ALL_ZERO);
        return out;
    }
    if src.len() < 48 {
        out.push(MODE_RAW);
        out.extend_from_slice(src);
        return out;
    }
    let zeros = src.iter().filter(|&&b| b == 0).count();
    let mut body = Vec::new();
    let mode = if zeros * 4 > src.len() {
        let (tokens, runs) = rle0(src);
        rans_encode(&tokens, &mut body);
        rans_encode(&runs, &mut body);
        MODE_RLE0_RANS
    } else {
        rans_encode(src, &mut body);
        MODE_RANS
    };
    if body.len() >= src.len() {
        out.push(MODE_RAW);
        out.extend_from_slice(src);
    } else {
        out.push(mode);
        out.extend_from_slice(&body);
    }
    out
}

pub fn decompress(data: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0;
    decompress_at(data, &mut pos)
}

pub fn decompress_at(data: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    let n = get_varint(data, pos)? as usize;
    let mode = *data.get(*pos)?;
    *pos += 1;
    match mode {
        MODE_ALL_ZERO => Some(vec![0u8; n]),
        MODE_RAW => {
            let v = data.get(*pos..*pos + n)?.to_vec();
            *pos += n;
            Some(v)
        }
        MODE_RANS => {
            let v = rans_decode(data, pos)?;
            (v.len() == n).then_some(v)
        }
        MODE_RLE0_RANS => {
            let tokens = rans_decode(data, pos)?;
            let runs = rans_decode(data, pos)?;
            let mut out = Vec::with_capacity(n);
            let mut rp = 0;
            for t in tokens {
                if t == 0 {
                    let len = get_varint(&runs, &mut rp)? as usize + 1;
                    out.resize(out.len() + len, 0);
                } else {
                    out.push(t);
                }
            }
            (out.len() == n).then_some(out)
        }
        _ => None,
    }
}

/// Size-prefixed compressed block (for concatenating several blocks).
pub fn compress_into(out: &mut Vec<u8>, src: &[u8]) {
    let c = compress(src);
    put_varint(out, c.len() as u64);
    out.extend_from_slice(&c);
}

pub fn decompress_from(data: &[u8], pos: &mut usize) -> Option<Vec<u8>> {
    let len = get_varint(data, pos)? as usize;
    let block = data.get(*pos..*pos + len)?;
    *pos += len;
    decompress(block)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let mut v = Vec::new();
        for i in 0..100000u32 {
            v.push(if i % 7 < 4 { 0 } else { (i.wrapping_mul(2654435761) >> 27) as u8 });
        }
        for src in [v.clone(), vec![], vec![0; 1000], (0..=255u8).collect::<Vec<_>>(), vec![5u8; 100]] {
            let c = compress(&src);
            assert_eq!(decompress(&c).unwrap(), src);
        }
    }
}
