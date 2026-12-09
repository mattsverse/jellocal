//! Replacing every file of a Windows install, the app and the `GStreamer` it carries, with a
//! release's. Windows won't overwrite a file that's in use, such as a loaded DLL or the running
//! executable, but will rename it: each old file is moved aside, under a name ending in [`OLD`],
//! and the new one put in its place. Each release lists the files it puts there ([`MANIFEST`]);
//! the ones the installed release listed and the new one doesn't are moved aside too, so a
//! plugin it dropped isn't loaded by the new `GStreamer`. Nothing else is touched: the folder
//! may hold other things. The aside files go once nothing uses them, at the next start
//! ([`clean_up`]).

use std::path::{Path, PathBuf};

use crate::updates::{Error, Result};

/// What an old file, moved aside, ends in.
pub const OLD: &str = ".jellocal-old";
/// What a new file, written but not yet in place, ends in.
const NEW: &str = ".jellocal-new";

/// The folders below the app's that the release fills: where it keeps the `GStreamer` plugins,
/// GIO modules and plugin scanner. [`clean_up`] looks in them too.
const KEPT_IN: &[&str] = &["lib", "libexec"];

/// The list of the files a release puts in the app's folder, one path per line relative to it,
/// shipped in its archive (scripts/package.sh writes it).
pub const MANIFEST: &str = "jellocal-files.txt";

/// Puts `files` (paths relative to `dir`, the folder holding the running executable, with their
/// contents) in place. `exe`, among them, replaces `running`, the running executable (whatever
/// it's called), last. Every file is written before any is replaced, and the replaced ones are
/// put back if one can't be.
pub fn install(dir: &Path, files: &[(PathBuf, Vec<u8>)], exe: &Path, running: &Path) -> Result<()> {
    // Read before the new release's list replaces it.
    let previous = previous_files(dir);
    let mut staged = Vec::new();
    let written = files.iter().try_for_each(|(rel, data)| {
        let new = with_suffix(&dir.join(rel), NEW);
        if let Some(parent) = new.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Error::not_writable(parent, e))?;
        }
        std::fs::write(&new, data).map_err(|e| Error::not_writable(&new, e))?;
        staged.push((rel.clone(), new));
        Ok(())
    });
    if let Err(e) = written {
        remove_all(staged.iter().map(|(_, new)| new));
        return Err(e);
    }

    let mut swapped = Vec::new();
    let mut new_exe = None;
    for (rel, new) in &staged {
        if rel == exe {
            new_exe = Some(new);
            continue;
        }
        match swap(new, &dir.join(rel)) {
            Ok(aside) => swapped.push((dir.join(rel), aside)),
            Err(e) => {
                undo(&swapped);
                remove_all(staged.iter().map(|(_, new)| new));
                return Err(e);
            }
        }
    }
    let Some(new_exe) = new_exe else {
        undo(&swapped);
        remove_all(staged.iter().map(|(_, new)| new));
        return Err(Error::Install(format!(
            "the download doesn't hold {}",
            exe.display()
        )));
    };
    let shipped: Vec<&Path> = files.iter().map(|(rel, _)| rel.as_path()).collect();
    if let Err(e) = retire(dir, &previous, &shipped, &mut swapped) {
        undo(&swapped);
        remove_all(std::iter::once(new_exe));
        return Err(e);
    }
    // The running executable can't be overwritten either, but can be renamed like the rest.
    match swap(new_exe, running) {
        Ok(aside) => swapped.push((running.to_owned(), aside)),
        Err(e) => {
            undo(&swapped);
            remove_all(std::iter::once(new_exe));
            return Err(e);
        }
    }
    // Whatever isn't in use goes now; the rest at the next start.
    remove_all(swapped.iter().filter_map(|(_, aside)| aside.as_ref()));
    Ok(())
}

/// The files the installed release listed in its [`MANIFEST`], as paths below the app's folder;
/// none without one (a release from before it, or a folder it never filled), so nothing is
/// retired. Paths that would leave the folder are ignored.
fn previous_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(listed) = std::fs::read_to_string(dir.join(MANIFEST)) else {
        return Vec::new();
    };
    listed
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|p| {
            p.components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
        })
        .collect()
}

/// Whether `a` and `b`, relative paths, name the same file on Windows: the same components,
/// whatever their case.
fn same_name(a: &Path, b: &Path) -> bool {
    let mut a = a.components();
    let mut b = b.components();
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(x), Some(y))
                if x.as_os_str()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&y.as_os_str().to_string_lossy()) => {}
            _ => return false,
        }
    }
}

/// Moves aside the files the installed release listed (`previous`) that the new one doesn't
/// ship, recording each in `swapped` so they can be put back.
fn retire(
    dir: &Path,
    previous: &[PathBuf],
    shipped: &[&Path],
    swapped: &mut Vec<(PathBuf, Option<PathBuf>)>,
) -> Result<()> {
    for rel in previous {
        let path = dir.join(rel);
        // Windows file names ignore case: a release that renamed `Example.dll` to `example.dll`
        // has just put the latter where the former was, and still ships it.
        if shipped.iter().any(|s| same_name(s, rel)) || !path.is_file() {
            continue;
        }
        let aside = free_aside(&path);
        std::fs::rename(&path, &aside).map_err(|e| Error::not_writable(&path, e))?;
        swapped.push((path, Some(aside)));
    }
    Ok(())
}

/// Moves `target` aside, if it's there, and `new` into its place. The aside file, if any.
fn swap(new: &Path, target: &Path) -> Result<Option<PathBuf>> {
    let aside = if target.exists() {
        let aside = free_aside(target);
        std::fs::rename(target, &aside).map_err(|e| Error::not_writable(target, e))?;
        Some(aside)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(new, target) {
        if let Some(aside) = &aside {
            drop(std::fs::rename(aside, target));
        }
        return Err(Error::not_writable(target, e));
    }
    Ok(aside)
}

/// A name to move `target` aside to that isn't taken: an earlier update's aside file may still
/// be there, in use or not cleaned up yet.
fn free_aside(target: &Path) -> PathBuf {
    let first = with_suffix(target, OLD);
    if !first.exists() || std::fs::remove_file(&first).is_ok() {
        return first;
    }
    (1..1000)
        .map(|n| with_suffix(target, &format!("{OLD}{n}")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

/// Puts the files `swapped` replaced back.
fn undo(swapped: &[(PathBuf, Option<PathBuf>)]) {
    for (target, aside) in swapped.iter().rev() {
        drop(std::fs::remove_file(target));
        if let Some(aside) = aside {
            drop(std::fs::rename(aside, target));
        }
    }
}

fn remove_all<'a>(paths: impl Iterator<Item = &'a PathBuf>) {
    for path in paths {
        drop(std::fs::remove_file(path));
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Removes the files an earlier update moved aside, from `dir` (the app's folder) and the
/// folders under it that a release fills. Files still in use stay for next time.
pub fn clean_up(dir: &Path) {
    let mut folders = vec![dir.to_owned()];
    folders.extend(KEPT_IN.iter().map(|f| dir.join(f)));
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            // Only below lib and libexec: the app's own folder may be one, like Downloads,
            // holding much else.
            if kind.is_dir() && folder != dir {
                folders.push(path);
            } else if !kind.is_dir() && is_aside(&path) {
                drop(std::fs::remove_file(&path));
            }
        }
    }
}

fn is_aside(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.rsplit_once(OLD))
        .is_some_and(|(_, n)| n.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jellocal-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(list: &[(&str, &str)]) -> Vec<(PathBuf, Vec<u8>)> {
        list.iter()
            .map(|(p, d)| (PathBuf::from(p), d.as_bytes().to_vec()))
            .collect()
    }

    fn read(dir: &Path, rel: &str) -> String {
        std::fs::read_to_string(dir.join(rel)).unwrap()
    }

    #[test]
    fn every_file_is_replaced_and_new_ones_added() {
        let dir = temp("folder-all");
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(dir.join("gst.dll"), "old dll").unwrap();
        std::fs::write(dir.join("mine.txt"), "the user's").unwrap();
        let new = files(&[
            ("app.exe", "new app"),
            ("gst.dll", "new dll"),
            ("lib/gstreamer-1.0/plugin.dll", "new plugin"),
        ]);
        install(&dir, &new, Path::new("app.exe"), &dir.join("app.exe")).unwrap();
        assert_eq!(read(&dir, "app.exe"), "new app");
        assert_eq!(read(&dir, "gst.dll"), "new dll");
        assert_eq!(read(&dir, "lib/gstreamer-1.0/plugin.dll"), "new plugin");
        assert_eq!(read(&dir, "mine.txt"), "the user's", "not the release's");
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["app.exe", "gst.dll", "lib", "mine.txt"],
            "nothing aside"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_running_executable_is_replaced_whatever_its_name() {
        let dir = temp("folder-renamed");
        std::fs::write(dir.join("Jellocal (1).exe"), "old app").unwrap();
        let new = files(&[("app.exe", "new app")]);
        install(
            &dir,
            &new,
            Path::new("app.exe"),
            &dir.join("Jellocal (1).exe"),
        )
        .unwrap();
        assert_eq!(read(&dir, "Jellocal (1).exe"), "new app");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn files_the_last_release_listed_are_retired_and_put_back_on_failure() {
        let dir = temp("folder-retire");
        let plugins = dir.join("lib/gstreamer-1.0");
        let other = dir.join("lib/other-app");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(plugins.join("kept.dll"), "old").unwrap();
        std::fs::write(plugins.join("dropped.dll"), "old").unwrap();
        std::fs::write(other.join("config.toml"), "another app's").unwrap();
        std::fs::write(
            dir.join(MANIFEST),
            "app.exe\nlib/gstreamer-1.0/kept.dll\nlib/gstreamer-1.0/dropped.dll\n../outside\n",
        )
        .unwrap();
        let new = files(&[
            ("app.exe", "new app"),
            ("lib/gstreamer-1.0/kept.dll", "new"),
            (MANIFEST, "app.exe\nlib/gstreamer-1.0/kept.dll\n"),
        ]);
        let failed = install(&dir, &new, Path::new("app.exe"), &dir.join("gone/app.exe"));
        assert!(failed.is_err());
        assert_eq!(
            read(&dir, "lib/gstreamer-1.0/dropped.dll"),
            "old",
            "put back"
        );
        install(&dir, &new, Path::new("app.exe"), &dir.join("app.exe")).unwrap();
        assert_eq!(read(&dir, "lib/gstreamer-1.0/kept.dll"), "new");
        assert!(
            !plugins.join("dropped.dll").exists(),
            "listed last time: retired"
        );
        assert_eq!(
            read(&dir, "lib/other-app/config.toml"),
            "another app's",
            "never listed: left alone"
        );
        assert_eq!(
            read(&dir, MANIFEST),
            "app.exe\nlib/gstreamer-1.0/kept.dll\n"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_renamed_only_in_case_is_kept() {
        let dir = temp("folder-case");
        std::fs::create_dir_all(dir.join("lib")).unwrap();
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(dir.join("lib/Example.dll"), "old").unwrap();
        std::fs::write(dir.join(MANIFEST), "app.exe\nlib/Example.dll\n").unwrap();
        let new = files(&[("app.exe", "new app"), ("lib/example.dll", "new")]);
        install(&dir, &new, Path::new("app.exe"), &dir.join("app.exe")).unwrap();
        assert_eq!(
            read(&dir, "lib/example.dll"),
            "new",
            "not retired as the old name"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_a_list_nothing_is_retired() {
        let dir = temp("folder-nolist");
        let plugins = dir.join("lib/gstreamer-1.0");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(plugins.join("unknown.dll"), "old").unwrap();
        let new = files(&[("app.exe", "new app")]);
        install(&dir, &new, Path::new("app.exe"), &dir.join("app.exe")).unwrap();
        assert_eq!(read(&dir, "lib/gstreamer-1.0/unknown.dll"), "old");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Windows lets the running executable be renamed (not overwritten or deleted), which
    /// replacing it relies on: this test's own executable is moved aside and back.
    #[cfg(windows)]
    #[test]
    fn the_running_executable_can_be_moved_aside() {
        let exe = std::env::current_exe().unwrap();
        let aside = with_suffix(&exe, OLD);
        std::fs::rename(&exe, &aside).unwrap();
        std::fs::rename(&aside, &exe).unwrap();
    }

    #[test]
    fn a_failed_executable_puts_everything_back() {
        let dir = temp("folder-undo");
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(dir.join("gst.dll"), "old dll").unwrap();
        let new = files(&[
            ("app.exe", "new app"),
            ("gst.dll", "new dll"),
            ("new.dll", "x"),
        ]);
        // The running executable is somewhere it can't be moved from: a folder that isn't there.
        let failed = install(
            &dir,
            &new,
            Path::new("app.exe"),
            &dir.join("gone").join("app.exe"),
        );
        assert!(failed.is_err());
        assert_eq!(read(&dir, "app.exe"), "old app");
        assert_eq!(read(&dir, "gst.dll"), "old dll");
        assert!(!dir.join("new.dll").exists(), "added files go too");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "nothing left over"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn without_the_executable_nothing_changes() {
        let dir = temp("folder-noexe");
        std::fs::write(dir.join("gst.dll"), "old dll").unwrap();
        let new = files(&[("gst.dll", "new dll")]);
        assert!(install(&dir, &new, Path::new("app.exe"), &dir.join("app.exe")).is_err());
        assert_eq!(read(&dir, "gst.dll"), "old dll");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clean_up_removes_only_aside_files_where_the_release_puts_files() {
        let dir = temp("folder-clean");
        let plugins = dir.join("lib/gstreamer-1.0");
        let other = dir.join("photos");
        std::fs::create_dir_all(&plugins).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        for f in [
            dir.join(format!("gst.dll{OLD}")),
            dir.join(format!("gst.dll{OLD}2")),
            plugins.join(format!("plugin.dll{OLD}")),
            dir.join("keep.dll"),
            dir.join(format!("notes{OLD}.txt")),
            other.join(format!("x{OLD}")),
        ] {
            std::fs::write(f, "").unwrap();
        }
        clean_up(&dir);
        assert!(!dir.join(format!("gst.dll{OLD}")).exists());
        assert!(!dir.join(format!("gst.dll{OLD}2")).exists());
        assert!(!plugins.join(format!("plugin.dll{OLD}")).exists());
        assert!(dir.join("keep.dll").exists());
        assert!(
            dir.join(format!("notes{OLD}.txt")).exists(),
            "not an aside name"
        );
        assert!(
            other.join(format!("x{OLD}")).exists(),
            "not the release's folder"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
