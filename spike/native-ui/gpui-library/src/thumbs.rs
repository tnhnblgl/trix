//! Thumbnails, decoded off the UI thread and shrunk to the size they are
//! drawn at, with a cap on how many stay resident.
//!
//! The JPEGs on disk are 640×400. A grid card draws one at roughly 270×170
//! logical pixels, so decoding at full size and letting the GPU shrink it
//! would hold four times the memory per card and alias on the way down.

use std::{collections::HashMap, path::Path, sync::Arc};

use gpui::RenderImage;
use image::imageops::FilterType;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Card,
    Hero,
}

/// A clip index and the size class it is drawn at.
pub type Key = (usize, Kind);

enum Slot {
    Loading,
    Ready(Arc<RenderImage>),
    Failed,
}

pub enum Lookup {
    Ready(Arc<RenderImage>),
    /// Loading, or failed for good: either way, draw the placeholder.
    Wait,
    Missing,
}

pub struct ThumbCache {
    slots: HashMap<Key, Slot>,
    /// Ready entries, least recently drawn first.
    recent: Vec<Key>,
    cap: usize,
    /// Evicted images whose GPU copy the window still has to release.
    evicted: Vec<Arc<RenderImage>>,
}

impl ThumbCache {
    pub fn new(cap: usize) -> Self {
        Self { slots: HashMap::new(), recent: Vec::new(), cap, evicted: Vec::new() }
    }

    pub fn lookup(&mut self, key: Key) -> Lookup {
        match self.slots.get(&key) {
            Some(Slot::Ready(image)) => {
                let image = image.clone();
                self.touch(key);
                Lookup::Ready(image)
            }
            Some(Slot::Loading | Slot::Failed) => Lookup::Wait,
            None => Lookup::Missing,
        }
    }

    pub fn start(&mut self, key: Key) {
        self.slots.insert(key, Slot::Loading);
    }

    pub fn finish(&mut self, key: Key, image: Option<Arc<RenderImage>>) {
        match image {
            Some(image) => {
                self.slots.insert(key, Slot::Ready(image));
                self.touch(key);
                while self.recent.len() > self.cap {
                    let oldest = self.recent.remove(0);
                    if let Some(Slot::Ready(image)) = self.slots.remove(&oldest) {
                        self.evicted.push(image);
                    }
                }
            }
            None => {
                self.slots.insert(key, Slot::Failed);
            }
        }
    }

    pub fn take_evicted(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.evicted)
    }

    fn touch(&mut self, key: Key) {
        if let Some(at) = self.recent.iter().position(|k| *k == key) {
            self.recent.remove(at);
        }
        self.recent.push(key);
    }
}

/// Reads a thumbnail and scales it to `width` device pixels wide, keeping
/// its shape. Runs on a background thread.
pub fn decode(path: &Path, width: u32) -> Option<Arc<RenderImage>> {
    let bytes = std::fs::read(path).ok()?;
    let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut pixels = if width > 0 && width < w {
        let height = ((h as u64 * width as u64 + w as u64 / 2) / w as u64).max(1) as u32;
        image::imageops::resize(&rgba, width, height, FilterType::Triangle)
    } else {
        rgba
    };
    // gpui's sprite atlas takes BGRA.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
}
