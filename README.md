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

On Windows (x86_64), run the installer, `jellocal-<version>-x86_64-pc-windows-msvc-setup.exe`,
from the [latest release](https://github.com/mattsverse/jellocal/releases/latest). It installs
for your user only, into `%LOCALAPPDATA%\Programs\Jellocal`, without administrator rights, and adds
Jellocal to the Start menu and to Settings → Apps, where it's uninstalled. `/S` installs
silently. The app then updates itself. Uninstalling keeps your downloads, settings and sign-ins.
The installer isn't code-signed yet, so SmartScreen may warn before it runs (*More info* → *Run
anyway*). Releases up to 0.6.0 have no installer: unzip
`jellocal-<version>-x86_64-pc-windows-msvc.zip` and run `jellocal.exe` inside.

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

On Linux, displaying video requires a Vulkan driver. The interface can open without one, but
video won't appear. If your GPU lacks Vulkan support, try Mesa's software driver (Lavapipe),
available in `mesa-vulkan-drivers` on Debian, Ubuntu and Fedora.

HDR (HDR10, HDR10+, HLG, and Dolby Vision with an HDR10, HLG or SDR base layer, profile 7's
included) plays as it is and is tone-mapped to the display; only Dolby Vision profile 5, which
has no such base layer, is converted by the server. On macOS, video decoded by the hardware (VideoToolbox) is drawn straight
from the decoder's memory, without a copy.

Jellocal plays through GStreamer everywhere: it plays what Jellyfin libraries hold (AV1, VP9,
Opus, DTS, TrueHD, Matroska, WebM...) without the server converting it, and switches audio tracks
within the file. Building needs GStreamer's development files, libass 0.17.3 or later and libclang for the
Rust bindings. The official GStreamer development packages include libass. On Windows, install
LLVM with libclang on PATH. On macOS, the Xcode command line tools provide libclang.

On Linux, install the development headers and plugin sets. Debian 12 and Ubuntu 24.04 ship
libass 0.17.1. On those releases, install a newer libass and its development files before building.

- Debian 13 or Ubuntu 26.04 and later: `apt install libass-dev libclang-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav libxkbcommon-dev libwayland-dev libudev-dev`
- Fedora: `dnf install libass-devel clang-devel gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-libav libxkbcommon-devel wayland-devel systemd-devel`
- Arch: `pacman -S libass clang gstreamer gst-plugins-base gst-plugins-good gst-plugins-bad gst-libav libxkbcommon wayland systemd-libs`

(`libudev` finds game controllers.)

macOS and Windows releases carry the parts of GStreamer they use, from the official binaries.
To build one locally, fetch those and point the build at them:

```sh
python3 scripts/gstreamer.py fetch --dest ~/gstreamer
GSTREAMER_ROOT=~/gstreamer mise run bundle   # macOS: dist/Jellocal.app
```

On Windows, `GSTREAMER_ROOT=C:/gstreamer bash scripts/package.sh x86_64-pc-windows-msvc` builds
the release archive and installer (with NSIS's `makensis` on PATH). A plain `cargo run` plays through an installed GStreamer instead:
`brew install gstreamer libass` on macOS; on Windows, the one `gstreamer.py fetch` installs (or the MSVC
installer's *Complete* install), with the build and the app pointed at it as CI does, in Git Bash:

```sh
# Where it was installed. PATH takes Git Bash's /c/... form: a C: path's colon would split it.
export PATH="/c/gstreamer/bin:$PATH"   # its DLLs, for the app and the tests
root='C:/gstreamer'                    # pkg-config reads Windows paths
export PKG_CONFIG_PATH="$root/lib/pkgconfig" PKG_CONFIG="$root/bin/pkg-config.exe"
```

(If its `bin` has no `pkg-config.exe`, `choco install pkgconfiglite` gives one: point
`PKG_CONFIG` at `C:/ProgramData/chocolatey/bin/pkg-config.exe` instead.)

Choose **Download series** or **Download season** on a show's or season's page to save all
available episodes at the selected quality. For one episode, open it and choose **Download**.
The series and season pages show downloaded and pending counts. **Cancel downloads** stops
the active and queued episodes for that series or season and keeps saved copies.
Jellocal skips saved and active episodes. You can cancel or retry individual episodes in
**Downloads**. Under **Settings → Downloads**, choose how many files to download at once
(1–4, default 2). Lowering the limit lets active transfers finish.

Downloads keep the original file when this platform can open it; otherwise the server converts it
into a format the installed plugins read (usually MKV for video, MP3 for music). A converted
download can't resume after an interruption and shows no total size, since the server doesn't
know the size ahead of time.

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

### Quick actions on Home

Right-click a film, episode or song under Continue watching or Downloaded for its menu: play or
resume it, start it over, open its page or its series, mark it watched or unwatched, take it off
Continue watching (which clears your place in it on every device), or download it and remove the
download. The Menu key, Shift+F10 and X on a
controller open the same menu on the focused card. A download marked while offline is synced
the next time its server can be reached.

### Choosing libraries on Home

Right-click a library on Home and choose **Hide from Home**. You can also focus the card
and press the Menu key, Shift+F10, or X on a controller to open the same menu.

Turn on **Show all** beside Libraries to see every library without losing your selection.
To keep a hidden library on Home, choose **Show on Home** from its menu. **Show all** stays
on until you turn it off or hide a library. Either action returns you to your selection.

Jellocal remembers the selection on this device for each account and server. Once you
customise Home, new libraries appear under **Show all** until you add them. Hiding a library
only changes the Libraries section. Search, Continue watching and downloads still work as usual.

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

### Speed

Speed, in the player's options menu (the gear), or < / >, plays from 0.5× to 2× in quarter steps,
keeping the pitch: `GStreamer`'s `scaletempo` (in the good plugins) stretches the sound. Audio keeps its speed from one item to the next, and across restarts,
since audiobooks and podcasts are usually all heard at one speed; video starts at 1× each time, as a
speed picked for one lecture rarely suits the next film. The position, the scrub bar and the
progress the server sees stay in the media's own time.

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
position. GStreamer switches between a file's tracks itself. The language last chosen is remembered and played first in later items, falling back
to the server's choice.

The audio button beside Download picks the track a download keeps, defaulting the same way.
Choosing the file's default track at Original quality downloads the file as it is, with every
track, and Linux can switch between them offline. Any other choice has the server convert the
file with only that track.
### Subtitles

Choose a track or Off under Subtitles in the player's options menu. Jellocal renders ASS and SSA
with libass, including positioned text, karaoke, animation and fonts attached to the video. This
works during direct playback. If Jellyfin only offers WebVTT, the player falls back to plain text.
Other text tracks such as SRT also use WebVTT. Choosing a bitmap track (PGS or DVD) restarts
the stream so Jellyfin can burn it into the video.

A new item starts with the language last picked in the player (or none after Off). Until then,
it uses the server's default track. Downloads keep text tracks as `.ass`, `.ssa` or `.vtt` files alongside
the video, including any available subtitle fonts. Older downloads keep their plain text until
downloaded again. Bitmap tracks are available only when streaming.

## Packaging

Releases follow [Postden](https://github.com/mattsverse/postden)'s scheme, with its scripts.

```sh
mise run bundle -- --universal   # dist/Jellocal.app for Apple silicon and Intel (ad hoc signed)
mise run package -- x86_64-unknown-linux-gnu   # dist/jellocal-<v>-<target>.tar.gz, and on Linux .deb/.rpm
mise run icons                   # re-render assets/icons/icon.svg into the .icns, Linux PNGs and .ico
```

The macOS bundle and the Windows archive need `GSTREAMER_ROOT` set to the GStreamer they carry
(see [Platform notes](#platform-notes)).

Release CI builds the Apple silicon and Intel executables in parallel on macOS. A third Mac
combines them with `lipo` and checks the universal app before signing it.

Each Linux, Windows and macOS release target can reuse compiled Cargo dependencies for up to
14 days. The [dependency lookup](scripts/release_deps.py) matches the target, Rust and native
toolchains, and Cargo dependencies. It also checks the system development libraries on Linux,
the verified SDK and CRT digest on Windows, and the GStreamer setup on Windows and macOS.
Jellocal is rebuilt every time, so bumping its version alone keeps the same key.

Published builds only reuse artifacts from successful scheduled nightlies and release-please
pushes on `main`. Dry runs use manual Release runs on the selected branch. The dependency
archives exclude the app and packaged files and stay separate from the published assets.

CI cross-compiles the Windows executable on Linux with `cargo-xwin`. To reproduce the ZIP and the
installer, install the system packages (`nsis` among them) and the pinned version of `innex` from
the Windows build step in
[release.yml](.github/workflows/release.yml). Run these commands with mise active and `innex` on
your PATH. The build downloads Microsoft's SDK and CRT under the
[Microsoft license linked by cargo-xwin](https://github.com/rust-cross/cargo-xwin#cargo-xwin).

```sh
rustup target add x86_64-pc-windows-msvc
python scripts/gstreamer.py fetch --windows --dest ~/gstreamer-msvc
GSTREAMER_ROOT=~/gstreamer-msvc bash scripts/package.sh x86_64-pc-windows-msvc
```

Each Windows build downloads the pinned x64 SDK and CRT directly from Microsoft and verifies
their SHA-256 before compilation. The development files stay in the runner's temporary directory.
When updating the versions in [release.yml](.github/workflows/release.yml), verify the contents
of a fresh download and update the digest there too.

The build links against the MSVC libraries from the same GStreamer installer as Windows CI. A Windows
runner unpacks the finished ZIP and checks the formats with only the packaged DLLs and plugins
available. A failed check blocks publication.

The installer ([assets/windows/installer.nsi](assets/windows/installer.nsi)) is built with NSIS
from the same files as the ZIP. It installs per user, so the app can still write to its folder and
update itself. Like an update, upgrading or uninstalling removes only the files the installed
release listed in `jellocal-files.txt`, so nothing else in the chosen folder is touched. The same
Windows runner installs it over a folder an older release filled, checks the formats from the
installed copy and what it registered, then uninstalls it and checks what's left.

The Info.plist comes from `assets/macos/Info.plist`. It lets media and local-network requests
through App Transport Security, since Jellyfin servers are often plain `http://` on the LAN.
CI signs, notarizes and staples the app and its `.dmg` with `scripts/sign-macos.sh`. Linux
packages (`assets/linux/nfpm.yaml`) depend on GStreamer and its plugins.

## Releases, nightlies and updates

**Test a release build.** In Actions → Release → Run workflow, select the branch and leave the
tag empty. This builds the selected commit and runs the native package checks. The artifacts
include an ad hoc signed macOS ZIP. The run skips Developer ID signing, notarization, DMG
creation, publishing and Homebrew updates.

**Retry an older draft.** For an unpublished tag that predates Windows cross-compilation or the
Windows installer, rerun the failed jobs in the original release run so the workflow matches the
tagged build scripts.
If the run has expired, use `gh workflow run release.yml --ref "$tag" -f tag="$tag"` with the
existing tag. This runs the workflow from that tag and publishes the release on success.

**Stable.** Commit with conventional messages (the lefthook `commit-msg` hook checks them).
release-please keeps a release PR on `main`; merging it creates a draft release and its tag,
and `.github/workflows/release.yml` builds every platform from that tag, attaches the assets with
a `SHA256SUMS`, and publishes the release. A published release's assets never change. Once it's
published, `.github/workflows/homebrew.yml` points `Casks/jellocal.rb` (the universal `.dmg`) and
`Formula/jellocal.rb` (the Linux archives) in
[mattsverse/homebrew-tap](https://github.com/mattsverse/homebrew-tap) at it, writing them with
`scripts/release.py cask` and `scripts/release.py formula` from the published `SHA256SUMS`. To
redo only the tap update, run the Publish Homebrew formula and cask workflow with the tag.

**Nightly.** `.github/workflows/nightly.yml` checks `main` every 30 minutes. It publishes a
pre-release when the app has changed and at least six hours have passed since the last
nightly was published. Website-only changes still skip the build. Set the repository
variable `PAUSE_NIGHTLY` to `true` to pause automatic builds. Running Nightly manually on
`main` bypasses the pause and the six-hour wait.

Tags keep the form `v<next patch>-nightly.<commit time>`. Each nightly lists changes since
the previous published nightly, starting from the stable tag for the first build after a
release. The newest 24 nightlies are kept. The updater combines their notes for skipped
builds and uses the stable changelog once it covers those builds.

**Release highlights.** With `OPENAI_API_KEY` configured, the publish job sends the draft's
change descriptions to the OpenAI Responses API (`gpt-6.1-terra`, storage disabled). For both
tracks, `scripts/release_notes.py` selects up to five user-facing highlights. The update dialog
links to the full changelog, which GitHub displays below the highlights in a collapsible section.
If the key is missing, the request fails or the summary is unusable, the release keeps its
original notes. This step leaves `CHANGELOG.md` untouched.

**Updates.** Release builds check GitHub's releases every six hours and on demand (Settings →
Updates), on the **Stable** or **Nightly** track. Nightly also offers the nightlies leading up to
the next release; going back to Stable from a nightly waits for that release rather than going
back. The download is checked against the release's `SHA256SUMS`; on macOS the new app must
also pass `codesign --verify`, Gatekeeper (notarized) and come from the same Developer ID team
as the running one, then it replaces the `.app` and restarts. Linux and Windows archives replace
the binary. A Windows copy from the installer updates the same way; on its next start it records
the new version in its Settings → Apps entry. The Homebrew cask's app updates itself the same way (the cask says `auto_updates`); a
Homebrew formula install (Linux) is left to `brew upgrade`, a `.deb`/`.rpm` install to the package
manager, and builds from source never update.

### One-time repository setup

Repository secrets

- `OPENAI_API_KEY` (optional) enables release highlights. Use a project key with permission
  to create Responses. Only the summary step receives the key.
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
- `src/player/`: playback through GStreamer, drawn into a Rune `NativeSurface`.
- `src/subtitles.rs` and `src/subtitles/` handle track selection, WebVTT/SRT cues and ASS rendering.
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
