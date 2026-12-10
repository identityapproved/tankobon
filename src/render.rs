use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageBuffer, Pixel};
use ratatui::layout::Rect;
use ratatui_image::Resize;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::protocol::sixel::Sixel;

/// Largest pre-scaled page (pixels) the worker keeps in memory.
const PRESCALE_MAX_PIXELS: u64 = 12_000_000;
/// Pre-scale only when the page is at most this many windows big, so the
/// one-off resize at a new zoom level costs a few pans, not dozens.
const PRESCALE_MAX_WINDOWS: u64 = 4;

/// How a page is scaled to the viewport before zoom is applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FitMode {
    /// Scale so the page width fills the viewport width.
    Width,
    /// Scale so the page height fills the viewport height.
    Height,
}

impl FitMode {
    pub fn toggle(self) -> Self {
        match self {
            FitMode::Width => FitMode::Height,
            FitMode::Height => FitMode::Width,
        }
    }

    /// Short tag for the status bar.
    pub fn tag(self) -> &'static str {
        match self {
            FitMode::Width => "W",
            FitMode::Height => "H",
        }
    }
}

/// Speed/quality trade-off for one render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// While keys are arriving: nearest-neighbour upscale.
    Fast,
    /// Once settled: smooth (area-average) upscale.
    Fine,
}

/// Where the visible window sits for one view state, all in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Page size scaled by fit * zoom (the virtual canvas panning moves over).
    pub scaled: (u32, u32),
    /// Pan offset into `scaled`, clamped so the window stays on the page.
    pub off: (i64, i64),
    /// Visible window in `scaled` pixels (viewport clipped to the page).
    pub win: (u32, u32),
    /// Pre-scaled page size after the `render_max_edge` cap.
    pub pre: (u32, u32),
    /// Window offset inside `pre`.
    pub pre_off: (u32, u32),
    /// Pixels actually encoded (window after the cap).
    pub out: (u32, u32),
}

/// Compute the visible window for page `src` in viewport `vp` (both px).
/// `cap` limits the encoded long edge; it scales the whole page so a pan
/// never needs a second resize.
pub fn geometry(
    src: (u32, u32),
    vp: (u32, u32),
    fit: FitMode,
    zoom: f32,
    off: (i64, i64),
    cap: Option<u32>,
) -> Geometry {
    let (w, h) = (src.0.max(1), src.1.max(1));
    let (vw, vh) = (vp.0.max(1), vp.1.max(1));
    let base = match fit {
        FitMode::Width => vw as f32 / w as f32,
        FitMode::Height => vh as f32 / h as f32,
    };
    let scale = (base * zoom).max(f32::MIN_POSITIVE);
    let sw = ((w as f32 * scale).round() as u32).max(1);
    let sh = ((h as f32 * scale).round() as u32).max(1);
    let cw = vw.min(sw);
    let ch = vh.min(sh);
    let ox = off.0.clamp(0, (sw - cw) as i64);
    let oy = off.1.clamp(0, (sh - ch) as i64);

    let long = cw.max(ch);
    let r = match cap {
        Some(c) if long > c.max(1) => c.max(1) as f32 / long as f32,
        _ => 1.0,
    };
    let s = |v: u32| ((v as f32 * r).round() as u32).max(1);
    let pre = (s(sw), s(sh));
    let out = (s(cw).min(pre.0), s(ch).min(pre.1));
    let pre_off = (
        ((ox as f32 * r).round() as u32).min(pre.0 - out.0),
        ((oy as f32 * r).round() as u32).min(pre.1 - out.1),
    );

    Geometry {
        scaled: (sw, sh),
        off: (ox, oy),
        win: (cw, ch),
        pre,
        pre_off,
        out,
    }
}

impl Geometry {
    /// Whether the worker should cache the whole pre-scaled page.
    pub fn prescalable(&self) -> bool {
        let pre = self.pre.0 as u64 * self.pre.1 as u64;
        let out = self.out.0 as u64 * self.out.1 as u64;
        pre <= PRESCALE_MAX_PIXELS && pre <= out * PRESCALE_MAX_WINDOWS
    }

    /// Cells needed to show `out` at font size `font` (w,h px).
    pub fn cells(&self, font: (u16, u16)) -> (u16, u16) {
        (
            self.out.0.div_ceil(font.0.max(1) as u32) as u16,
            self.out.1.div_ceil(font.1.max(1) as u32) as u16,
        )
    }
}

/// True when every sampled pixel has (near) equal channels. JPEG chroma noise
/// on scanned black-and-white pages stays well under the tolerance.
pub fn is_grayscale(img: &DynamicImage) -> bool {
    const TOLERANCE: i16 = 10;
    const SAMPLES_PER_AXIS: u32 = 96;
    if !img.color().has_color() {
        return true;
    }
    let rgb = match img.as_rgb8() {
        Some(rgb) => std::borrow::Cow::Borrowed(rgb),
        None => std::borrow::Cow::Owned(img.to_rgb8()),
    };
    let (w, h) = rgb.dimensions();
    let (sx, sy) = ((w / SAMPLES_PER_AXIS).max(1), (h / SAMPLES_PER_AXIS).max(1));
    (0..h).step_by(sy as usize).all(|y| {
        (0..w).step_by(sx as usize).all(|x| {
            let [r, g, b] = rgb.get_pixel(x, y).0.map(i16::from);
            (r - g).abs() <= TOLERANCE && (g - b).abs() <= TOLERANCE
        })
    })
}

/// One render request: produce the encoded window for `geom` of `source`.
pub struct Job {
    pub source: Arc<DynamicImage>,
    pub geom: Geometry,
    pub quality: Quality,
    pub cells: (u16, u16),
}

/// A finished render. `protocol` is `None` when encoding failed.
pub struct Rendered {
    pub protocol: Option<Protocol>,
    pub cells: (u16, u16),
}

/// Background resize + encode, so the UI thread never blocks on it.
///
/// Only the newest queued job is processed; older ones are dropped unseen, so
/// a burst of pans costs one encode, not one per key.
pub struct Renderer {
    tx: Sender<(u64, Job)>,
    rx: Receiver<(u64, Rendered)>,
    next_id: u64,
    /// Id of the newest submitted job until its result comes back.
    awaiting: Option<u64>,
}

impl Renderer {
    /// `gray_levels`: sixel gray levels for black-and-white pages (default
    /// [`GRAY_LEVELS`]).
    pub fn new(picker: Picker, gray_levels: Option<u16>) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<(u64, Job)>();
        let (res_tx, res_rx) = mpsc::channel::<(u64, Rendered)>();
        let levels = gray_levels.unwrap_or(GRAY_LEVELS).clamp(2, 256);
        thread::spawn(move || worker(picker, levels, job_rx, res_tx));
        Self {
            tx: job_tx,
            rx: res_rx,
            next_id: 0,
            awaiting: None,
        }
    }

    pub fn submit(&mut self, job: Job) {
        let id = self.next_id;
        self.next_id += 1;
        self.awaiting = Some(id);
        let _ = self.tx.send((id, job));
    }

    /// Newest finished render, if any arrived since the last call.
    pub fn take_latest(&mut self) -> Option<Rendered> {
        let mut latest = None;
        while let Ok((id, done)) = self.rx.try_recv() {
            if Some(id) == self.awaiting {
                self.awaiting = None;
            }
            latest = Some(done);
        }
        latest
    }

    /// True while the newest submitted job has not come back yet.
    pub fn busy(&self) -> bool {
        self.awaiting.is_some()
    }
}

/// Cached pre-scaled page. Holding the source `Arc` keeps its address from
/// being reused by a different page while the entry is alive.
struct Prescaled {
    source: Arc<DynamicImage>,
    size: (u32, u32),
    quality: Quality,
    image: DynamicImage,
}

fn worker(picker: Picker, levels: u16, jobs: Receiver<(u64, Job)>, results: Sender<(u64, Rendered)>) {
    let encoder = Encoder {
        picker,
        is_tmux: detect_tmux(&picker),
        gray_levels: levels,
    };
    let mut cache: Option<Prescaled> = None;
    let mut pending: Option<(u64, Job)> = None;
    loop {
        let mut next = match pending.take() {
            Some(job) => job,
            None => match jobs.recv() {
                Ok(job) => job,
                Err(_) => break,
            },
        };
        while let Ok(newer) = jobs.try_recv() {
            next = newer;
        }
        let (id, job) = next;
        let image = compose(&cache, &job);
        let protocol = encoder.encode(image, job.cells, job.quality);
        let done = Rendered {
            protocol,
            cells: job.cells,
        };
        if results.send((id, done)).is_err() {
            break;
        }
        // Only when idle: build the pre-scaled page so the next pan is a crop,
        // without delaying the first frame of a page by the full resize.
        match jobs.try_recv() {
            Ok(newer) => pending = Some(newer),
            Err(TryRecvError::Empty) => warm(&mut cache, &job),
            Err(TryRecvError::Disconnected) => break,
        }
    }
}

/// Picker keeps its tmux flag private; read it back from a 1x1 protocol.
fn detect_tmux(picker: &Picker) -> bool {
    let probe = DynamicImage::new_luma8(1, 1);
    matches!(
        picker.new_protocol(probe, Rect::new(0, 0, 1, 1), Resize::Fit(None)),
        Ok(Protocol::Sixel(Sixel { is_tmux: true, .. }))
    )
}

/// Turns composed windows into terminal protocols.
struct Encoder {
    picker: Picker,
    is_tmux: bool,
    gray_levels: u16,
}

impl Encoder {
    /// Encode `image` for the terminal. Sixel goes through `crate::sixel`
    /// (fixed gray ramp or colour cube) instead of ratatui-image, whose
    /// adaptive-palette Stucki encode takes seconds per frame on slow CPUs.
    fn encode(&self, image: DynamicImage, cells: (u16, u16), quality: Quality) -> Option<Protocol> {
        let area = Rect::new(0, 0, cells.0, cells.1);
        if self.picker.protocol_type() != ProtocolType::Sixel {
            return self.picker.new_protocol(image, area, Resize::Fit(None)).ok();
        }
        let (w, h) = (image.width() as usize, image.height() as usize);
        let gray = |px: &[u8]| crate::sixel::encode_gray(px, w, h, self.gray_levels);
        let mut data = match (&image, quality) {
            (DynamicImage::ImageLuma8(g), _) => gray(g.as_raw()),
            (DynamicImage::ImageRgb8(c), _) => crate::sixel::encode_rgb(c.as_raw(), w, h),
            (other, _) => crate::sixel::encode_rgb(other.to_rgb8().as_raw(), w, h),
        };
        if self.is_tmux {
            // Same passthrough framing ratatui-image applies to its own sixels.
            if !data.starts_with('\x1b') {
                return None;
            }
            data.insert_str(0, "\x1bPtmux;\x1b\x1b");
            data.push_str("\x1b\\");
        }
        Some(Protocol::Sixel(Sixel {
            data,
            area,
            is_tmux: self.is_tmux,
        }))
    }
}

/// Default gray levels for sixel pages: enough for line art and screentone;
/// encode time and output size grow with the levels in use.
pub const GRAY_LEVELS: u16 = 32;

fn cache_hit(cache: &Option<Prescaled>, job: &Job) -> bool {
    cache.as_ref().is_some_and(|c| {
        Arc::ptr_eq(&c.source, &job.source) && c.size == job.geom.pre && c.quality == job.quality
    })
}

/// Fill the pre-scaled page cache for `job` if panning over it is possible
/// and it is not cached yet.
fn warm(cache: &mut Option<Prescaled>, job: &Job) {
    let g = &job.geom;
    if !g.prescalable() || g.pre == g.out || cache_hit(cache, job) {
        return;
    }
    // Drop the old page first so two big buffers never coexist.
    *cache = None;
    let src = &job.source;
    let image = if (src.width(), src.height()) == g.pre {
        (**src).clone()
    } else {
        resize(src, g.pre, job.quality)
    };
    *cache = Some(Prescaled {
        source: src.clone(),
        size: g.pre,
        quality: job.quality,
        image,
    });
}

/// Build the exact `out`-sized window for `job`: a crop of the cached
/// pre-scaled page when there is one, else only the visible region scaled.
fn compose(cache: &Option<Prescaled>, job: &Job) -> DynamicImage {
    let g = &job.geom;
    let src = &job.source;
    if let Some(c) = cache.as_ref().filter(|_| cache_hit(cache, job)) {
        return c.image.crop_imm(g.pre_off.0, g.pre_off.1, g.out.0, g.out.1);
    }

    // Map the window back to source pixels and scale only that region.
    let (w, h) = (src.width().max(1), src.height().max(1));
    let kx = w as f64 / g.scaled.0 as f64;
    let ky = h as f64 / g.scaled.1 as f64;
    let rx = ((g.off.0 as f64 * kx) as u32).min(w - 1);
    let ry = ((g.off.1 as f64 * ky) as u32).min(h - 1);
    let rw = ((g.win.0 as f64 * kx).ceil() as u32).clamp(1, w - rx);
    let rh = ((g.win.1 as f64 * ky).ceil() as u32).clamp(1, h - ry);
    resize(&src.crop_imm(rx, ry, rw, rh), g.out, job.quality)
}

/// Resize to exactly `size`. image's float resampler is 4-15x slower on
/// low-end CPUs, so: integer area-average (`thumbnail`, which also keeps
/// screentones from moire) once settled, and plain nearest-neighbour for the
/// Fast frame shown while keys are arriving or a page first appears.
fn resize(img: &DynamicImage, size: (u32, u32), quality: Quality) -> DynamicImage {
    let (w, h) = (size.0.max(1), size.1.max(1));
    if (img.width(), img.height()) == (w, h) {
        return img.clone();
    }
    let fast = quality == Quality::Fast;
    match img {
        DynamicImage::ImageLuma8(buf) if fast => nearest(buf, w, h).into(),
        DynamicImage::ImageLuma8(buf) => imageops::thumbnail(buf, w, h).into(),
        DynamicImage::ImageRgb8(buf) if fast => nearest(buf, w, h).into(),
        DynamicImage::ImageRgb8(buf) => imageops::thumbnail(buf, w, h).into(),
        other => img_resize_fallback(other, w, h),
    }
}

/// Pages are normalized to Luma8/Rgb8 by the loader; anything else (tests,
/// future formats) takes the slow but general path.
fn img_resize_fallback(img: &DynamicImage, w: u32, h: u32) -> DynamicImage {
    img.resize_exact(w, h, FilterType::Triangle)
}

fn nearest<P: Pixel>(
    src: &ImageBuffer<P, Vec<P::Subpixel>>,
    w: u32,
    h: u32,
) -> ImageBuffer<P, Vec<P::Subpixel>> {
    let (sw, sh) = src.dimensions();
    let xs: Vec<u32> = (0..w)
        .map(|x| (x as u64 * sw as u64 / w as u64) as u32)
        .collect();
    ImageBuffer::from_fn(w, h, |x, y| {
        let sy = (y as u64 * sh as u64 / h as u64) as u32;
        *src.get_pixel(xs[x as usize], sy)
    })
}

/// Convert a decoded page to the two layouts the renderer is fast on:
/// Luma8 for black-and-white pages (1/3 the memory, 10x faster sixel),
/// Rgb8 for everything else.
pub fn normalize(img: DynamicImage) -> DynamicImage {
    match img {
        DynamicImage::ImageLuma8(_) => img,
        _ if is_grayscale(&img) => DynamicImage::ImageLuma8(img.to_luma8()),
        DynamicImage::ImageRgb8(_) => img,
        _ => DynamicImage::ImageRgb8(img.to_rgb8()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: (u32, u32) = (1600, 2400);
    const VP: (u32, u32) = (1800, 1000);

    #[test]
    fn height_fit_shows_whole_page() {
        let g = geometry(PAGE, VP, FitMode::Height, 1.0, (0, 0), None);
        assert_eq!(g.scaled, (667, 1000));
        assert_eq!(g.win, (667, 1000));
        assert_eq!(g.out, g.win);
        assert_eq!(g.off, (0, 0));
    }

    #[test]
    fn pan_is_clamped_to_page() {
        let g = geometry(PAGE, VP, FitMode::Width, 1.0, (-50, 1_000_000), None);
        assert_eq!(g.scaled, (1800, 2700));
        assert_eq!(g.off, (0, 1700));
        assert_eq!(g.pre_off, (0, 1700));
    }

    #[test]
    fn cap_scales_page_and_window_together() {
        let g = geometry(PAGE, VP, FitMode::Width, 1.0, (0, 850), Some(900));
        assert_eq!(g.win, (1800, 1000));
        assert_eq!(g.out, (900, 500));
        assert_eq!(g.pre, (900, 1350));
        assert_eq!(g.pre_off, (0, 425));
        assert!(g.pre_off.1 + g.out.1 <= g.pre.1);
    }

    #[test]
    fn prescale_only_when_page_is_a_few_windows() {
        assert!(geometry(PAGE, VP, FitMode::Width, 1.0, (0, 0), None).prescalable());
        assert!(!geometry(PAGE, VP, FitMode::Width, 2.0, (0, 0), None).prescalable());
        assert!(!geometry(PAGE, VP, FitMode::Width, 8.0, (0, 0), None).prescalable());
    }

    #[test]
    fn compose_paths_return_out_size() {
        let src = Arc::new(DynamicImage::new_luma8(PAGE.0, PAGE.1));
        let mut cache = None;
        for zoom in [1.0, 2.0, 8.0] {
            let geom = geometry(PAGE, VP, FitMode::Width, zoom, (123, 456), Some(1600));
            let job = Job {
                source: src.clone(),
                geom,
                quality: Quality::Fast,
                cells: geom.cells((8, 16)),
            };
            let img = compose(&cache, &job);
            assert_eq!((img.width(), img.height()), geom.out, "zoom {zoom}");
            warm(&mut cache, &job);
            let img = compose(&cache, &job);
            assert_eq!((img.width(), img.height()), geom.out, "zoom {zoom}, warm");
        }
    }

    #[test]
    fn grayscale_detection() {
        let mut img = image::RgbImage::from_pixel(300, 300, image::Rgb([120, 124, 118]));
        assert!(is_grayscale(&DynamicImage::ImageRgb8(img.clone())));
        for x in 0..300 {
            for y in 100..140 {
                img.put_pixel(x, y, image::Rgb([200, 30, 30]));
            }
        }
        assert!(!is_grayscale(&DynamicImage::ImageRgb8(img)));
        assert!(is_grayscale(&DynamicImage::new_luma8(4, 4)));
    }

    #[test]
    fn sixel_gray_is_framed_for_tmux() {
        let mut picker = Picker::from_fontsize((8, 16));
        picker.set_protocol_type(ProtocolType::Sixel);
        let img = DynamicImage::new_luma8(16, 32);
        let enc = Encoder {
            picker,
            is_tmux: true,
            gray_levels: GRAY_LEVELS,
        };
        let Some(Protocol::Sixel(s)) = enc.encode(img, (2, 2), Quality::Fine) else {
            panic!("expected sixel");
        };
        assert!(s.data.starts_with("\x1bPtmux;\x1b\x1b\x1bP"));
        assert!(s.data.ends_with("\x1b\\"));
    }

    /// Times one render step (compose + encode) per view action on a real
    /// page, against the pre-0.2 path (region crop, Triangle resize,
    /// ratatui-image sixel). The page is normalized like the loader does, so
    /// pass a colour page and a black-and-white page separately. Run with
    /// `TANKOBON_BENCH_IMG=<page> cargo test --release bench_pan --
    /// --ignored --nocapture`; `TANKOBON_BENCH_RUNS` sets the run count and
    /// `TANKOBON_BENCH_GRAY_LEVELS` the sixel gray levels.
    #[test]
    #[ignore]
    fn bench_pan() {
        use std::time::Instant;

        let path = std::env::var_os("TANKOBON_BENCH_IMG").expect("TANKOBON_BENCH_IMG");
        let runs: usize = std::env::var("TANKOBON_BENCH_RUNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10)
            .max(2);
        let raw = image::open(path)
            .unwrap()
            .resize_exact(PAGE.0, PAGE.1, FilterType::Triangle);
        let src = Arc::new(normalize(raw));
        let kind = if src.as_luma8().is_some() { "gray" } else { "colour" };
        let mut picker = Picker::from_fontsize((8, 16));
        picker.set_protocol_type(ProtocolType::Sixel);
        let gray_levels = std::env::var("TANKOBON_BENCH_GRAY_LEVELS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(GRAY_LEVELS);
        let enc = Encoder {
            picker,
            is_tmux: false,
            gray_levels,
        };
        let geom_at = |zoom: f32, oy: i64| geometry(PAGE, VP, FitMode::Width, zoom, (0, oy), None);
        let job = |geom: Geometry, quality| Job {
            source: src.clone(),
            geom,
            quality,
            cells: geom.cells((8, 16)),
        };
        let stats = |samples: &[f64]| {
            let n = samples.len() as f64;
            let mean = samples.iter().sum::<f64>() / n;
            let var = samples.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
            (mean, var.sqrt())
        };
        let time = |f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1000.0
        };

        println!(
            "{kind} page, {}x{} px window, {gray_levels} gray levels, {runs} runs, mean +- sd",
            VP.0, VP.1
        );
        let report = |label: &str, samples: &[f64]| {
            let (mean, sd) = stats(samples);
            println!("  {label:<24} {mean:>8.1} ms +- {sd:>6.1} ms");
        };

        // New page: nothing cached, only the visible region is scaled.
        let first = job(geom_at(1.0, 0), Quality::Fine);
        let samples: Vec<f64> = (0..runs)
            .map(|_| time(&mut || drop(enc.encode(compose(&None, &first), first.cells, first.quality))))
            .collect();
        report("new page, settled", &samples);
        // What a page turn shows first: the same window, nearest-neighbour.
        let fast = job(geom_at(1.0, 0), Quality::Fast);
        let samples: Vec<f64> = (0..runs)
            .map(|_| time(&mut || drop(enc.encode(compose(&None, &fast), fast.cells, fast.quality))))
            .collect();
        report("new page, first frame", &samples);

        // Pan: the worker warmed the pre-scaled page while idle.
        let mut cache = None;
        warm(&mut cache, &first);
        let samples: Vec<f64> = (0..runs)
            .map(|i| {
                let pan = job(geom_at(1.0, 100 + 40 * i as i64), Quality::Fine);
                time(&mut || drop(enc.encode(compose(&cache, &pan), pan.cells, pan.quality)))
            })
            .collect();
        report("pan step", &samples);
        if let Some(Protocol::Sixel(sx)) = enc.encode(compose(&cache, &first), first.cells, first.quality) {
            println!("  {:<24} {:>8} KiB", "sixel output", sx.data.len() / 1024);
        }

        // Zoom while keys arrive: new scale, region only, Fast quality.
        let samples: Vec<f64> = (0..runs)
            .map(|i| {
                let zoom = job(geom_at(1.25 + 0.05 * i as f32, 400), Quality::Fast);
                time(&mut || drop(enc.encode(compose(&None, &zoom), zoom.cells, zoom.quality)))
            })
            .collect();
        report("zoom step", &samples);

        // Old path, same window: what every step cost before this encoder.
        let g = geom_at(1.0, 0);
        let area = Rect::new(0, 0, first.cells.0, first.cells.1);
        let samples: Vec<f64> = (0..runs)
            .map(|_| {
                time(&mut || {
                    let k = PAGE.0 as f64 / g.scaled.0 as f64;
                    let region = src.crop_imm(
                        0,
                        0,
                        (g.win.0 as f64 * k) as u32,
                        (g.win.1 as f64 * k) as u32,
                    );
                    let img = region.resize_exact(g.out.0, g.out.1, FilterType::Triangle);
                    drop(picker.new_protocol(img, area, Resize::Fit(None)));
                })
            })
            .collect();
        report("old path (any step)", &samples);
    }
}
