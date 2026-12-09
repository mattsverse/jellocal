//! Replacing the running copy with a release archive's: a .tar.gz on Linux, a .zip on Windows,
//! each holding `jellocal-<version>-<target>/jellocal[.exe]`. On Linux that binary is all that's
//! replaced. On Windows the archive also holds the `GStreamer` the app plays with, so every file in
//! it replaces the one in the app's folder (see [`super::folder`]).

use std::io::Read as _;
use std::path::Path;

use crate::updates::{Error, Result};

/// The binary's name inside the archive.
const BINARY: &str = if cfg!(windows) {
    "jellocal.exe"
} else {
    "jellocal"
};

/// Files at the top of a Windows archive that aren't the app's to put in place.
#[cfg(windows)]
const DOCS: &[&str] = &["README.md", "LICENSE"];

/// Puts every file in `archive` in place in the folder holding `exe`, the running executable,
/// which the archive's own executable replaces whatever its name.
#[cfg(windows)]
pub(super) fn replace_binary(exe: &Path, archive: &[u8]) -> Result<()> {
    let files = unpack_all(archive)?;
    let dir = exe.parent().ok_or(Error::CantInstall)?;
    super::folder::install(dir, &files, Path::new(BINARY), exe)
}

/// Takes the binary out of `archive` and puts it in place of `exe`, the running executable.
#[cfg(target_os = "linux")]
pub(super) fn replace_binary(exe: &Path, archive: &[u8]) -> Result<()> {
    let binary = unpack(archive)?;
    let dir = exe.parent().ok_or(Error::CantInstall)?;
    // In the same directory, so moving it into place is a rename on one volume.
    let staged = dir.join(format!(".{BINARY}.update"));
    std::fs::write(&staged, binary).map_err(|e| Error::not_writable(dir, e))?;
    let result = swap(&staged, exe);
    if result.is_err() {
        drop(std::fs::remove_file(&staged));
    }
    result
}

#[cfg(target_os = "linux")]
fn swap(staged: &Path, exe: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(staged, std::fs::Permissions::from_mode(0o755))?;
    // The running process keeps the old file open until it exits.
    std::fs::rename(staged, exe).map_err(|e| Error::not_writable(exe, e))
}

/// The binary at the top of the archive's only directory.
#[cfg(target_os = "linux")]
fn unpack(archive: &[u8]) -> Result<Vec<u8>> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_file() && is_binary(&entry.path()?) {
            let mut binary = Vec::new();
            entry.read_to_end(&mut binary)?;
            return Ok(binary);
        }
    }
    Err(missing())
}

/// Every file in the archive's top directory and below, by its path from there.
#[cfg(windows)]
fn unpack_all(archive: &[u8]) -> Result<Vec<(std::path::PathBuf, Vec<u8>)>> {
    let unreadable =
        |e: zip::result::ZipError| Error::Install(format!("couldn't read the download: {e}"));
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).map_err(unreadable)?;
    let mut files = Vec::new();
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(unreadable)?;
        let Some(path) = file.enclosed_name().filter(|_| file.is_file()) else {
            continue;
        };
        // Below the top directory only, as the archive lays the app out.
        let mut parts = path.components();
        let (Some(std::path::Component::Normal(_)), rest) = (parts.next(), parts.as_path()) else {
            continue;
        };
        // Not the docs: the folder may be one, like a tools folder, holding its own README.
        if rest.as_os_str().is_empty() || DOCS.iter().any(|d| rest == Path::new(d)) {
            continue;
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        files.push((rest.to_owned(), data));
    }
    if files.iter().any(|(p, _)| p == Path::new(BINARY)) {
        Ok(files)
    } else {
        Err(missing())
    }
}

/// Whether `path`, inside an archive, is `<directory>/<BINARY>`.
#[cfg(any(target_os = "linux", test))]
fn is_binary(path: &Path) -> bool {
    let mut parts = path.components();
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(std::path::Component::Normal(_)), Some(std::path::Component::Normal(name)), None)
            if name == BINARY
    )
}

fn missing() -> Error {
    Error::Install(format!("the download doesn't hold {BINARY}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_binary_in_the_top_directory_counts() {
        let dir = "jellocal-0.2.0-target";
        assert!(is_binary(&Path::new(dir).join(BINARY)), "the binary");
        assert!(!is_binary(Path::new(BINARY)), "not in a directory");
        assert!(
            !is_binary(&Path::new(dir).join("nested").join(BINARY)),
            "too deep"
        );
        assert!(
            !is_binary(&Path::new(dir).join("README.md")),
            "another file"
        );
    }

    #[cfg(target_os = "linux")]
    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len().try_into().unwrap());
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, *data).unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    #[cfg(windows)]
    fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (path, data) in files {
            zip.start_file(*path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_binary_is_unpacked_and_nothing_else() {
        let dir = "jellocal-0.2.0-target";
        let binary = format!("{dir}/{BINARY}");
        let readme = format!("{dir}/README.md");
        let archive = archive(&[(&readme, b"readme"), (&binary, b"new binary")]);
        assert_eq!(unpack(&archive).unwrap(), b"new binary");
        let without = self::archive(&[(&readme, b"readme")]);
        assert!(unpack(&without).is_err(), "no binary");
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_binary_is_swapped_in() {
        let dir = std::env::temp_dir().join(format!("jellocal-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(BINARY);
        std::fs::write(&exe, b"old").unwrap();
        let archive = archive(&[(&format!("jellocal-0.2.0-target/{BINARY}"), b"new")]);
        replace_binary(&exe, &archive).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new");
        assert!(
            !dir.join(format!(".{BINARY}.update")).exists(),
            "nothing is left behind"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn every_file_below_the_top_directory_is_unpacked() {
        let dir = "jellocal-0.2.0-target";
        let archive = archive(&[
            (&format!("{dir}/{BINARY}"), b"exe"),
            (&format!("{dir}/gstreamer-1.0-0.dll"), b"dll"),
            (
                &format!("{dir}/lib/gstreamer-1.0/gstplayback.dll"),
                b"plugin",
            ),
            ("stray.txt", b"outside the top directory"),
            (&format!("{dir}/README.md"), b"docs"),
        ]);
        let mut files = unpack_all(&archive).unwrap();
        files.sort();
        // Sorted like `files`.
        let expected: Vec<(std::path::PathBuf, Vec<u8>)> = vec![
            ("gstreamer-1.0-0.dll".into(), b"dll".to_vec()),
            (BINARY.into(), b"exe".to_vec()),
            (
                Path::new("lib/gstreamer-1.0/gstplayback.dll").to_owned(),
                b"plugin".to_vec(),
            ),
        ];
        assert_eq!(files, expected);
        let without = self::archive(&[(&format!("{dir}/README.md"), b"readme")]);
        assert!(unpack_all(&without).is_err(), "no executable");
    }
}
