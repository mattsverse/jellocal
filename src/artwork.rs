//! Poster artwork, cached on disk by item id and image tag. Rune has no native HTTP client for
//! images, so posters are fetched here and handed to `ImageCache::file`. Because the cache is on
//! disk, downloaded items keep their artwork offline.

use crate::jellyfin::Client;
use crate::store::{Paths, write_atomic};
use crate::util::lock;
use std::collections::HashSet;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const POSTER_HEIGHT: u32 = 480;
const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Clone, Default)]
pub struct Artwork {
    in_flight: Arc<Mutex<HashSet<PathBuf>>>,
    failed: Arc<Mutex<HashSet<PathBuf>>>,
}

impl Artwork {
    /// The cached poster for `item_id`, or `None` while it's fetched in the background (`done`
    /// runs once it lands, so the view can redraw).
    pub fn poster(
        &self,
        paths: &Paths,
        client: Option<&Client>,
        item_id: &str,
        tag: &str,
        done: impl FnOnce() + Send + 'static,
    ) -> Option<PathBuf> {
        let path = paths.image_file(item_id, tag);
        if path.is_file() {
            return Some(path);
        }
        let client = client?.clone();
        if lock(&self.failed).contains(&path) || !lock(&self.in_flight).insert(path.clone()) {
            return None;
        }
        let url = client.image_url(item_id, tag, POSTER_HEIGHT);
        let this = self.clone();
        let target = path.clone();
        let spawned = rune::task::spawn("poster", move || {
            let ok = fetch(&client, &url, &target).is_ok();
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

    /// Forget failures so posters are retried (after reconnecting).
    /// Whether fetching this poster failed (it shows the item's initial instead).
    pub fn failed(&self, paths: &Paths, item_id: &str, tag: &str) -> bool {
        lock(&self.failed).contains(&paths.image_file(item_id, tag))
    }

    pub fn retry_failed(&self) {
        lock(&self.failed).clear();
    }
}

/// Fetches `url` into `target` synchronously (also used to keep a download's poster).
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
