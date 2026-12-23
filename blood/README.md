# Jellocal in Blood

The app in `../src`, rebuilt in [Blood](https://github.com/anomalyco/blood) 0.0.19 on its own UI library, to compare the two
(`../bench`). It opens the same `jellocal.db` and keeps tokens in the same Keychain entries. An experiment, not a release: Blood is
pre-alpha and its TLS is unaudited.

```sh
cd blood && blood build jellocal.main -o jellocal && ./jellocal   # needs Homebrew's gstreamer and libass on a Mac
```

| Package | What | From |
|---|---|---|
| `jf` | Jellyfin's types and the rules over them, no I/O | `src/jellyfin`, `details`, `queue`, `chapters`, `subtitles`... |
| `jstore` | the database and files | `src/store.rs` |
| `jnet` | the server client and downloads | `src/jellyfin/mod.rs`, `downloads.rs` |
| `jplayer` | playback, calling GStreamer and libass directly, with C for what needs their macros, CoreVideo or AppKit | `src/player`, `subtitles/ass.rs` |
| `jsystem` | controllers, media keys, now playing, appearance, keeping the display on, the folder picker, opening links and the secret store | `src/gamepad.rs`, Rune |
| `jupdate` | releases and versions | `src/updates` |
| `app` | window, state, views, workers | `src/app.rs`, `ui.rs`, `artwork.rs` |

Tests: `blood test jf`, and so on per package. `app`'s drive its pages without a window (`app/rig_tests.blood`).
`JELLOCAL_LOOK=light` or `dark` overrides the system's appearance; `JELLOCAL_REPOSITORY=owner/name` turns on the update check.

## Different from the Rust app

- An update is announced and its page opened, never installed: there are no Blood releases to install.
- Rows wider than the window move along by whole cards, with buttons at their end, since Blood UI doesn't scroll sideways.
- HDR goes to a video layer of the system's under the window, on an HDR display only, and needs no restart. On Windows its white is as
  bright as the desktop's; on Linux it's brought down to SDR. Checked with HDR files, but not yet seen on a display offering more than
  SDR white.
- Media keys work while the window is behind others.
- Text can't be selected, and it looks like Blood UI's kit, not Rune's.

On Windows a second copy opened by mistake can't use the database, which its SQLite library lets one program open at a time there: it says
so, and keeps nothing.

What Blood UI 0.0.19 lacks on Linux, and what the app does about it: it can't watch a descriptor, so the main loop looks at the wake
pipe every 16 ms (4 while playing), as it does on Windows; it has no textures to bind, so each video frame replaces a picture; it draws no symbols, so
`app/icons.blood` does; and it holds 256 pictures, so the cache stops at 220.

On Linux, `blood build` needs Clang 19 or later, wgpu-native v29 in `/usr/local`, and a way round a bug in Blood 0.0.19: it compiles
its own `ui` package's C with inline assembly turned off, which that package's Linux code needs.

On Windows it needs Visual Studio's build tools, LLVM's Clang and GStreamer's MSVC build, whose folders `INCLUDE`, `LIB` and `PATH` have
to name (`jplayer/package.blood` says which), Git with `core.autocrlf` off, and a `package.lock` made there with `blood pkg lock`:
Blood's hashes of some packages differ from the ones made on macOS and Linux. To ship it, from a prompt with those tools:

```bat
blood build jellocal.main -o dist\jellocal.exe
editbin /subsystem:windows dist\jellocal.exe
python ..\scripts\gstreamer.py bundle --root C:\gstreamer --dest dist --binary dist\jellocal.exe
```

`editbin` is for the console window Blood 0.0.19 would open beside the app, having no option against it. Nor can its `ui.desktop` be
linked there (it refuses LLVM's own `intrin.h`, which that package includes), so `jsystem` does that package's part everywhere.
