//! Phase 0 spike: Trix's library screen in direction A ("Studio"), drawn
//! with Slint and fed by the real clip library on disk.
//!
//! The twin of `../gpui-library`: same data layer (that crate's
//! `library.rs`), same layout, palette and scales, same thumbnail policy.
//! The status capsule is static here; nothing talks to the daemon.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

slint::include_modules!();

#[path = "../../gpui-library/src/library.rs"]
mod library;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
};

use image::imageops::FilterType;
use slint::{
    ComponentHandle, Image, Model, ModelNotify, ModelRc, ModelTracker, Rgba8Pixel, SharedPixelBuffer, VecModel,
    winit_030::WinitWindowAccessor,
};

pub use slint::SharedString;

const MIN_CARD_W: f32 = 220.0;
const HERO_W: f32 = 448.0;
const PAD: f32 = 32.0;
const GAP: f32 = 16.0;
/// Enough for every card on screen plus what the list keeps around it.
const RESIDENT_THUMBS: usize = 72;
const DECODE_THREADS: usize = 4;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Kind {
    Card,
    Hero,
}

type Key = (usize, Kind);

struct Job {
    key: Key,
    path: PathBuf,
    width: u32,
}

/// The list's rows, built lazily: a row's thumbnails are only decoded when
/// the list asks for that row, which it does only for rows it shows.
struct Rows {
    lib: library::Library,
    spec: RefCell<Vec<library::Row>>,
    card_device_w: Cell<u32>,
    hero_device_w: Cell<u32>,
    thumbs: RefCell<HashMap<Key, Option<Image>>>,
    /// Decoded keys, least recently used first.
    recent: RefCell<Vec<Key>>,
    jobs: mpsc::Sender<Job>,
    notify: ModelNotify,
}

thread_local! {
    /// The model, for decode results arriving back on the UI thread.
    static ROWS: RefCell<Option<Rc<Rows>>> = const { RefCell::new(None) };
}

impl Rows {
    fn thumb(&self, ix: usize, kind: Kind) -> Image {
        let key = (ix, kind);
        if let Some(entry) = self.thumbs.borrow().get(&key) {
            if entry.is_some() {
                let mut recent = self.recent.borrow_mut();
                if let Some(at) = recent.iter().position(|k| *k == key) {
                    recent.remove(at);
                }
                recent.push(key);
            }
            return entry.clone().unwrap_or_default();
        }
        // Not requested yet: mark it pending and queue the decode.
        self.thumbs.borrow_mut().insert(key, None);
        let width = match kind {
            Kind::Card => self.card_device_w.get(),
            Kind::Hero => self.hero_device_w.get(),
        };
        let _ = self.jobs.send(Job { key, path: self.lib.clips[ix].thumb.clone(), width });
        Image::default()
    }

    fn finish(&self, key: Key, pixels: SharedPixelBuffer<Rgba8Pixel>) {
        self.thumbs.borrow_mut().insert(key, Some(Image::from_rgba8(pixels)));
        {
            let mut recent = self.recent.borrow_mut();
            recent.push(key);
            while recent.len() > RESIDENT_THUMBS {
                let oldest = recent.remove(0);
                self.thumbs.borrow_mut().remove(&oldest);
            }
        }
        if let Some(row) = self.row_of(key) {
            self.notify.row_changed(row);
        }
    }

    fn row_of(&self, (ix, kind): Key) -> Option<usize> {
        self.spec.borrow().iter().position(|row| match row {
            library::Row::Hero => kind == Kind::Hero && ix == 0,
            library::Row::Cards { start, len } => kind == Kind::Card && (*start..start + len).contains(&ix),
            _ => false,
        })
    }

    fn card(&self, ix: usize, kind: Kind) -> Card {
        let clip = &self.lib.clips[ix];
        Card {
            title: clip.title.clone(),
            meta: format!("{} · {}", clip.stamp.clock(), library::size(clip.bytes)).into(),
            duration: library::duration(clip.duration_ms).into(),
            favorite: clip.favorite,
            thumb: self.thumb(ix, kind),
        }
    }
}

impl Model for Rows {
    type Data = Row;

    fn row_count(&self) -> usize {
        self.spec.borrow().len()
    }

    fn row_data(&self, row: usize) -> Option<Row> {
        let spec = self.spec.borrow();
        Some(match spec.get(row)? {
            library::Row::Hero => {
                let clip = &self.lib.clips[0];
                Row {
                    kind: 0,
                    label: clip.title.clone(),
                    detail: format!(
                        "{} · {}×{} · {} fps · {}",
                        library::duration(clip.duration_ms),
                        clip.width,
                        clip.height,
                        clip.fps,
                        library::size(clip.bytes)
                    )
                    .into(),
                    eyebrow: format!("LATEST CLIP · {}", library::ago(self.lib.now, clip.stamp).to_uppercase()).into(),
                    encoder: format!("Encoded on your GPU · {}", clip.encoder).into(),
                    cards: ModelRc::new(VecModel::from(vec![self.card(0, Kind::Hero)])),
                    ..Default::default()
                }
            }
            library::Row::Day { label, detail, first } => {
                Row { kind: 1, label: label.clone(), detail: detail.clone(), first: *first, ..Default::default() }
            }
            &library::Row::Cards { start, len } => {
                let cards: Vec<Card> = (start..start + len).map(|ix| self.card(ix, Kind::Card)).collect();
                Row { kind: 2, cards: ModelRc::new(VecModel::from(cards)), ..Default::default() }
            }
            library::Row::End => Row { kind: 3, ..Default::default() },
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}

/// Reads a thumbnail and scales it to `width` device pixels wide.
fn decode(path: &std::path::Path, width: u32) -> Option<SharedPixelBuffer<Rgba8Pixel>> {
    let bytes = std::fs::read(path).ok()?;
    let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).ok()?.into_rgba8();
    let (w, h) = rgba.dimensions();
    let pixels = if width > 0 && width < w {
        let height = ((h as u64 * width as u64 + w as u64 / 2) / w as u64).max(1) as u32;
        image::imageops::resize(&rgba, width, height, FilterType::Triangle)
    } else {
        rgba
    };
    Some(SharedPixelBuffer::clone_from_slice(pixels.as_raw(), pixels.width(), pixels.height()))
}

/// A few threads that decode thumbnails off the UI thread and hand the
/// pixels back to it.
fn start_decoders() -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..DECODE_THREADS {
        let rx = rx.clone();
        std::thread::spawn(move || {
            loop {
                let job = match rx.lock() {
                    Ok(rx) => match rx.recv() {
                        Ok(job) => job,
                        Err(_) => return,
                    },
                    Err(_) => return,
                };
                let Some(pixels) = decode(&job.path, job.width) else { continue };
                let key = job.key;
                let _ = slint::invoke_from_event_loop(move || {
                    ROWS.with(|rows| {
                        if let Some(rows) = rows.borrow().as_ref() {
                            rows.finish(key, pixels);
                        }
                    });
                });
            }
        });
    }
    tx
}

fn columns_for(width: f32) -> usize {
    let content = (width - 2.0 * PAD).max(MIN_CARD_W);
    (((content + GAP) / (MIN_CARD_W + GAP)).floor() as usize).clamp(2, 6)
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = LibraryWindow::new()?;
    let lib = library::Library::load(&library::default_dir());
    let columns = 4;
    let scale = ui.window().scale_factor();
    let rows = Rc::new(Rows {
        spec: RefCell::new(lib.rows(columns)),
        lib,
        card_device_w: Cell::new((((1180.0 - 2.0 * PAD - 3.0 * GAP) / 4.0) * scale).round() as u32),
        hero_device_w: Cell::new((HERO_W * scale).round() as u32),
        thumbs: RefCell::new(HashMap::new()),
        recent: RefCell::new(Vec::new()),
        jobs: start_decoders(),
        notify: ModelNotify::default(),
    });
    ROWS.with(|slot| *slot.borrow_mut() = Some(rows.clone()));
    ui.set_columns(columns as i32);
    ui.set_rows(ModelRc::from(rows.clone()));

    ui.on_width_changed({
        let weak = ui.as_weak();
        let rows = rows.clone();
        move |width| {
            let Some(ui) = weak.upgrade() else { return };
            let columns = columns_for(width);
            let card_w = (width - 2.0 * PAD - GAP * (columns - 1) as f32) / columns as f32;
            rows.card_device_w.set((card_w * ui.window().scale_factor()).round() as u32);
            if columns as i32 != ui.get_columns() {
                *rows.spec.borrow_mut() = rows.lib.rows(columns);
                ui.set_columns(columns as i32);
                rows.notify.reset();
            }
        }
    });
    ui.on_start_drag({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().with_winit_window(|window| {
                    let _ = window.drag_window();
                });
            }
        }
    });
    ui.on_toggle_maximize({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                let maximized = !ui.window().is_maximized();
                ui.window().set_maximized(maximized);
                ui.set_win_maximized(maximized);
            }
        }
    });
    ui.on_minimize_window({
        let weak = ui.as_weak();
        move || {
            if let Some(ui) = weak.upgrade() {
                ui.window().set_minimized(true);
            }
        }
    });
    ui.on_close_window(|| {
        let _ = slint::quit_event_loop();
    });

    ui.run()
}
