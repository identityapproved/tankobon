//! Separable area-average resampling on packed 8-bit pixels. Each output
//! pixel is the exact coverage-weighted mean of the source pixels under it,
//! like `imageops::thumbnail`, but with precomputed fixed-point taps and a
//! row-at-a-time vertical pass the compiler can vectorize.

const SHIFT: u32 = 14;
const ONE: u32 = 1 << SHIFT;

/// Taps for scaling `src` samples to `dst`: per output sample, its first
/// source index and weights summing to `ONE`.
fn taps(src: usize, dst: usize) -> Vec<(usize, Vec<u32>)> {
    let scale = src as f64 / dst as f64;
    (0..dst)
        .map(|i| {
            // Upscaling: cover at least one source sample, centred.
            let (a, b) = if scale >= 1.0 {
                (i as f64 * scale, (i + 1) as f64 * scale)
            } else {
                let c = (i as f64 + 0.5) * scale;
                ((c - 0.5).max(0.0), (c + 0.5).min(src as f64))
            };
            let first = (a.floor() as usize).min(src - 1);
            let last = (b.ceil() as usize).clamp(first + 1, src);
            let span = b - a;
            let mut w: Vec<u32> = (first..last)
                .map(|j| {
                    let lo = a.max(j as f64);
                    let hi = b.min(j as f64 + 1.0);
                    ((hi - lo).max(0.0) / span * ONE as f64).round() as u32
                })
                .collect();
            // Make the weights sum to exactly ONE so flat areas stay flat.
            let sum: u32 = w.iter().sum();
            let big = (0..w.len()).max_by_key(|&k| w[k]).unwrap();
            w[big] = (w[big] + ONE).saturating_sub(sum);
            (first, w)
        })
        .collect()
}

/// Resize `src` (`sw` x `sh`, `C` channels) to `w` x `h`.
pub fn area<const C: usize>(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    debug_assert_eq!(src.len(), sw * sh * C);
    let (w, h) = (w.max(1), h.max(1));
    let row = sw * C;

    // Vertical first: full source rows, contiguous, cheap per tap.
    let mut mid = vec![0u8; row * h];
    let mut acc = vec![0u32; row];
    for ((first, weights), out) in taps(sh, h).iter().zip(mid.chunks_exact_mut(row)) {
        acc.fill(ONE / 2);
        for (k, &wt) in weights.iter().enumerate() {
            let line = &src[(first + k) * row..(first + k + 1) * row];
            for (a, &v) in acc.iter_mut().zip(line) {
                *a += v as u32 * wt;
            }
        }
        for (o, &a) in out.iter_mut().zip(&acc) {
            *o = (a >> SHIFT) as u8;
        }
    }

    let hx = taps(sw, w);
    let mut out = vec![0u8; w * h * C];
    for (line, dst) in mid.chunks_exact(row).zip(out.chunks_exact_mut(w * C)) {
        for ((first, weights), px) in hx.iter().zip(dst.as_chunks_mut::<C>().0) {
            let mut sum = [ONE / 2; C];
            for (k, &wt) in weights.iter().enumerate() {
                let s = &line[(first + k) * C..(first + k + 1) * C];
                for ch in 0..C {
                    sum[ch] += s[ch] as u32 * wt;
                }
            }
            for ch in 0..C {
                px[ch] = (sum[ch] >> SHIFT) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_stays_flat() {
        for (sw, sh, w, h) in [(37, 23, 10, 7), (10, 7, 37, 23), (3380, 9, 1800, 4)] {
            let src = vec![200u8; sw * sh * 3];
            assert!(area::<3>(&src, sw, sh, w, h).iter().all(|&v| v == 200));
        }
    }

    #[test]
    fn halving_averages_blocks() {
        // 4x2 gray: [0 100 | 50 50] / [200 100 | 50 250] -> [100, 100]
        let src = [0, 100, 50, 50, 200, 100, 50, 250];
        assert_eq!(area::<1>(&src, 4, 2, 2, 1), vec![100, 100]);
    }

    #[test]
    fn taps_cover_source() {
        for (s, d) in [(4800, 1000), (1000, 4800), (7, 3), (3, 7), (5, 5)] {
            for (first, w) in taps(s, d) {
                assert!(first + w.len() <= s);
                assert_eq!(w.iter().sum::<u32>(), ONE);
            }
        }
    }
}
