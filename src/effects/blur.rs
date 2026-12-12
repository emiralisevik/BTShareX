use rayon::prelude::*;

// Separable sliding sums. Vertical passes stream contiguous rows in independent bands.
// N=1 blurs only coverage for shadows, N=4 blurs premultiplied RGBA for photographs.
pub(super) fn boxes<const N: usize>(data: &mut [u8], w: usize, h: usize, radii: &[usize]) {
    if w == 0 || h == 0 || radii.iter().all(|&r| r == 0) {
        return;
    }
    let stride = w * N;
    let mut temp = vec![0; data.len()];
    for &r in radii.iter().filter(|&&r| r > 0) {
        let n = (r * 2 + 1) as u32;
        temp.par_chunks_mut(stride)
            .zip(data.par_chunks(stride))
            .for_each(|(dst, src)| {
                let mut sum = [0u32; N];
                for k in 0..N {
                    sum[k] = u32::from(src[k]) * (r as u32 + 1);
                }
                for i in 1..=r {
                    let j = i.min(w - 1) * N;
                    for k in 0..N {
                        sum[k] += u32::from(src[j + k]);
                    }
                }
                for x in 0..w {
                    let lo = x.saturating_sub(r) * N;
                    let hi = (x + r + 1).min(w - 1) * N;
                    for k in 0..N {
                        dst[x * N + k] = ((sum[k] + n / 2) / n) as u8;
                        sum[k] = sum[k] + u32::from(src[hi + k]) - u32::from(src[lo + k]);
                    }
                }
            });
        let band = (r * 2).max(64).min(h);
        data.par_chunks_mut(stride * band)
            .enumerate()
            .for_each(|(b, dst)| {
                let start = b * band;
                let mut sum = vec![0u32; stride];
                for i in 0..=2 * r {
                    let row = (start + i).saturating_sub(r).min(h - 1) * stride;
                    for (s, &v) in sum.iter_mut().zip(&temp[row..row + stride]) {
                        *s += u32::from(v);
                    }
                }
                for (j, out) in dst.chunks_exact_mut(stride).enumerate() {
                    let y = start + j;
                    let lo = y.saturating_sub(r) * stride;
                    let hi = (y + r + 1).min(h - 1) * stride;
                    for (((pixel, s), &add), &sub) in out
                        .iter_mut()
                        .zip(&mut sum)
                        .zip(&temp[hi..hi + stride])
                        .zip(&temp[lo..lo + stride])
                    {
                        *pixel = ((*s + n / 2) / n) as u8;
                        *s = *s + u32::from(add) - u32::from(sub);
                    }
                }
            });
    }
}
pub(super) fn gaussian_radii(radius: u32) -> [usize; 3] {
    let r = radius.min(512) as usize;
    [r / 3, (r + 1) / 3, (r + 2) / 3]
}
