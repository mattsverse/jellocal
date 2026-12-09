# Jellocal

A desktop Jellyfin client built with [Rune](https://github.com/anomalyco/rune). Sign in with Quick
Connect, browse your libraries, stream, and download for offline use. A downloaded item always
plays from the local file, whether or not the server is reachable.

## Installing

With [Homebrew](https://brew.sh) on macOS (Apple silicon and Intel), install the signed,
notarized app into Applications with the cask:

```sh
brew install --cask mattsverse/tap/jellocal
```

With Homebrew on Linux (x86_64 and aarch64), use the formula. It installs only the binary, so
GStreamer's plugins come from the system's packages (see [Platform notes](#platform-notes)):

```sh
brew install mattsverse/tap/jellocal
```

Otherwise, download the `.dmg`, the `.deb`/`.rpm` or an archive from the
[latest release](https://github.com/mattsverse/jellocal/releases/latest).

## Running

```sh
cargo run --release
```

Data (session, downloads, artwork) lives in the platform data directory (`~/Library/Application
Support/jellocal`, `%APPDATA%\jellocal`, `~/.local/share/jellocal`), or in `$JELLOCAL_DATA_DIR`. The
access token is kept in the OS credential store (Keychain, Credential Manager, Secret Service).

### Platform notes

| | Playback engine | Plays directly | Otherwise |
|---|---|---|---|
| macOS | GStreamer carried in the app, drawn into a Rune `NativeSurface` | What its plugins decode: the usual containers and codecs (see below) | Server transcodes to MKV |
| Windows | GStreamer carried in the app, as on macOS | As on macOS | Server transcodes to MKV |
| Linux | The system's GStreamer, as on macOS | Whatever the installed plugins decode | Server transcodes to MKV |

HDR (HDR10, HDR10+, HLG, and Dolby Vision with an HDR10, HLG or SDR base layer, profile 7's
included) plays as it is and is tone-mapped to the display; only Dolby Vision profile 5, which
has no such base layer, is converted by the server. On macOS, video decoded by the hardware (VideoToolbox) is drawn straight
from the decoder's memory, without a copy.

On Linux, building needs GStreamer's development headers, and playback needs the plugin sets:

- Debian/Ubuntu: `apt install libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav libxkbcommon-dev libwayland-dev libudev-dev`
- Fedora: `dnf install gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-libav libxkbcommon-devel wayland-devel systemd-devel`
- Arch: `pacman -S gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav libxkbcommon wayland systemd-libs`

(`libudev` finds game controllers.)

Releases play through GStreamer on macOS and Windows too, and carry the parts of it they use: it
plays what Jellyfin libraries hold (AV1, VP9, Opus, DTS, TrueHD, Matroska, WebM...) without the
server converting it, switches audio tracks within the file, and changes speed on Windows. To
build the same locally, fetch the official GStreamer binaries and point the build at them:

```sh
python3 scripts/gstreamer.py fetch --dest ~/gstreamer
GSTREAMER_ROOT=~/gstreamer mise run bundle   # macOS: dist/Jellocal.app
```

On Windows, `GSTREAMER_ROOT=C:/gstreamer bash scripts/package.sh x86_64-pc-windows-msvc` builds
the release archive. A plain `cargo run --features gstreamer` plays through an installed
GStreamer instead: `brew install gstreamer` on macOS; on Windows, the one `gstreamer.py fetch`
installs (or the MSVC installer's *Complete* install), with the build and the app pointed at it
as CI does, in Git Bash:

```sh
# Where it was installed. PATH takes Git Bash's /c/... form: a C: path's colon would split it.
export PATH="/c/gstreamer/bin:$PATH"   # its DLLs, for the app and the tests
root='C:/gstreamer'                    # pkg-config reads Windows paths
export PKG_CONFIG_PATH="$root/lib/pkgconfig" PKG_CONFIG="$root/bin/pkg-config.exe"
```

(If its `bin` has no `pkg-config.exe`, `choco install pkgconfiglite` gives one.) Without the
feature, macOS plays through AVFoundation and Windows through Media Foundation.

Downloads keep the original file when this platform can open it; otherwise the server converts it
(MP4 on macOS, MKV elsewhere). A converted download can't resume after an interruption and shows
no total size, since the server doesn't know the size ahead of time.

Quick Connect must be enabled on the server (Dashboard → General). Downloading respects the
account's "Allow media downloading" permission.

### Where downloads go

Settings → Downloads picks the folder (the system folder picker; Rune's `native-file-dialog`
feature). It defaults to `media/` in the data directory. Choosing another folder moves the
downloads already there in the background (a rename on one disk, a copy across disks), and
each download remembers its folder: one on a drive that's unplugged is kept, shown as
unavailable, and plays again once the drive is back.

### Downloads that outlive the app, and watched positions

Downloads, sign-ins and settings are kept in one SQLite database, `jellocal.db` in the data
directory (its schema is the numbered files in `migrations/`); access tokens stay in the OS
credential store, one per server. A download in progress picks up again the next time the app
reaches its server, while that server is the one in use: an original's download continues from its `.part` file with an HTTP range
request; a converted one (any quality below Original) starts over, as the server converts it
afresh. Half-written files nothing will continue are deleted at launch.

Watching a download records the position with the time it changed. When its server is the one
in use and can be reached (at launch, on Retry, and after watching), each download's position is compared with the
server's: whichever changed last wins. A newer local one, such as one watched offline, is sent
with the time it was watched (so Jellyfin shows when it happened, not when it synced); a newer
server one, watched further on another device, becomes the download's resume point. Finishing it
marks it played.

### Sorting and filtering

A library's Sort menu orders it by name, date added, release date, year, community or critic
rating, runtime, date played, or at random, either way round; Filter narrows it to unplayed,
played or in-progress items, favourites, and the genres, years and (for films and shows) parental
ratings the server lists for it (`/Items/Filters`). Each library offers the ones that suit it:
music has no watched state, shows nothing to resume, and a library listed a folder at a time
(home videos, say) no genre or year lists. One sorted by date played or filtered by watched
state is listed again after something plays. The server sorts and filters (`/Items`), so
pages load as before, and a page still on its way from before a change is dropped. Each
library's choice is remembered per server. Series, seasons, albums and playlists keep their own
order. Random draws one order when it's picked and pages through it, so nothing repeats.

### Original downloads on macOS

macOS's player can't open Matroska, so an *Original* download of an `.mkv` is repackaged by the
server into MP4: H.264 or HEVC video is copied as it is (no quality lost), and only what must
change (Opus or DTS audio, say) is converted, at a generous bitrate. HEVC copied this way is
tagged `hev1`, which Apple's players show no picture for, so the app renames that one tag to
`hvc1` when the download finishes (as `ffmpeg -tag:v hvc1` would). A server's *Internet streaming
bitrate limit* still applies to these conversions when you reach it remotely; on Windows and
Linux, Matroska plays directly and the file is downloaded as it is.

### Speed

Speed, in the player's options menu (the gear), or < / >, plays from 0.5× to 2× in quarter steps,
keeping the pitch: `AVFoundation` stretches the sound on macOS, and `GStreamer`'s `scaletempo` (in
the good plugins) on Linux. Audio keeps its speed from one item to the next, and across restarts,
since audiobooks and podcasts are usually all heard at one speed; video starts at 1× each time, as a
speed picked for one lecture rarely suits the next film. The position, the scrub bar and the
progress the server sees stay in the media's own time. Windows has no speed control: Rune's Media
Foundation player plays sound only at 1×, so anything faster or slower would be silent.

### Chapters, intros and credits

An item's chapters show as marks on the scrub bar and in the player's chapter list. On Jellyfin
10.10 and later, media segments (intros, recaps, credits, previews and commercials, as a plugin
such as Intro Skipper marks them) bring up a "Skip intro" (etc.) button while playback is inside
one; Settings → Intros and credits sets each kind to show the button, skip by itself, or do
nothing. Older servers have no segments, and everything else works as before. Both are saved
with a download, so they work offline; a download made before this is filled in the next time
it plays with the server reachable.

### Up next

Near the end of an episode, an *Up next* card shows the next one with a countdown (20 s of
playback, so pausing pauses it), with **Play now** and **Cancel**; when it runs out, the next
episode plays, into the next season too. When the server has the credits marked (an outro
segment, Jellyfin 10.10+ with a plugin such as Intro Skipper), the card shows as they start, and
the rest of the credits are skipped; otherwise it shows 20 s before the end. At the end of a song,
the album's next track plays. Settings → Playback turns this off. The player's previous and next
buttons (and Shift+P / Shift+N, or the media keys) move through the same order.

The order comes from the server, or, when it can't be reached, from the downloads, and only what
can play is offered: with no server, the next *downloaded* episode. Moving on from the credits
counts as watching to the end, so the episode is marked played (on the server, or locally to be
synced later), even before the server's own 90% mark.

### Quality

Streams and downloads each have a quality: Original, or a cap from 1080p at 20 Mbps down to 360p
at 720 kbps (Settings → Playback, the player's options button, and the button beside Download).
A capped stream transcodes only when the source is over the cap; a capped download is always
converted. Jellyfin sizes transcodes by width, so the cap is sent as a 16:9 width and a height.

### Audio tracks

When an item has more than one audio track, Audio, in the player's options menu (the gear), lists
them (language, codec, channels, and a title such as "Commentary"), and switching keeps the
position. GStreamer switches between a file's tracks itself. Rune's player only plays a file's
default track, so on macOS and Windows another track is streamed by the server (copying the video
where it can). The language last chosen is remembered and played first in later items, falling back
to the server's choice.

The audio button beside Download picks the track a download keeps, defaulting the same way.
Choosing the file's default track at Original quality downloads the file as it is, with every
track, and Linux can switch between them offline. Any other choice has the server convert the
file with only that track.
### Subtitles

Subtitles, in the player's options menu (the gear), lists the item's subtitle tracks, and Off. Text
tracks (SRT, ASS, WebVTT, embedded in the file or beside it) are fetched from the server as WebVTT
and drawn by the app over the video, so they look the same with every playback engine. Bitmap tracks
(PGS, DVD) can't be sent as text: choosing one restarts the stream as a transcode with the track
burned in.

A new item starts with the language last picked in the player (or none, after Off); until one
is picked, it's the track the server chooses from the account's own subtitle settings. Downloads
keep their text tracks as `.vtt` files beside the media, so they show offline too; bitmap tracks
aren't kept.

## Packaging

Releases follow [Postden](https://github.com/mattsverse/postden)'s scheme, with its scripts.

```sh
mise run bundle -- --universal   # dist/Jellocal.app for Apple silicon and Intel (ad hoc signed)
mise run package -- x86_64-unknown-linux-gnu   # dist/jellocal-<v>-<target>.tar.gz, and on Linux .deb/.rpm
mise run icons                   # re-render assets/icons/icon.svg into the .icns and Linux PNGs
```

The Info.plist comes from `assets/macos/Info.plist`. It lets media and local-network requests
through App Transport Security, since Jellyfin servers are often plain `http://` on the LAN.
CI signs, notarizes and staples the app and its `.dmg` with `scripts/sign-macos.sh`. Linux
packages (`assets/linux/nfpm.yaml`) depend on GStreamer and its plugins.

## Releases, nightlies and updates

**Stable.** Commit with conventional messages (the lefthook `commit-msg` hook checks them).
release-please keeps a release PR on `main`; merging it creates a draft release and its tag,
and `.github/workflows/release.yml` builds every platform from that tag, attaches the assets with
a `SHA256SUMS`, and publishes the release. A published release's assets never change. Once it's
published, `.github/workflows/homebrew.yml` points `Casks/jellocal.rb` (the universal `.dmg`) and
`Formula/jellocal.rb` (the Linux archives) in
[mattsverse/homebrew-tap](https://github.com/mattsverse/homebrew-tap) at it, writing them with
`scripts/release.py cask` and `scripts/release.py formula` from the published `SHA256SUMS`. To
redo only the tap update, run the Publish Homebrew formula and cask workflow with the tag.

**Nightly.** `.github/workflows/nightly.yml` tags `main` as `v<next patch>-nightly.<commit time>`
when it has changed since the last nightly and release, builds it the same way as a
pre-release, and keeps only the newest two nightlies.

**Updates.** Release builds check GitHub's releases every six hours and on demand (Settings →
Updates), on the **Stable** or **Nightly** track. Nightly also offers the nightlies leading up to
the next release; going back to Stable from a nightly waits for that release rather than going
back. The download is checked against the release's `SHA256SUMS`; on macOS the new app must
also pass `codesign --verify`, Gatekeeper (notarized) and come from the same Developer ID team
as the running one, then it replaces the `.app` and restarts. Linux and Windows archives replace
the binary. The Homebrew cask's app updates itself the same way (the cask says `auto_updates`); a
Homebrew formula install (Linux) is left to `brew upgrade`, a `.deb`/`.rpm` install to the package
manager, and builds from source never update.

### One-time repository setup

Repository secrets, the same as Postden's:

- `RELEASE_PLEASE_TOKEN`: a token that can open PRs and create releases (a fine-grained PAT
  with contents and pull-request write access). Unlike the default token, its PRs and releases
  trigger the other workflows.
- `APPLE_CERTIFICATE_P12` (a *Developer ID Application* certificate and key, base64),
  `APPLE_CERTIFICATE_PASSWORD`, `APPLE_ID`, `APPLE_TEAM_ID` and `APPLE_APP_SPECIFIC_PASSWORD`.
  Releases need them: macOS updates only install a notarized app from the same team.
- `HOMEBREW_TAP_TOKEN`: a fine-grained PAT with contents read/write on
  `mattsverse/homebrew-tap`, to update the cask and formula.

## How it's put together

- `src/jellyfin/`: blocking API client, response types, and the per-platform device profile that
  tells the server what we can decode.
- `src/store.rs`: session, download index, on-disk layout.
- `src/downloads.rs`: download worker (`.part` file, range resume, poster and backdrop kept with
  the media).
- `src/artwork.rs`: artwork fetch and disk cache (posters, backdrops, cast photos; Rune has no
  native HTTP image loader).
- `src/details.rs`: what an item's page says (facts, credits, its file, progress); the view is
  `ui::detail`.
- `src/player/`: one playback API over Rune's `Player` and the Linux GStreamer backend.
- `src/subtitles.rs`: subtitle tracks, the remembered language, and reading WebVTT/SRT cues.
- `src/jellyfin/browse.rs`: a library's sorts and filters as `/Items` parameters; `src/folders.rs`:
  folders' pages as they arrive, dropping stale ones.
- `src/queue.rs`: what plays next (the series or album order, online or from the downloads) and
  when the *Up next* card shows.
- `src/updates/`: finding releases on GitHub, versions and tracks, and putting an update in
  place (ported from Postden's `postden-update`); `src/updater.rs`: the update state the UI shows.
- `scripts/`: `release.py` (versions and tags), `bundle-macos.sh`, `sign-macos.sh`,
  `package.sh`, `icons.sh`.
- `src/app.rs`: state and flows; `src/ui.rs`: views and keys; `src/nav.rs`: the page stack and
  getting around with the arrows; `src/gamepad.rs`: game controllers, as keys.

## Keys

The whole app works from the keyboard or a game controller, as well as the mouse.

Outside the player, the arrow keys move focus (a ring) to the nearest control that way, across
the header and the page's grids, rows and buttons, scrolling it into view; the first arrow on a
page starts at its first control. Return or Space presses what has focus. Esc or Backspace goes
back (Esc first leaves a text field, or closes an open list), and the page comes back as it was
left: scrolled as far, with the same card focused. Tab and Shift+Tab visit every control in
order, ⌘F (Ctrl+F) opens Search, and typing goes to a focused text field as usual; ↑/↓ leave it.
In a list (a select, a menu) the arrows move within it and Return picks. On the Quick Connect code,
**Copy code** (or ⌘C / Ctrl+C) copies it, to paste on the device that approves it.

In the player: Space or K play/pause (Return too, when no button has focus), ←/→ back 10 s /
forward 30 s, Shift+←/→ or Page Up/Down previous/next chapter, Shift+P / Shift+N previous / next
episode or track, ↑/↓ volume, M mute, < / > slower / faster, F full screen, the Menu key the
options (audio, subtitles, speed, quality), Esc close.

A game controller (Xbox, PlayStation, Switch Pro and the others SDL knows, read with
[gilrs](https://gitlab.com/gilrs-project/gilrs)) stands in for those keys while Jellocal's
window is in front: the d-pad or left stick are the arrows (repeating while held), A is Return,
B is Esc, X (or View) opens the player's options, Y is Search, Start is Space, and the bumpers
are Shift+← / Shift+→ (previous / next chapter in the player). Focus never
animates, so there's nothing for Reduce Motion to turn off.

## Linting and formatting

Clippy runs as strict as it's useful to be: `all`, `pedantic`, `nursery` and `cargo` are errors,
plus a picked set of `restriction` lints (no `unwrap`/`expect`/`panic` outside tests, no bare
`#[allow]`: exceptions use `#[expect(..., reason = "...")]`). The few lints turned off are listed
with reasons in `Cargo.toml`. Formatting is rustfmt's default (100 columns).

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings
lefthook install   # run both before each commit
```

The GStreamer backend only compiles on Linux, so lint it there too.

## Testing

```sh
cargo test                                   # unit tests
eval "$(scripts/test-server.sh)" && cargo test   # plus a live run against a Jellyfin in Docker
JELLOCAL_TEST_UPDATE_REPOSITORY=mattsverse/postden cargo test live_tests   # the updater, against real releases
python3 -m unittest discover -s scripts -p 'test_*.py'
```

The live test signs in with Quick Connect (approving the code as an admin), browses, resolves
stream URLs, reports playback, downloads every movie, checks offline detection, and finds the next
episode (across seasons) and the next track. It also fetches, burns in and downloads the
subtitles of the sample the script makes with an embedded SRT, a PGS track and an external `.srt`.

Rune debug builds can be driven headlessly, which is how the UI flows were checked:

```sh
JELLOCAL_DATA_DIR=/tmp/jl ./target/debug/jellocal --realtime --script flow.json --snap out.png --at 10
```

Headless runs decode video frames with a still-image generator, which can't open HLS, so a
transcoded stream only shows in a real window. `cargo run --example play_url -- <url>` plays a
single URL in a window for that.
