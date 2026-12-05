//! Cover pictures: read from the tags on a background thread, scaled down
//! and kept as small PNGs in a cache folder (not in the database), then
//! shown as textures. The GUI thread only asks and picks up results – it
//! never waits for a file.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crossbeam_channel::{Receiver, Sender};
use eframe::egui;
use library::TrackId;

use crate::config;

/// Edge length of the cached thumbnails (pixels).
pub const THUMB: u32 = 128;
/// Most textures kept in memory.
const MAX_TEXTURES: usize = 800;

/// Cache folder.
pub fn cache_dir() -> PathBuf {
    config::data_dir().join("covers")
}

fn cache_file(dir: &Path, id: TrackId) -> PathBuf {
    dir.join(format!("{id}.png"))
}

/// Decoded thumbnail (RGBA).
pub struct Thumb {
    /// Size.
    pub size: [usize; 2],
    /// Pixels.
    pub rgba: Vec<u8>,
}

/// Scale picture bytes to a thumbnail.
pub fn thumbnail(bytes: &[u8]) -> Option<Thumb> {
    let img = image::load_from_memory(bytes).ok()?;
    let t = img.thumbnail(THUMB, THUMB).to_rgba8();
    Some(Thumb {
        size: [t.width() as usize, t.height() as usize],
        rgba: t.into_raw(),
    })
}

/// Load (from the cache) or make a thumbnail for a track file.
pub fn load_or_make(dir: &Path, id: TrackId, audio: &Path) -> Option<Thumb> {
    let f = cache_file(dir, id);
    if let Ok(bytes) = std::fs::read(&f) {
        if let Some(t) = thumbnail(&bytes) {
            return Some(t);
        }
    }
    let raw = library::scan::read_cover(audio)?;
    let t = thumbnail(&raw)?;
    // Cache as PNG (small, lossless).
    if let Some(img) =
        image::RgbaImage::from_raw(t.size[0] as u32, t.size[1] as u32, t.rgba.clone())
    {
        let _ = std::fs::create_dir_all(dir);
        let _ = img.save_with_format(&f, image::ImageFormat::Png);
    }
    Some(t)
}

/// Forget a cached cover (the tags changed).
pub fn invalidate(id: TrackId) {
    let _ = std::fs::remove_file(cache_file(&cache_dir(), id));
}

enum State {
    Loading,
    None,
    Ready(egui::TextureHandle),
}

/// Covers of the GUI.
pub struct Covers {
    tx: Sender<(TrackId, PathBuf)>,
    rx: Receiver<(TrackId, Option<Thumb>)>,
    states: HashMap<TrackId, State>,
    queued: HashSet<TrackId>,
}

impl Covers {
    /// Start the worker.
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, req) = crossbeam_channel::unbounded::<(TrackId, PathBuf)>();
        let (done, rx) = crossbeam_channel::unbounded();
        let dir = cache_dir();
        std::thread::Builder::new()
            .name("covers".into())
            .spawn(move || {
                for (id, path) in req {
                    let t = load_or_make(&dir, id, &path);
                    if done.send((id, t)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .ok();
        Self {
            tx,
            rx,
            states: HashMap::new(),
            queued: HashSet::new(),
        }
    }

    /// The cover of a track, if ready (asks the worker the first time).
    pub fn get(
        &mut self,
        ctx: &egui::Context,
        id: TrackId,
        path: &Path,
    ) -> Option<egui::TextureId> {
        self.collect(ctx);
        match self.states.get(&id) {
            Some(State::Ready(t)) => Some(t.id()),
            Some(_) => None,
            None => {
                if self.queued.insert(id) {
                    self.states.insert(id, State::Loading);
                    let _ = self.tx.send((id, path.to_path_buf()));
                }
                None
            }
        }
    }

    /// Load again (after a tag change or a relocated file).
    pub fn forget(&mut self, id: TrackId) {
        self.states.remove(&id);
        self.queued.remove(&id);
        invalidate(id);
    }

    fn collect(&mut self, ctx: &egui::Context) {
        while let Ok((id, t)) = self.rx.try_recv() {
            self.queued.remove(&id);
            let st = match t {
                Some(t) => State::Ready(ctx.load_texture(
                    format!("cover-{id}"),
                    egui::ColorImage::from_rgba_unmultiplied(t.size, &t.rgba),
                    egui::TextureOptions::LINEAR,
                )),
                None => State::None,
            };
            if self.states.len() > MAX_TEXTURES {
                // Drop finished entries (they are cheap to load again from disk).
                self.states.retain(|_, s| matches!(s, State::Loading));
            }
            self.states.insert(id, st);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_scaled_and_cached() {
        let dir = std::env::temp_dir().join(format!("cratedeck_covers_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A 400×200 PNG as "picture bytes".
        let img = image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 10, 10, 255]));
        let mut png = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let t = thumbnail(&png).unwrap();
        assert_eq!(t.size, [128, 64], "aspect kept");
        // No audio file: nothing cached, no panic.
        assert!(load_or_make(&dir, 1, Path::new("/nope.mp3")).is_none());
        // A cached thumbnail is used without touching the audio file.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(cache_file(&dir, 2), &png).unwrap();
        assert!(load_or_make(&dir, 2, Path::new("/nope.mp3")).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
