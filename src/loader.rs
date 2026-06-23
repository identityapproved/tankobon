use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use image::DynamicImage;

/// A page decode request handed to the worker thread.
struct Request {
    index: usize,
    path: PathBuf,
}

/// A decoded page returned from the worker thread.
struct Decoded {
    index: usize,
    image: DynamicImage,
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
    cache: HashMap<usize, DynamicImage>,
    inflight: HashSet<usize>,
}

impl Loader {
    pub fn new() -> Self {
        let (req_tx, req_rx) = mpsc::channel::<Request>();
        let (res_tx, res_rx) = mpsc::channel::<Decoded>();

        thread::spawn(move || {
            // Decode requests in FIFO order until the main thread hangs up.
            // The current page is requested first, so it decodes before its
            // neighbours.
            while let Ok(req) = req_rx.recv() {
                let Ok(reader) = image::ImageReader::open(&req.path) else {
                    continue;
                };
                let Ok(image) = reader.decode() else {
                    continue;
                };
                if res_tx.send(Decoded { index: req.index, image }).is_err() {
                    break;
                }
            }
        });

        Self {
            requests: req_tx,
            results: res_rx,
            cache: HashMap::new(),
            inflight: HashSet::new(),
        }
    }

    /// Move any finished decodes into the cache. Call once per frame.
    pub fn drain(&mut self) {
        while let Ok(decoded) = self.results.try_recv() {
            self.inflight.remove(&decoded.index);
            self.cache.insert(decoded.index, decoded.image);
        }
    }

    /// Queue a decode for `index` unless it is already cached or in flight.
    pub fn request(&mut self, index: usize, path: &Path) {
        if self.cache.contains_key(&index) || self.inflight.contains(&index) {
            return;
        }
        self.inflight.insert(index);
        let _ = self.requests.send(Request {
            index,
            path: path.to_path_buf(),
        });
    }

    /// The decoded image for `index`, if it is already cached.
    pub fn get(&self, index: usize) -> Option<&DynamicImage> {
        self.cache.get(&index)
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
