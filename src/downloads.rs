//! Offline downloads. Each runs on its own thread (a film can take a long time) and reports
//! through a callback, so this module knows nothing about the UI.
//!
//! The file is written to `<server>_<id>.<ext>.part` and renamed when complete, so a half-written file is
//! never mistaken for an offline copy. A download of the original file resumes from the `.part`
//! with an HTTP range request; a server-converted one starts over.

use crate::artwork;
use crate::jellyfin::{ApiError, BaseItem, Client, MediaSourceInfo, Opened, Quality, Stream};
use crate::store::{DownloadKey, DownloadRecord, Paths, now_secs};
use crate::subtitles::{self, Track};
use crate::util::best_effort;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Progress { done: u64, total: Option<u64> },
    Finished(Box<DownloadRecord>),
    Failed(ApiError),
    Cancelled,
}

/// A running download, as the UI tracks it.
#[derive(Debug, Clone)]
pub struct Job {
    pub item: BaseItem,
    pub quality: Quality,
    pub queued: bool,
    pub done: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    pub cancel: Arc<AtomicBool>,
}

impl Job {
    pub fn new(item: BaseItem, quality: Quality) -> Self {
        Self {
            item,
            quality,
            queued: true,
            done: 0,
            total: None,
            error: None,
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|t| *t > 0)?;
        Some((self.done as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    pub const fn is_running(&self) -> bool {
        self.error.is_none()
    }
}

/// What to download, and where.
pub struct Request<'a> {
    pub client: &'a Client,
    pub paths: &'a Paths,
    /// The folder the media goes in (artwork stays in the app's data folder).
    pub dir: &'a Path,
    pub server_id: &'a str,
    pub item: &'a BaseItem,
    pub quality: Quality,
    /// The audio track to keep (a stream index). `None` when it wasn't known as the download
    /// started (the item's details hadn't loaded): the first in `language` then, else the
    /// server's default.
    pub audio: Option<i32>,
    pub language: Option<&'a str>,
}

pub fn run(req: &Request<'_>, cancel: &AtomicBool, emit: &dyn Fn(Event)) {
    match download(req, cancel, emit) {
        Ok(Some(record)) => emit(Event::Finished(Box::new(record))),
        Ok(None) => emit(Event::Cancelled),
        // A single transcode can stall or end mid-response while Jellyfin is healthy.
        // Confirm that the server itself is unreachable before pausing its whole queue.
        Err(why @ (ApiError::Unreachable(_) | ApiError::Status(502..=504)))
            if !cancel.load(Ordering::Relaxed) =>
        {
            let error = match req.client.public_info() {
                Err(e @ ApiError::Unreachable(_)) => e,
                // A reverse proxy can still answer while its Jellyfin upstream is down.
                Err(e @ ApiError::Status(502..=504)) => ApiError::Unreachable(e.to_string()),
                _ => match why {
                    ApiError::Unreachable(reason) => {
                        ApiError::Other(format!("Download interrupted: {reason}"))
                    }
                    other => other,
                },
            };
            emit(Event::Failed(error));
        }
        Err(e) => emit(Event::Failed(e)),
    }
}

fn download(
    req: &Request<'_>,
    cancel: &AtomicBool,
    emit: &dyn Fn(Event),
) -> Result<Option<DownloadRecord>, ApiError> {
    let Request {
        client,
        dir,
        server_id,
        item,
        quality,
        audio,
        language,
        ..
    } = *req;
    let key = DownloadKey::new(server_id, &item.id);
    // Asked at the original's bitrate: a capped download is converted whatever the source is.
    let info = client.playback_info(&item.id, Quality::Original)?;
    let audio = audio.or_else(|| {
        let source = info.media_sources.first()?;
        crate::jellyfin::audio::pick(source, language)
    });
    let source = info.media_sources.first();
    let (url, ext, expected) = client.download_url(item, &info, quality, audio)?;
    let converted = expected.is_none();
    let kept: Vec<MediaSourceInfo> = info
        .media_sources
        .first()
        .map(|source| kept_streams(source, converted, quality, audio))
        .into_iter()
        .collect();
    let final_path = Paths::media_file_in(dir, &key, &ext);
    let part = final_path.with_extension(format!("{ext}.part"));
    std::fs::create_dir_all(dir).map_err(|e| {
        ApiError::Other(format!(
            "Couldn't use the downloads folder {}: {e}",
            dir.display()
        ))
    })?;

    let mut existing = if converted {
        0
    } else {
        std::fs::metadata(&part).map_or(0, |m| m.len())
    };
    // The size the server sends is what counts: the library's record of it (`expected`) can be
    // off by a few bytes, or more when the file has changed since the last scan.
    let stream = match client.open(&url, Some(existing))? {
        Opened::Body(stream) => stream,
        // Nothing past the `.part`'s end: it's the whole file, and only needs its rename.
        Opened::PastEnd { total } if total.is_none_or(|t| t == existing) => {
            return finish(
                req,
                &part,
                &final_path,
                &ext,
                existing,
                (kept, audio),
                source,
            )
            .map(Some);
        }
        // Longer than the file: it's stale (the file changed on the server), so start over.
        Opened::PastEnd { .. } => {
            best_effort(
                "removing a stale partial download",
                std::fs::remove_file(&part),
            );
            existing = 0;
            client.open_body(&url)?
        }
    };
    let Stream {
        reader,
        partial,
        total: sent_total,
    } = stream;
    let resuming = partial && existing > 0;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resuming)
        .truncate(!resuming)
        .open(&part)
        .map_err(|e| ApiError::Other(e.to_string()))?;
    let mut done = if resuming { existing } else { 0 };
    // For the progress bar, the library's record will do when the response gives no size.
    let total = sent_total.or(expected);
    emit(Event::Progress { done, total });

    let mut reader = reader;
    let mut buf = vec![0u8; 256 * 1024];
    let mut last_emit = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(cancelled(file, &part));
        }
        let n = reader
            .read(&mut buf)
            .map_err(|e| ApiError::Unreachable(e.to_string()))?;
        if n == 0 {
            break;
        }
        // Checked again after a read, which may have blocked for a long time.
        if cancel.load(Ordering::Relaxed) {
            return Ok(cancelled(file, &part));
        }
        file.write_all(&buf[..n])
            .map_err(|e| ApiError::Other(format!("Couldn't write the file: {e}")))?;
        done += n as u64;
        if last_emit.elapsed() > Duration::from_millis(250) {
            last_emit = Instant::now();
            emit(Event::Progress { done, total });
        }
    }
    file.sync_all()
        .map_err(|e| ApiError::Other(e.to_string()))?;
    drop(file);
    // Whether it all arrived, though, only the response can say. (A converted file's size is
    // never known ahead.)
    if let Some(total) = sent_total.filter(|_| !converted)
        && done < total
    {
        return Err(ApiError::Other(format!(
            "Download ended early ({done} of {total} bytes). Try again to resume."
        )));
    }
    finish(req, &part, &final_path, &ext, done, (kept, audio), source).map(Some)
}

/// The streams a download of `source` holds, as its page and player see them. Audio: every track
/// when it's the original file, else the one it was converted with (the chosen one, or the
/// server's default), now the file's only and default track. Video: the source's, unless a
/// quality cap re-encoded it. A conversion may re-encode any stream, so what its codec and
/// channels are now isn't known: they're left out, and the language and title kept.
fn kept_streams(
    source: &MediaSourceInfo,
    converted: bool,
    quality: Quality,
    audio: Option<i32>,
) -> MediaSourceInfo {
    let mut kept = source.without_subtitles();
    if quality != Quality::Original {
        kept.media_streams.retain(|s| s.kind != "Video");
    }
    if converted {
        let one = audio
            .or(source.default_audio_stream_index)
            .or_else(|| source.file_default_audio());
        kept.media_streams
            .retain(|s| s.kind != "Audio" || Some(s.index) == one);
        for s in &mut kept.media_streams {
            s.codec = None;
            s.channels = None;
            s.channel_layout = None;
            s.video_range_type = None;
            s.is_default |= s.kind == "Audio";
        }
        kept.default_audio_stream_index = one;
    }
    kept
}

/// A cancelled download is gone for good, so its partial file goes too.
fn cancelled(file: std::fs::File, part: &Path) -> Option<DownloadRecord> {
    drop(file);
    best_effort("removing a cancelled download", std::fs::remove_file(part));
    None
}

/// Turns a complete `.part` into the download: renames it, fixes it up, and fetches its poster
/// and subtitles.
fn finish(
    req: &Request<'_>,
    part: &Path,
    final_path: &Path,
    ext: &str,
    size: u64,
    (kept, audio): (Vec<MediaSourceInfo>, Option<i32>),
    source: Option<&MediaSourceInfo>,
) -> Result<DownloadRecord, ApiError> {
    let Request {
        client,
        paths,
        dir,
        server_id,
        item,
        quality,
        ..
    } = *req;
    std::fs::rename(part, final_path).map_err(|e| ApiError::Other(e.to_string()))?;
    // Apple's players show no picture for HEVC tagged `hev1`, which a remux from Matroska gives.
    if cfg!(target_os = "macos") && matches!(ext, "mp4" | "m4v" | "mov") {
        best_effort(
            "tagging HEVC for Apple",
            crate::mp4::tag_hevc_for_apple(final_path),
        );
    }

    // Its details as the server has them now, to keep with it: the download may have started
    // before its page had them (the cast, genres, backdrop), and they bring its chapters. Without
    // them (a blip), what it started with is kept, and the player fills in chapters later.
    let details = client
        .item(&item.id)
        .map_err(|e| eprintln!("jellocal: fetching the details of a download failed: {e}"))
        .ok();
    let mut item = BaseItem {
        media_sources: kept,
        server_id: server_id.to_owned(),
        ..details.unwrap_or_else(|| item.clone())
    };

    // Keep the poster with the download so the offline shelf has artwork.
    let image = item.primary_image_tag().and_then(|tag| {
        let target = artwork::keep(client, paths, artwork::Art::primary(&item.id, tag)).ok()?;
        target.file_name().map(|n| n.to_string_lossy().into_owned())
    });
    // And its backdrop, for its page. It stays in the artwork cache, found by the tag its record
    // keeps; without one (a blip), the page shows without it.
    if let Some((owner, tag)) = item.backdrop() {
        best_effort(
            "keeping a download's backdrop",
            artwork::keep(client, paths, artwork::Art::backdrop(owner, tag)),
        );
    }

    let key = DownloadKey::new(server_id, &item.id);
    let subtitles = source.map_or_default(|source| save_subtitles(client, dir, &key, source));
    // Fonts are shared by all styled tracks. Record only those we actually saved.
    if let Some(kept) = item.media_sources.first_mut() {
        let fonts: Vec<_> = kept.font_indices().collect();
        let styled = subtitles.iter().any(|t| t.format.styled());
        kept.media_attachments.retain(|a| {
            styled
                && fonts.contains(&a.index)
                && client
                    .subtitle_font(&key.item_id, &kept.id, a.index)
                    .is_ok_and(|bytes| {
                        crate::store::write_atomic(
                            &dir.join(Paths::font_file(&key, a.index)),
                            &bytes,
                        )
                        .is_ok()
                    })
        });
    }
    // Skippable segments, so they work offline too (an older server has none).
    let segments = client
        .media_segments(&item.id)
        .map_err(|e| eprintln!("jellocal: fetching media segments failed: {e}"))
        .unwrap_or_default();

    Ok(DownloadRecord {
        segments,
        server_id: server_id.to_owned(),
        file: final_path
            .file_name()
            .map_or_default(|n| n.to_string_lossy().into_owned()),
        size,
        image,
        position: item.resume_seconds().unwrap_or(0.0),
        completed_at: now_secs(),
        quality,
        dir: Some(dir.to_path_buf()),
        // In step with the server as it was when the download began.
        played: item.user_data.as_ref().is_some_and(|u| u.played),
        position_at: item
            .user_data
            .as_ref()
            .and_then(|u| u.last_played_date.as_deref())
            .and_then(crate::util::parse_rfc3339)
            .unwrap_or(0),
        pending_sync: false,
        audio,
        subtitles,
        item,
    })
}

/// Saves `source`'s text subtitle tracks in `dir` beside the media, so they show
/// offline. One that can't be fetched is left out; bitmap tracks only show burned into a stream.
fn save_subtitles(
    client: &Client,
    dir: &Path,
    key: &DownloadKey,
    source: &MediaSourceInfo,
) -> Vec<Track> {
    subtitles::tracks(source)
        .into_iter()
        .filter(|t| t.text)
        .filter_map(|mut track| {
            let (format, text) = client
                .subtitle(&key.item_id, &source.id, &track)
                .map_err(|e| {
                    eprintln!(
                        "jellocal: couldn't fetch the subtitles {}: {e}",
                        track.label
                    );
                })
                .ok()?;
            track.format = format;
            let path = Paths::subtitle_file_in(dir, key, track.index, format);
            if let Err(e) = crate::store::write_atomic(&path, text.as_bytes()) {
                eprintln!("jellocal: couldn't save the subtitles {}: {e}", track.label);
                return None;
            }
            track.file = path.file_name().map(|n| n.to_string_lossy().into_owned());
            Some(track)
        })
        .collect()
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
        assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.0 GB");
    }

    #[test]
    fn a_download_records_the_streams_it_holds() {
        use crate::jellyfin::MediaStream;
        let track = |index, default| MediaStream {
            index,
            kind: "Audio".into(),
            codec: Some("eac3".into()),
            channels: Some(6),
            is_default: default,
            ..Default::default()
        };
        let source = MediaSourceInfo {
            media_streams: vec![
                MediaStream {
                    index: 0,
                    kind: "Video".into(),
                    ..Default::default()
                },
                track(1, true),
                track(2, false),
            ],
            ..Default::default()
        };
        let indexes =
            |s: &MediaSourceInfo| s.media_streams.iter().map(|m| m.index).collect::<Vec<_>>();
        let original = Quality::Original;
        assert_eq!(
            indexes(&kept_streams(&source, false, original, None)),
            [0, 1, 2],
            "the original file keeps every track"
        );
        let converted = kept_streams(&source, true, original, Some(2));
        assert_eq!(
            indexes(&converted),
            [0, 2],
            "a conversion keeps the chosen audio, and the video at its size"
        );
        assert_eq!(converted.file_default_audio(), Some(2));
        assert!(
            converted.media_streams.iter().all(|s| s.codec.is_none()),
            "what a conversion encoded isn't known"
        );
        assert_eq!(
            indexes(&kept_streams(&source, true, original, None)),
            [0, 1]
        );
        let capped = Quality::ALL[1];
        assert_ne!(capped, Quality::Original);
        assert_eq!(
            indexes(&kept_streams(&source, true, capped, None)),
            [1],
            "a capped download's video was re-encoded, so the source's says nothing of it"
        );
    }

    #[test]
    fn job_fraction_needs_a_total() {
        let mut job = Job::new(BaseItem::default(), Quality::Original);
        assert_eq!(job.fraction(), None);
        job.total = Some(200);
        job.done = 50;
        assert_eq!(job.fraction(), Some(0.25));
    }
}
