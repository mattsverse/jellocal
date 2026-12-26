//! Artwork (posters, backdrops, people's photos), cached on disk by item id and image tag. Rune
//! has no native HTTP client for images, so artwork is fetched here and handed to
//! `ImageCache::file`. Because the cache is on disk, downloaded items keep their artwork offline.

use crate::jellyfin::Client;
use crate::store::{Paths, write_atomic};
use crate::util::lock;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const POSTER_HEIGHT: u32 = 480;
/// Backdrops fill the top of a detail page, edge to edge.
pub const BACKDROP_WIDTH: u32 = 1920;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

/// Which of an item's images.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The poster, cover or photo.
    Primary,
    Backdrop,
}

/// One image of one item: enough to find it in the cache or fetch it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Art<'a> {
    pub item_id: &'a str,
    pub tag: &'a str,
    pub kind: Kind,
}

impl<'a> Art<'a> {
    pub const fn primary(item_id: &'a str, tag: &'a str) -> Self {
        Self {
            item_id,
            tag,
            kind: Kind::Primary,
        }
    }

    pub const fn backdrop(item_id: &'a str, tag: &'a str) -> Self {
        Self {
            item_id,
            tag,
            kind: Kind::Backdrop,
        }
    }

    pub fn url(&self, client: &Client) -> String {
        match self.kind {
            Kind::Primary => client.image_url(self.item_id, self.tag, POSTER_HEIGHT),
            Kind::Backdrop => client.backdrop_url(self.item_id, self.tag, BACKDROP_WIDTH),
        }
    }

    pub fn file(&self, paths: &Paths) -> PathBuf {
        match self.kind {
            Kind::Primary => paths.image_file(self.item_id, self.tag),
            // Named apart from posters, whose files (named by id and tag) downloads point to.
            Kind::Backdrop => paths.image_file(&format!("{}-backdrop", self.item_id), self.tag),
        }
    }
}

#[derive(Clone, Default)]
pub struct Artwork {
    /// Files seen on disk, each with its picture's width over its height if that could be read.
    /// Views ask for every picture they draw each time they run, and looking on the disk again
    /// for each was most of what drawing a library cost.
    here: Arc<Mutex<HashMap<PathBuf, Option<f32>>>>,
    in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    failed: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Artwork {
    /// The cached file of `art`, or `None` while it's fetched in the background (`done` runs
    /// once it lands, so the view can redraw).
    pub fn get(
        &self,
        paths: &Paths,
        client: Option<&Client>,
        art: Art<'_>,
        done: impl FnOnce() + Send + 'static,
    ) -> Option<PathBuf> {
        let path = art.file(paths);
        if self.is_here(&path) {
            return Some(path);
        }
        let client = client?.clone();
        if lock(&self.failed).contains(&path) || !lock(&self.in_flight).insert(path.clone()) {
            return None;
        }
        let url = art.url(&client);
        let this = self.clone();
        let target = path.clone();
        let spawned = rune::task::spawn("poster", move || {
            let ok = fetch(&client, &url, &target).is_ok();
            if ok {
                this.is_here(&target);
            }
            lock(&this.in_flight).remove(&target);
            if ok {
                done();
            } else {
                lock(&this.failed).insert(target);
            }
        });
        if spawned.is_err() {
            lock(&self.in_flight).remove(&path);
        }
        None
    }

    /// Whether `path` is on disk: looked for until it's found, and remembered from then on. The app
    /// never deletes artwork while it runs.
    pub fn is_here(&self, path: &Path) -> bool {
        if lock(&self.here).contains_key(path) {
            return true;
        }
        let found = path.is_file();
        if found {
            let shape = shape(path);
            lock(&self.here).insert(path.to_path_buf(), shape);
        }
        found
    }

    /// The width over the height of the picture at `path`, once [`Self::is_here`] has found it.
    pub fn shape(&self, path: &Path) -> Option<f32> {
        lock(&self.here).get(path).copied().flatten()
    }

    /// Whether fetching `art` failed (a poster shows the item's initial instead).
    pub fn failed(&self, paths: &Paths, art: Art<'_>) -> bool {
        lock(&self.failed).contains(&art.file(paths))
    }

    /// Whether no artwork is on its way.
    #[cfg(feature = "bench")]
    pub fn settled(&self) -> bool {
        lock(&self.in_flight).is_empty()
    }

    /// Forget failures so artwork is retried (after reconnecting).
    pub fn retry_failed(&self) {
        lock(&self.failed).clear();
    }
}

/// A picture's width over its height, from the start of its file.
fn shape(path: &Path) -> Option<f32> {
    let size = imagesize::size(path).ok()?;
    (size.width > 0 && size.height > 0).then(|| size.width as f32 / size.height as f32)
}

/// How long the longest side of a picture `shape` times as wide as it's tall is when it's just big
/// enough to fill a `w` by `h` frame.
pub fn longest_side(shape: f32, (w, h): (f32, f32)) -> f32 {
    let width = w.max(h * shape);
    width.max(width / shape)
}

/// Fetches `art` into the cache synchronously, unless it's there already (to keep a download's
/// artwork). Returns the cached file.
pub fn keep(client: &Client, paths: &Paths, art: Art<'_>) -> Result<PathBuf, String> {
    let target = art.file(paths);
    if !target.is_file() {
        fetch(client, &art.url(client), &target)?;
    }
    Ok(target)
}

/// Fetches `url` into `target` synchronously.
pub fn fetch(client: &Client, url: &str, target: &Path) -> Result<(), String> {
    let stream = client.open_body(url).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    stream
        .reader
        .take(MAX_IMAGE_BYTES)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Err("empty image".into());
    }
    write_atomic(target, &bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_loaded_big_enough_to_fill_its_frame() {
        // A poster in a poster's frame, then cropped to a video's and to a square.
        assert_eq!(longest_side(2.0 / 3.0, (160.0, 240.0)), 240.0);
        assert_eq!(longest_side(2.0 / 3.0, (240.0, 135.0)), 360.0);
        assert_eq!(longest_side(2.0 / 3.0, (170.0, 170.0)), 255.0);
        // A wide picture cropped to a poster's frame.
        assert_eq!(longest_side(1.5, (160.0, 240.0)), 360.0);
    }

    #[test]
    fn a_backdrop_is_cached_apart_from_a_poster_with_the_same_tag() {
        let paths = Paths::from_env();
        let poster = Art::primary("item", "tag").file(&paths);
        let backdrop = Art::backdrop("item", "tag").file(&paths);
        assert_ne!(poster, backdrop);
        assert_eq!(
            poster,
            paths.image_file("item", "tag"),
            "posters keep the names downloads already point to"
        );
    }
}
