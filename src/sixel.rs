//! Minimal sixel encoder. icy_sixel slows down superlinearly with the
//! colours in use (32 grays: ~1.2 s per frame on a low-end CPU) and always
//! builds an adaptive palette; this one quantizes to a fixed palette and is
//! linear in the pixel count.

use std::fmt::Write;

/// 4x4 Bayer matrix, values 0..16, for ordered dithering.
const BAYER: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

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

/// Steps per channel of the colour cube (6^3 = 216 colours).
const CUBE: usize = 6;

/// Encode packed RGB (row-major, `w` x `h`) against a fixed 6x6x6 colour
/// cube with ordered dithering. Cheaper than an adaptive palette and stable
/// between frames, so pans do not shimmer.
pub fn encode_rgb(pixels: &[u8], w: usize, h: usize) -> String {
    debug_assert_eq!(pixels.len(), w * h * 3);
    let top = (CUBE - 1) as i32;
    // Spread one quantization step (255 / top) over the 16 Bayer thresholds;
    // lut[threshold][value] is the cube level, so no division per pixel.
    let step = 255 / top;
    let mut lut = [[0u8; 256]; 16];
    for (b, row) in lut.iter_mut().enumerate() {
        let t = (b as i32 * 2 - 15) * step / 32;
        for (v, slot) in row.iter_mut().enumerate() {
            *slot = (((v as i32 + t).clamp(0, 255) * top + 127) / 255) as u8;
        }
    }
    let mut indices = vec![0u8; w * h];
    for (y, (row, out)) in pixels.chunks_exact(w * 3).zip(indices.chunks_exact_mut(w)).enumerate() {
        let bayer = &BAYER[y & 3];
        for (x, (p, slot)) in row.as_chunks::<3>().0.iter().zip(out.iter_mut()).enumerate() {
            let q = &lut[bayer[x & 3] as usize];
            let (r, g, b) = (q[p[0] as usize], q[p[1] as usize], q[p[2] as usize]);
            *slot = r * CUBE as u8 * CUBE as u8 + g * CUBE as u8 + b;
        }
    }
    let palette: Vec<[u8; 3]> = (0..CUBE * CUBE * CUBE)
        .map(|i| {
            let c = |v: usize| (v * 255 / (CUBE - 1)) as u8;
            [c(i / (CUBE * CUBE)), c(i / CUBE % CUBE), c(i % CUBE)]
        })
        .collect();
    encode_indexed(&indices, w, h, &palette)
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
    fn rgb_flat_colours_hit_the_cube_exactly() {
        let (w, h) = (16, 8);
        // Pure red, white, black and a cube-exact blue-green: no dither shift.
        let colours: [[u8; 3]; 4] = [[255, 0, 0], [255, 255, 255], [0, 0, 0], [0, 102, 153]];
        let pixels: Vec<u8> = (0..w * h).flat_map(|i| colours[i % 4]).collect();
        let (img, pal) = decode(&encode_rgb(&pixels, w, h), w, h);
        for (i, &idx) in img.iter().enumerate() {
            let [r, g, b] = colours[i % 4];
            let pct = |v: u8| (v as u32 * 100 + 127) / 255;
            assert_eq!(pal[idx as usize].1, [pct(r), pct(g), pct(b)], "pixel {i}");
        }
    }

    #[test]
    fn long_runs_are_compressed() {
        let pixels = vec![255u8; 600 * 6];
        let data = encode_gray(&pixels, 600, 6, 16);
        assert!(data.contains("#15!600~"), "{data}");
    }
}
