---
title: Jellyfin client for Windows | Jellocal
heading: A Jellyfin client for Windows
description: Jellocal is a free, open-source Jellyfin desktop client for Windows on x86_64. Plays MP4 and MKV with Media Foundation and downloads for offline viewing.
summary: Download, what Media Foundation plays directly, and what's different on Windows.
platform: Windows
updated: '2026-12-11'
order: 3
---

Jellocal runs on Windows on x86_64. It plays through Media Foundation, the media engine built into
Windows.

## Install

Download the Windows archive from the
[latest release](https://github.com/mattsverse/jellocal/releases/latest) and check it against the
release's `SHA256SUMS`. Release builds update themselves.

## What plays directly

MP4, MOV and MKV files with H.264 or HEVC video play as they are. Anything else is transcoded by
your Jellyfin server to MKV with H.264 video and AAC audio.

## What's different on Windows

- **No speed control.** Media Foundation plays sound only at 1×, so faster or slower playback
  would be silent.
- **Audio tracks are streamed.** Windows plays a file's default audio track itself; choosing
  another track has the server stream it, copying the video where it can.

## Where your data lives

Downloads, settings and sign-ins are in `%APPDATA%\jellocal`. Your access token is stored in
Credential Manager.
