use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Instant;

use image::{DynamicImage, ImageError, ImageReader};

use crate::debug;

/// A page decode request handed to the worker thread.
struct Request {
    epoch: u64,
    index: usize,
    path: PathBuf,
}

/// A decode result returned from the worker thread. `image` is `None` when the
/// open/decode failed.
struct Decoded {
    epoch: u64,
    index: usize,
    image: Option<Arc<DynamicImage>>,
}

/// Background image decoder with an in-memory cache.
///
/// Decoding (the slow part of switching pages) runs on a worker thread so the
/// UI never blocks on disk + JPEG/PNG decode. Pages near the current one are
/// requested ahead of time, so forward/back navigation usually lands on an
/// already-decoded image in the cache.
pub struct Loader {
    requests: Sender<Request>,
    results: Receiver<Decoded>,
    cache: HashMap<usize, Arc<DynamicImage>>,
    inflight: HashSet<usize>,
    /// Indices whose decode failed, so the UI can show an error and we don't
    /// re-request them in a tight loop.
    failed: HashSet<usize>,
    /// Bumped by `clear` so decodes queued for a previous directory are dropped
    /// when they land, instead of poisoning the new directory's cache (the
    /// cache is keyed by page index, which is reused across directories).
    epoch: u64,
}

impl Loader {
    pub fn new() -> Self {
        Self::spawn(false)
    }

    /// A loader that only decodes the newest queued request and skips the
    /// rest, for a preview where every earlier request is already stale.
    pub fn latest_only() -> Self {
        Self::spawn(true)
    }

    fn spawn(latest_only: bool) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<Request>();
        let (res_tx, res_rx) = mpsc::channel::<Decoded>();

        thread::spawn(move || {
            // Decode requests in FIFO order until the main thread hangs up.
            // The current page is requested first, so it decodes before its
            // neighbours.
            while let Ok(mut req) = req_rx.recv() {
                if latest_only {
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                }
                let start = Instant::now();
                let image = ImageReader::open(&req.path)
                    .map_err(ImageError::from)
                    .and_then(ImageReader::decode)
                    .map(|img| Arc::new(crate::render::normalize(img)));
                let (path, ms) = (req.path.display(), start.elapsed().as_millis());
                match &image {
                    Ok(i) => debug!("decode {path}: {}x{} in {ms} ms", i.width(), i.height()),
                    Err(e) => debug!("decode {path}: failed in {ms} ms: {e}"),
                }
                let decoded = Decoded {
                    epoch: req.epoch,
                    index: req.index,
                    image: image.ok(),
                };
                if res_tx.send(decoded).is_err() {
                    break;
                }
            }
        });

        Self {
            requests: req_tx,
            results: res_rx,
            cache: HashMap::new(),
            inflight: HashSet::new(),
            failed: HashSet::new(),
            epoch: 0,
        }
    }

    /// Move any finished decodes into the cache. Call once per frame. Results
    /// from a superseded epoch (a previous directory) are discarded.
    pub fn drain(&mut self) {
        while let Ok(decoded) = self.results.try_recv() {
            if decoded.epoch != self.epoch {
                continue;
            }
            self.inflight.remove(&decoded.index);
            match decoded.image {
                Some(image) => {
                    self.failed.remove(&decoded.index);
                    self.cache.insert(decoded.index, image);
                }
                None => {
                    self.failed.insert(decoded.index);
                }
            }
        }
    }

    /// Queue a decode for `index` unless it is already cached, in flight, or
    /// already known to have failed.
    pub fn request(&mut self, index: usize, path: &Path) {
        if self.cache.contains_key(&index)
            || self.inflight.contains(&index)
            || self.failed.contains(&index)
        {
            return;
        }
        self.inflight.insert(index);
        let _ = self.requests.send(Request {
            epoch: self.epoch,
            index,
            path: path.to_path_buf(),
        });
    }

    /// Drop all cached and in-flight decodes (e.g. on a directory change) so
    /// reused page indices don't return the previous directory's images.
    pub fn clear(&mut self) {
        self.cache.clear();
        self.inflight.clear();
        self.failed.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// The decoded image for `index`, if it is already cached.
    pub fn get(&self, index: usize) -> Option<&Arc<DynamicImage>> {
        self.cache.get(&index)
    }

    /// Whether `index`'s decode failed.
    pub fn failed(&self, index: usize) -> bool {
        self.failed.contains(&index)
    }

    /// Drop cached pages further than `radius` from `center` to bound memory.
    pub fn evict_far(&mut self, center: usize, radius: usize) {
        self.cache
            .retain(|&index, _| index.abs_diff(center) <= radius);
    }
}

impl Default for Loader {
    fn default() -> Self {
        Self::new()
    }
}
