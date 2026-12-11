---
title: Jellyfin client for Mac | Jellocal
heading: A Jellyfin client for Mac
description: Jellocal is a free, signed and notarized Jellyfin client for macOS on Apple silicon and Intel. Install with Homebrew, stream, or download to watch offline.
summary: Install with Homebrew, what plays directly, and how MKV downloads work on macOS.
platform: macOS
updated: '2026-12-11'
order: 1
---

Jellocal runs on macOS as one universal app for Apple silicon and Intel Macs. It's signed with a
Developer ID and notarized by Apple.

## Install

With [Homebrew](https://brew.sh), install the app into Applications:

```sh
brew install --cask mattsverse/tap/jellocal
```

Or download the `.dmg` from the
[latest release](https://github.com/mattsverse/jellocal/releases/latest). Either way, the app
updates itself.

## What plays directly

Jellocal plays through AVFoundation, macOS's own media engine. MP4 and MOV files
with H.264 or HEVC video play as they are. Anything else is transcoded by your Jellyfin server to
HLS while you watch.

## MKV downloads

AVFoundation can't open Matroska, so an *Original* download of an `.mkv` file is repackaged by
the server into MP4. H.264 or HEVC video is copied without losing quality, and only what has to
change, such as Opus or DTS audio, is converted at a generous bitrate. HEVC copied this way is
retagged `hvc1` when the download finishes, so QuickTime and the other Apple players show the
picture.

The server's *Internet streaming bitrate limit* still applies to these conversions when you reach
it from outside your network.

## Speed and audio tracks

Playback speed goes from 0.5× to 2×, and AVFoundation keeps the pitch. macOS plays a file's
default audio track itself; choosing another track has the server stream it, copying the video
where it can.

## Where your data lives

Downloads, settings and sign-ins are in `~/Library/Application Support/jellocal`. Your access
token is stored in the Keychain.

## Updates

Release builds check GitHub every six hours, or when you ask in Settings → Updates. Before an
update replaces the app, Jellocal checks its download against the release's `SHA256SUMS`, and
checks that the new app passes `codesign --verify` and Gatekeeper (it must be notarized) and
comes from the same Developer ID team as the app you're running.
