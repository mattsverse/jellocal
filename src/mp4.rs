//! A fix-up for HEVC in MP4: Apple's players only decode HEVC whose sample entry is `hvc1`
//! (parameter sets in the `hvcC` box). A stream Jellyfin copies out of a Matroska file lands as
//! `hev1`, which `AVFoundation` opens but shows no picture for. Renaming the entry is what
//! `ffmpeg -tag:v hvc1` does; the parameter sets are in the `hvcC` box either way.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Box types whose children are boxes: the path down to the sample descriptions.
const CONTAINERS: [&[u8; 4]; 5] = [b"moov", b"trak", b"mdia", b"minf", b"stbl"];
/// The biggest `moov` read into memory (a long film's sample tables run to a few MB).
const MAX_MOOV: u64 = 64 * 1024 * 1024;

/// Renames each `hev1` sample entry in the file at `path` to `hvc1`. Returns how many it renamed
/// (0 for anything that isn't an MP4 with `hev1` HEVC).
pub fn tag_hevc_for_apple(path: &Path) -> io::Result<usize> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let len = file.metadata()?.len();
    let Some((moov_at, moov_len)) = find_top_level(&mut file, len, *b"moov")? else {
        return Ok(0);
    };
    if moov_len > MAX_MOOV {
        return Ok(0);
    }
    let mut moov = vec![0; usize::try_from(moov_len).unwrap_or(0)];
    file.seek(SeekFrom::Start(moov_at))?;
    file.read_exact(&mut moov)?;
    let mut offsets = Vec::new();
    find_hev1(&moov, 0, &mut offsets);
    for offset in &offsets {
        file.seek(SeekFrom::Start(moov_at + *offset as u64))?;
        file.write_all(b"hvc1")?;
    }
    file.sync_all()?;
    Ok(offsets.len())
}

/// The offset and length of the first top-level box of `kind`.
fn find_top_level(file: &mut File, len: u64, kind: [u8; 4]) -> io::Result<Option<(u64, u64)>> {
    let mut at = 0;
    while at + 8 <= len {
        file.seek(SeekFrom::Start(at))?;
        let mut header = [0; 16];
        file.read_exact(&mut header[..8])?;
        let mut size = u64::from(u32::from_be_bytes([
            header[0], header[1], header[2], header[3],
        ]));
        if size == 1 {
            file.read_exact(&mut header[8..])?;
            size = u64::from_be_bytes(header[8..16].try_into().unwrap_or_default());
        } else if size == 0 {
            size = len - at;
        }
        if size < 8 {
            return Ok(None);
        }
        if header[4..8] == kind {
            return Ok(Some((at, size.min(len - at))));
        }
        at += size;
    }
    Ok(None)
}

/// Collects the offsets (within `data`) of the type field of each `hev1` sample entry under the
/// box at `start`, walking `moov/trak/mdia/minf/stbl/stsd`.
fn find_hev1(data: &[u8], start: usize, out: &mut Vec<usize>) {
    let Some((kind, body, end)) = read_box(data, start) else {
        return;
    };
    if CONTAINERS.contains(&&kind) {
        let mut at = body;
        while at < end {
            let Some((_, _, next)) = read_box(data, at) else {
                return;
            };
            find_hev1(data, at, out);
            at = next;
        }
    } else if &kind == b"stsd" {
        // A full box: version and flags, then the entry count, then the entries.
        let mut at = body + 8;
        while at < end {
            let Some((entry, _, next)) = read_box(data, at) else {
                return;
            };
            if &entry == b"hev1" {
                out.push(at + 4);
            }
            at = next;
        }
    }
}

/// The box at `at` in `data`: its type, where its body starts, and where it ends.
fn read_box(data: &[u8], at: usize) -> Option<([u8; 4], usize, usize)> {
    let header = data.get(at..at + 8)?;
    let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
    let kind: [u8; 4] = header[4..8].try_into().ok()?;
    let (body, size) = match size {
        1 => {
            let large = u64::from_be_bytes(data.get(at + 8..at + 16)?.try_into().ok()?);
            (at + 16, usize::try_from(large).ok()?)
        }
        0 => (at + 8, data.len() - at),
        n => (at + 8, n),
    };
    let end = at.checked_add(size)?;
    (size >= 8 && end <= data.len()).then_some((kind, body, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: [u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = u32::try_from(body.len() + 8)
            .unwrap()
            .to_be_bytes()
            .to_vec();
        b.extend_from_slice(&kind);
        b.extend_from_slice(body);
        b
    }

    /// `ftyp`, then a `moov` down to an `stsd` with one `entry`, then some `mdat`.
    fn mp4(entry: [u8; 4]) -> Vec<u8> {
        let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
        stsd.extend(boxed(entry, &[7; 20]));
        let stbl = boxed(*b"stbl", &boxed(*b"stsd", &stsd));
        let moov = boxed(
            *b"moov",
            &boxed(*b"trak", &boxed(*b"mdia", &boxed(*b"minf", &stbl))),
        );
        let mut file = boxed(*b"ftyp", b"isom\0\0\x02\0");
        file.extend(moov);
        file.extend(boxed(*b"mdat", &[9; 64]));
        file
    }

    #[test]
    fn renames_hev1_and_touches_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        let before = mp4(*b"hev1");
        std::fs::write(&path, &before).unwrap();
        assert_eq!(tag_hevc_for_apple(&path).unwrap(), 1);
        let after = std::fs::read(&path).unwrap();
        assert_eq!(after, mp4(*b"hvc1"), "only the entry's type changes");
        assert_eq!(
            tag_hevc_for_apple(&path).unwrap(),
            0,
            "running again changes nothing"
        );
    }

    #[test]
    fn leaves_other_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.mp4");
        std::fs::write(&path, mp4(*b"avc1")).unwrap();
        assert_eq!(tag_hevc_for_apple(&path).unwrap(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), mp4(*b"avc1"));
        std::fs::write(&path, b"not an mp4 at all").unwrap();
        assert_eq!(tag_hevc_for_apple(&path).unwrap(), 0);
    }
}
