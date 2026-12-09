//! Replacing every file of a Windows install, the app and the `GStreamer` it carries, with a
//! release's. Windows won't overwrite a file that's in use, such as a loaded DLL, but will rename
//! it: each old file is moved aside, under a name ending in [`OLD`], and the new one put in its
//! place. The aside files go once nothing uses them, at the next start ([`clean_up`]).

use std::path::{Path, PathBuf};

use crate::updates::{Error, Result};

/// What an old file, moved aside, ends in.
pub const OLD: &str = ".jellocal-old";
/// What a new file, written but not yet in place, ends in.
const NEW: &str = ".jellocal-new";

/// The folders [`clean_up`] looks in, besides the app's own: where the release keeps the
/// `GStreamer` plugins, its GIO modules and its plugin scanner.
const KEPT_IN: &[&str] = &["lib", "libexec"];

/// Puts `files` (paths relative to `dir`, the folder holding the running executable, with their
/// contents) in place. `exe`, among them, is put in place with `replace_exe`, last, given the new
/// executable's path once written. Every file is written before any is replaced, and the replaced
/// ones are put back if one can't be.
pub fn install(
    dir: &Path,
    files: &[(PathBuf, Vec<u8>)],
    exe: &Path,
    replace_exe: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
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
    if let Err(e) = replace_exe(new_exe) {
        undo(&swapped);
        remove_all(std::iter::once(new_exe));
        return Err(e);
    }
    drop(std::fs::remove_file(new_exe));
    // Whatever isn't in use goes now; the rest at the next start.
    remove_all(swapped.iter().filter_map(|(_, aside)| aside.as_ref()));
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
        install(&dir, &new, Path::new("app.exe"), |staged| {
            std::fs::rename(staged, dir.join("app.exe")).map_err(Error::Io)
        })
        .unwrap();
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
    fn a_failed_executable_puts_everything_back() {
        let dir = temp("folder-undo");
        std::fs::write(dir.join("app.exe"), "old app").unwrap();
        std::fs::write(dir.join("gst.dll"), "old dll").unwrap();
        let new = files(&[
            ("app.exe", "new app"),
            ("gst.dll", "new dll"),
            ("new.dll", "x"),
        ]);
        let failed = install(&dir, &new, Path::new("app.exe"), |_| {
            Err(Error::Install("refused".into()))
        });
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
        assert!(install(&dir, &new, Path::new("app.exe"), |_| Ok(())).is_err());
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
