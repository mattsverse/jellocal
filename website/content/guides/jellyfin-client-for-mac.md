---
title: Jellyfin client for Mac | Jellocal
heading: A Jellyfin client for Mac
description: Jellocal is a free, signed and notarized Jellyfin client for macOS on Apple silicon and Intel. Plays MKV, AV1 and HDR directly, and downloads to watch offline.
summary: Install with Homebrew, what plays directly, HDR, and how updates are checked.
platform: macOS
updated: '2026-12-12'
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

Jellocal plays through GStreamer, which comes inside the app, so there's nothing else to install.
It plays what Jellyfin libraries usually hold as it is: MKV, MP4, WebM and other containers, with
H.264, HEVC, AV1 or VP9 video and AAC, Opus, DTS, TrueHD or other audio. Your server converts
anything else to MKV while you watch.

Video the Mac's hardware decodes (VideoToolbox) is drawn straight from the decoder's memory,
without a copy.

## HDR

HDR10, HDR10+, HLG and Dolby Vision with an HDR10, HLG or SDR base layer (profile 7 included)
play as they are, tone-mapped to your display. Only Dolby Vision profile 5, which has no such
base layer, is converted by the server.

On a display with HDR headroom, Settings → Playback → *Show HDR at full brightness* lets
highlights go brighter than the interface's white. It uses a little more power, so it's off by
default, and it applies the next time Jellocal starts.

## Speed and audio tracks

Playback speed goes from 0.5× to 2× and keeps the pitch. Jellocal switches between a file's audio
tracks itself, so a download that keeps every track can switch between them offline.

## Game controllers

Xbox, PlayStation, Switch Pro and other controllers work while Jellocal's window is in front.

## Where your data lives

Downloads, settings and sign-ins are in `~/Library/Application Support/jellocal`. Your access
token is stored in the Keychain.

## Updates

Release builds check GitHub every six hours, or when you ask in Settings → Updates. Before an
update replaces the app, Jellocal checks its download against the release's `SHA256SUMS`, and
checks that the new app passes `codesign --verify` and Gatekeeper (it must be notarized) and
comes from the same Developer ID team as the app you're running.
