//! Artwork (posters, backdrops, people's photos), cached on disk by item id and image tag. Rune
//! has no native HTTP client for images, so artwork is fetched here and handed to
//! `ImageCache::file`. Because the cache is on disk, downloaded items keep their artwork offline.

use crate::jellyfin::Client;
use crate::store::{Paths, write_atomic};
use crate::util::lock;
use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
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
    /// Files seen on disk. Views ask for every picture they draw each time they run, and looking
    /// on the disk again for each was most of what drawing a library cost.
    here: Arc<Mutex<HashSet<PathBuf>>>,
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
                lock(&this.here).insert(target.clone());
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
    pub fn is_here(&self, path: &std::path::Path) -> bool {
        if lock(&self.here).contains(path) {
            return true;
        }
        let found = path.is_file();
        if found {
            lock(&self.here).insert(path.to_path_buf());
        }
        found
    }

    /// Whether fetching `art` failed (a poster shows the item's initial instead).
    pub fn failed(&self, paths: &Paths, art: Art<'_>) -> bool {
        lock(&self.failed).contains(&art.file(paths))
    }

    /// Forget failures so artwork is retried (after reconnecting).
    pub fn retry_failed(&self) {
        lock(&self.failed).clear();
    }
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
pub fn fetch(client: &Client, url: &str, target: &std::path::Path) -> Result<(), String> {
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
