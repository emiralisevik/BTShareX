//! Adaptive binary range coder (carry-less "LZMA style" arithmetic coder) and the
//! residual binarisation models built on top of it. Used by the BTI still-image codec.
//!
//! Every value is coded as a sequence of binary decisions whose probabilities adapt
//! as data is coded, so no frequency tables have to be stored in the file.

const PROB_BITS: u32 = 12;
const PROB_INIT: u16 = 1 << (PROB_BITS - 1);
const TOP: u32 = 1 << 24;

#[derive(Clone, Copy)]
pub struct Bit(u16);

impl Default for Bit {
    fn default() -> Self {
        Bit(PROB_INIT)
    }
}

/// Two-speed probability: a fast and a slow estimator mixed together. Adapts quickly
/// to new statistics but stays precise on stationary data.
#[derive(Clone, Copy)]
pub struct Bit2 {
    fast: u16,
    slow: u16,
}

impl Default for Bit2 {
    fn default() -> Self {
        Bit2 { fast: PROB_INIT, slow: PROB_INIT }
    }
}

impl Bit2 {
    #[inline]
    fn p(&self) -> u32 {
        let p = (self.fast as u32 + self.slow as u32) >> 1;
        p.clamp(31, (1 << PROB_BITS) - 31)
    }
    #[inline]
    fn update(&mut self, bit: u32) {
        if bit == 0 {
            self.fast += ((1 << PROB_BITS) - self.fast) >> 4;
            self.slow += ((1 << PROB_BITS) - self.slow) >> 7;
        } else {
            self.fast -= self.fast >> 4;
            self.slow -= self.slow >> 7;
        }
    }
}

pub struct Encoder {
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
    pub out: Vec<u8>,
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoder {
    pub fn new() -> Self {
        Encoder { low: 0, range: 0xFFFF_FFFF, cache: 0, cache_size: 1, out: Vec::new() }
    }

    #[inline]
    fn shift_low(&mut self) {
        if (self.low as u32) < 0xFF00_0000 || (self.low >> 32) != 0 {
            let carry = (self.low >> 32) as u8;
            let mut temp = self.cache;
            loop {
                self.out.push(temp.wrapping_add(carry));
                temp = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
        }
        self.cache_size += 1;
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    #[inline]
    fn code(&mut self, p: u32, bit: u32) {
        let bound = (self.range >> PROB_BITS) * p;
        if bit == 0 {
            self.range = bound;
        } else {
            self.low += bound as u64;
            self.range -= bound;
        }
        while self.range < TOP {
            self.range <<= 8;
            self.shift_low();
        }
    }

    #[inline]
    pub fn bit(&mut self, m: &mut Bit, bit: u32) {
        let p = m.0 as u32;
        self.code(p, bit);
        if bit == 0 {
            m.0 += ((1 << PROB_BITS) - m.0) >> 5;
        } else {
            m.0 -= m.0 >> 5;
        }
    }

    #[inline]
    pub fn bit2(&mut self, m: &mut Bit2, bit: u32) {
        let p = m.p();
        self.code(p, bit);
        m.update(bit);
    }

    /// Equiprobable bits (no model).
    pub fn direct(&mut self, value: u32, nbits: u32) {
        for i in (0..nbits).rev() {
            self.code(1 << (PROB_BITS - 1), (value >> i) & 1);
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.out
    }
}

pub struct Decoder<'a> {
    range: u32,
    code: u32,
    data: &'a [u8],
    pos: usize,
}

impl<'a> Decoder<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        let mut d = Decoder { range: 0xFFFF_FFFF, code: 0, data, pos: 0 };
        for _ in 0..5 {
            d.code = (d.code << 8) | d.next() as u32;
        }
        d
    }

    #[inline]
    fn next(&mut self) -> u8 {
        let b = self.data.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        b
    }

    #[inline]
    fn decode(&mut self, p: u32) -> u32 {
        let bound = (self.range >> PROB_BITS) * p;
        let bit = if self.code < bound {
            self.range = bound;
            0
        } else {
            self.code -= bound;
            self.range -= bound;
            1
        };
        while self.range < TOP {
            self.range <<= 8;
            self.code = (self.code << 8) | self.next() as u32;
        }
        bit
    }

    #[inline]
    pub fn bit(&mut self, m: &mut Bit) -> u32 {
        let bit = self.decode(m.0 as u32);
        if bit == 0 {
            m.0 += ((1 << PROB_BITS) - m.0) >> 5;
        } else {
            m.0 -= m.0 >> 5;
        }
        bit
    }

    #[inline]
    pub fn bit2(&mut self, m: &mut Bit2) -> u32 {
        let bit = self.decode(m.p());
        m.update(bit);
        bit
    }

    pub fn direct(&mut self, nbits: u32) -> u32 {
        let mut v = 0;
        for _ in 0..nbits {
            v = (v << 1) | self.decode(1 << (PROB_BITS - 1));
        }
        v
    }
}

/// Adaptive model for a non-negative integer up to 2^MAXE, coded as
/// zero-flag, Elias-gamma style exponent (unary) and mantissa bits.
/// The top two mantissa bits are context modelled per exponent, the rest share models.
pub const MAXE: usize = 12;

#[derive(Clone)]
pub struct UIntModel {
    zero: Bit2,
    exp: [Bit2; MAXE],
    mant_hi: [[Bit2; 4]; MAXE],
    mant_lo: [Bit; MAXE],
}

impl Default for UIntModel {
    fn default() -> Self {
        UIntModel { zero: Bit2::default(), exp: [Bit2::default(); MAXE], mant_hi: [[Bit2::default(); 4]; MAXE], mant_lo: [Bit::default(); MAXE] }
    }
}

impl UIntModel {
    #[inline]
    pub fn encode(&mut self, enc: &mut Encoder, v: u32) {
        if v == 0 {
            enc.bit2(&mut self.zero, 0);
            return;
        }
        enc.bit2(&mut self.zero, 1);
        let e = 31 - v.leading_zeros(); // v >= 1 → e in 0..
        let e = e as usize;
        for i in 0..e {
            enc.bit2(&mut self.exp[i], 1);
        }
        if e < MAXE - 1 {
            enc.bit2(&mut self.exp[e], 0);
        }
        // mantissa: bits e-1 .. 0
        let mut ctx = 1usize;
        for j in (0..e).rev() {
            let b = (v >> j) & 1;
            if e - j <= 2 {
                enc.bit2(&mut self.mant_hi[e][ctx & 3], b);
                ctx = (ctx << 1) | b as usize;
            } else {
                enc.bit(&mut self.mant_lo[j], b);
            }
        }
    }

    #[inline]
    pub fn decode(&mut self, dec: &mut Decoder) -> u32 {
        if dec.bit2(&mut self.zero) == 0 {
            return 0;
        }
        let mut e = 0usize;
        while e < MAXE - 1 && dec.bit2(&mut self.exp[e]) == 1 {
            e += 1;
        }
        let mut v = 1u32;
        let mut ctx = 1usize;
        for j in (0..e).rev() {
            let b = if e - j <= 2 {
                let b = dec.bit2(&mut self.mant_hi[e][ctx & 3]);
                ctx = (ctx << 1) | b as usize;
                b
            } else {
                dec.bit(&mut self.mant_lo[j])
            };
            v = (v << 1) | b;
        }
        v
    }
}

#[inline]
pub fn zigzag(v: i32) -> u32 {
    ((v << 1) ^ (v >> 31)) as u32
}

#[inline]
pub fn unzigzag(v: u32) -> i32 {
    ((v >> 1) as i32) ^ -((v & 1) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_uint() {
        let vals: Vec<u32> = (0..20000u32).map(|i| i.wrapping_mul(2654435761u32) >> (20 + i % 12)).collect();
        let mut enc = Encoder::new();
        let mut m = vec![UIntModel::default(); 4];
        for (i, &v) in vals.iter().enumerate() {
            m[i % 4].encode(&mut enc, v);
        }
        enc.direct(0xABCDE, 20);
        let data = enc.finish();
        let mut dec = Decoder::new(&data);
        let mut m = vec![UIntModel::default(); 4];
        for (i, &v) in vals.iter().enumerate() {
            assert_eq!(m[i % 4].decode(&mut dec), v);
        }
        assert_eq!(dec.direct(20), 0xABCDE);
    }
}
