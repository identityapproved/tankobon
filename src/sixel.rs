//! Minimal sixel encoder. icy_sixel slows down superlinearly with the
//! colours in use (32 grays: ~1.2 s per frame on a low-end CPU) and builds
//! its palette per frame; this one uses a gray ramp or one palette per page
//! and is linear in the pixel count.

use std::fmt::Write;

/// Encode 8-bit gray (row-major, `w` x `h`) quantized to `levels` evenly
/// spaced grays.
pub fn encode_gray(pixels: &[u8], w: usize, h: usize, levels: u16) -> String {
    let levels = levels.clamp(2, 256) as usize;
    let top = levels - 1;
    debug_assert_eq!(pixels.len(), w * h);
    let mut lut = [0u8; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        *slot = ((v * top + 127) / 255) as u8;
    }
    let indices: Vec<u8> = pixels.iter().map(|&v| lut[v as usize]).collect();
    let palette: Vec<[u8; 3]> = (0..levels)
        .map(|i| [(i * 255 / top) as u8; 3])
        .collect();
    encode_indexed(&indices, w, h, &palette)
}

/// Bits kept per channel when building and looking up a palette.
const BITS: u32 = 5;
const SIDE: usize = 1 << BITS;

/// A page's colour palette (median cut, at most 256 entries) plus a lazily
/// filled lookup from 5-bit RGB to the nearest entry.
pub struct Palette {
    colors: Vec<[u8; 3]>,
    lut: Vec<u16>,
}

const UNSET: u16 = u16::MAX;

fn bin(r: u8, g: u8, b: u8) -> usize {
    let s = 8 - BITS;
    ((r as usize >> s) << (2 * BITS)) | ((g as usize >> s) << BITS) | (b as usize >> s)
}

fn bin_center(i: usize) -> [u32; 3] {
    let step = 1u32 << (8 - BITS);
    let c = |v: usize| (v % SIDE) as u32 * step + step / 2;
    [c(i >> (2 * BITS)), c(i >> BITS), c(i)]
}

impl Palette {
    /// Median-cut palette of up to `max` colours from packed RGB, sampling
    /// about `samples` pixels. Built from the whole page, so every window of
    /// it shares one palette and pans do not shift colours.
    pub fn new(pixels: &[u8], max: usize, samples: usize) -> Self {
        let n = pixels.len() / 3;
        let stride = (n / samples.max(1)).max(1);
        let mut hist = vec![0u32; SIDE * SIDE * SIDE];
        for p in pixels.as_chunks::<3>().0.iter().step_by(stride) {
            hist[bin(p[0], p[1], p[2])] += 1;
        }
        let mut bins: Vec<(usize, u32)> = hist
            .iter()
            .enumerate()
            .filter(|(_, c)| **c > 0)
            .map(|(i, &c)| (i, c))
            .collect();

        // Boxes are ranges of `bins`; split the one with the most pixels times
        // widest channel extent at its pixel-weighted median.
        let mut boxes: Vec<std::ops::Range<usize>> = Vec::new();
        boxes.push(0..bins.len());
        while boxes.len() < max.clamp(1, 256) {
            let extent = |r: &std::ops::Range<usize>, ch: usize| {
                let it = bins[r.clone()].iter().map(|b| bin_center(b.0)[ch]);
                it.clone().max().unwrap_or(0) - it.min().unwrap_or(0)
            };
            let Some((k, ch)) = boxes
                .iter()
                .enumerate()
                .filter(|(_, r)| r.len() > 1)
                .map(|(k, r)| {
                    let ch = (0..3).max_by_key(|&c| extent(r, c)).unwrap();
                    let count: u64 = bins[r.clone()].iter().map(|b| b.1 as u64).sum();
                    (k, ch, count * extent(r, ch) as u64)
                })
                .max_by_key(|t| t.2)
                .map(|t| (t.0, t.1))
            else {
                break;
            };
            let r = boxes[k].clone();
            bins[r.clone()].sort_unstable_by_key(|b| bin_center(b.0)[ch]);
            let total: u64 = bins[r.clone()].iter().map(|b| b.1 as u64).sum();
            let mut acc = 0u64;
            let mut cut = r.start + 1;
            for (i, b) in bins[r.clone()].iter().enumerate() {
                acc += b.1 as u64;
                if acc * 2 >= total {
                    cut = (r.start + i + 1).clamp(r.start + 1, r.end - 1);
                    break;
                }
            }
            boxes[k] = r.start..cut;
            boxes.push(cut..r.end);
        }

        let mut colors: Vec<[u8; 3]> = boxes
            .iter()
            .map(|r| {
                let mut sum = [0u64; 3];
                let mut count = 0u64;
                for &(i, c) in &bins[r.clone()] {
                    let ctr = bin_center(i);
                    (0..3).for_each(|ch| sum[ch] += ctr[ch] as u64 * c as u64);
                    count += c as u64;
                }
                sum.map(|v| (v / count.max(1)) as u8)
            })
            .collect();
        if colors.is_empty() {
            colors.push([0, 0, 0]);
        }
        Palette {
            colors,
            lut: vec![UNSET; SIDE * SIDE * SIDE],
        }
    }

    fn index(&mut self, r: u8, g: u8, b: u8) -> u8 {
        let k = bin(r, g, b);
        if self.lut[k] == UNSET {
            let c = bin_center(k).map(|v| v as i32);
            let d = |p: &[u8; 3]| {
                let e = |ch: usize| p[ch] as i32 - c[ch];
                // Rough luma weighting: green errors show most, blue least.
                3 * e(0) * e(0) + 4 * e(1) * e(1) + 2 * e(2) * e(2)
            };
            let best = (0..self.colors.len()).min_by_key(|&i| d(&self.colors[i])).unwrap();
            self.lut[k] = best as u16;
        }
        self.lut[k] as u8
    }
}

/// Encode packed RGB (row-major, `w` x `h`) against `palette`, without
/// dithering: flat areas stay flat instead of showing a pattern.
pub fn encode_rgb(pixels: &[u8], w: usize, h: usize, palette: &mut Palette) -> String {
    debug_assert_eq!(pixels.len(), w * h * 3);
    let indices: Vec<u8> = pixels
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| palette.index(p[0], p[1], p[2]))
        .collect();
    let colors = palette.colors.clone();
    encode_indexed(&indices, w, h, &colors)
}

/// Encode palette `indices` (row-major, `w` x `h`). Each 6-row band is
/// gathered per colour in one pass, so the cost does not grow with the
/// palette size.
pub fn encode_indexed(indices: &[u8], w: usize, h: usize, palette: &[[u8; 3]]) -> String {
    debug_assert_eq!(indices.len(), w * h);
    debug_assert!(palette.len() <= 256);
    let mut out = String::with_capacity(w * h / 2);
    // P2=1: pixels not painted keep the background (all are painted here).
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{w};{h}");
    for (i, [r, g, b]) in palette.iter().enumerate() {
        let pct = |v: u8| (v as u32 * 100 + 127) / 255;
        let _ = write!(out, "#{i};2;{};{};{}", pct(*r), pct(*g), pct(*b));
    }

    // Per colour: (column, six-pixel bit mask) for this band, in column order.
    let mut cols: Vec<Vec<(u32, u8)>> = vec![Vec::new(); palette.len()];
    let mut used: Vec<u8> = Vec::new();
    for y0 in (0..h).step_by(6) {
        let rows = (h - y0).min(6);
        for x in 0..w {
            for r in 0..rows {
                let c = indices[(y0 + r) * w + x];
                let list = &mut cols[c as usize];
                match list.last_mut() {
                    Some((lx, bits)) if *lx == x as u32 => *bits |= 1 << r,
                    _ => {
                        if list.is_empty() {
                            used.push(c);
                        }
                        list.push((x as u32, 1 << r));
                    }
                }
            }
        }

        // Ascending order keeps the output deterministic.
        used.sort_unstable();
        for (n, &c) in used.iter().enumerate() {
            if n > 0 {
                out.push('$');
            }
            let _ = write!(out, "#{c}");
            let mut run = Run::default();
            let mut next_x = 0u32;
            for &(x, bits) in &cols[c as usize] {
                if x > next_x {
                    run.push(&mut out, b'?', (x - next_x) as usize);
                }
                run.push(&mut out, 63 + bits, 1);
                next_x = x + 1;
            }
            run.flush(&mut out);
            cols[c as usize].clear();
        }
        used.clear();
        out.push('-');
    }
    out.push_str("\x1b\\");
    out
}

/// Run-length state for one colour row: `!n<c>` once a run reaches 4.
#[derive(Default)]
struct Run {
    ch: u8,
    len: usize,
}

impl Run {
    fn push(&mut self, out: &mut String, ch: u8, len: usize) {
        if ch != self.ch {
            self.flush(out);
            self.ch = ch;
        }
        self.len += len;
    }

    fn flush(&mut self, out: &mut String) {
        match self.len {
            0 => {}
            1..=3 => (0..self.len).for_each(|_| out.push(self.ch as char)),
            n => {
                let _ = write!(out, "!{n}{}", self.ch as char);
            }
        }
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode our own subset of sixel back to palette indices (unpainted
    /// pixels stay `u16::MAX`) plus the palette as percent triples.
    fn decode(data: &str, w: usize, h: usize) -> (Vec<u16>, Vec<(u16, [u32; 3])>) {
        let body = data
            .strip_prefix("\x1bP0;1;0q")
            .and_then(|s| s.strip_suffix("\x1b\\"))
            .expect("framing");
        let body = body.split_once(&format!("\"1;1;{w};{h}")).expect("raster").1;
        let mut img = vec![u16::MAX; w * h];
        let mut palette = Vec::new();
        let (mut x, mut y0, mut color) = (0usize, 0usize, 0u16);
        let b = body.as_bytes();
        let mut i = 0;
        let num = |i: &mut usize| {
            let start = *i;
            while *i < b.len() && b[*i].is_ascii_digit() {
                *i += 1;
            }
            body[start..*i].parse::<u32>().unwrap()
        };
        while i < b.len() {
            match b[i] {
                b'#' => {
                    i += 1;
                    color = num(&mut i) as u16;
                    if b.get(i) == Some(&b';') {
                        i += 3; // ";2;"
                        let r = num(&mut i);
                        i += 1;
                        let g = num(&mut i);
                        i += 1;
                        let bl = num(&mut i);
                        palette.push((color, [r, g, bl]));
                    }
                }
                b'$' => {
                    x = 0;
                    i += 1;
                }
                b'-' => {
                    x = 0;
                    y0 += 6;
                    i += 1;
                }
                b'!' => {
                    i += 1;
                    let n = num(&mut i) as usize;
                    let bits = b[i] - 63;
                    for _ in 0..n {
                        paint(&mut img, w, h, x, y0, bits, color);
                        x += 1;
                    }
                    i += 1;
                }
                c @ 63..=126 => {
                    paint(&mut img, w, h, x, y0, c - 63, color);
                    x += 1;
                    i += 1;
                }
                other => panic!("unexpected byte {other}"),
            }
        }
        (img, palette)
    }

    fn paint(img: &mut [u16], w: usize, h: usize, x: usize, y0: usize, bits: u8, color: u16) {
        for r in 0..6 {
            if bits & (1 << r) != 0 && y0 + r < h {
                assert!(x < w, "column {x} past width {w}");
                assert_eq!(img[(y0 + r) * w + x], u16::MAX, "pixel painted twice");
                img[(y0 + r) * w + x] = color;
            }
        }
    }

    #[test]
    fn gray_round_trips_every_pixel() {
        let (w, h) = (37, 23); // odd sizes: partial last band, ragged runs
        let pixels: Vec<u8> = (0..w * h)
            .map(|i| match i % 7 {
                0 => 0,
                1 | 2 => 255,
                _ => ((i * 31) % 256) as u8,
            })
            .collect();
        let levels = 32;
        let data = encode_gray(&pixels, w, h, levels);
        let (img, palette) = decode(&data, w, h);
        let top = levels as usize - 1;
        for (i, (&got, &src)) in img.iter().zip(&pixels).enumerate() {
            assert_eq!(got as usize, (src as usize * top + 127) / 255, "pixel {i}");
        }
        assert_eq!(palette.len(), levels as usize);
        assert_eq!(palette[0], (0, [0, 0, 0]));
        assert_eq!(palette[top], (top as u16, [100, 100, 100]));
    }

    #[test]
    fn indexed_round_trips_full_palette() {
        let (w, h) = (300, 13);
        let palette: Vec<[u8; 3]> = (0..=255u8).map(|i| [i, 255 - i, i / 2]).collect();
        let indices: Vec<u8> = (0..w * h).map(|i| ((i * 7919) % 256) as u8).collect();
        let (img, pal) = decode(&encode_indexed(&indices, w, h, &palette), w, h);
        assert!(img.iter().zip(&indices).all(|(&a, &b)| a == b as u16));
        assert_eq!(pal.len(), 256);
        assert_eq!(pal[255], (255, [100, 0, 50]));
    }

    #[test]
    fn rgb_flat_colours_map_to_themselves() {
        let (w, h) = (16, 8);
        let colours: [[u8; 3]; 4] = [[255, 0, 0], [255, 255, 255], [0, 0, 0], [232, 120, 88]];
        let pixels: Vec<u8> = (0..w * h).flat_map(|i| colours[i % 4]).collect();
        let mut palette = Palette::new(&pixels, 256, 10_000);
        let (img, pal) = decode(&encode_rgb(&pixels, w, h, &mut palette), w, h);
        let pct = |v: u8| (v as i32 * 100 + 127) / 255;
        for (i, &idx) in img.iter().enumerate() {
            let got = pal[idx as usize].1;
            for ch in 0..3 {
                // Within one 5-bit bin of the source colour.
                assert!((got[ch] as i32 - pct(colours[i % 4][ch])).abs() <= 3, "pixel {i}: {got:?}");
            }
        }
        // A flat area is one palette entry: no dither pattern.
        assert!(img.chunks(4).all(|c| c == &img[..4]));
    }

    #[test]
    fn palette_caps_at_max() {
        let pixels: Vec<u8> = (0..300_000u32).flat_map(|i| [(i * 7) as u8, (i * 13) as u8, (i >> 5) as u8]).collect();
        let p = Palette::new(&pixels, 256, 50_000);
        assert!(p.colors.len() <= 256 && p.colors.len() > 200);
    }

    #[test]
    fn long_runs_are_compressed() {
        let pixels = vec![255u8; 600 * 6];
        let data = encode_gray(&pixels, 600, 6, 16);
        assert!(data.contains("#15!600~"), "{data}");
    }
}
