---
title: Jellyfin client for Linux | Jellocal
heading: A Jellyfin client for Linux
description: Jellocal is a free Jellyfin desktop client for Linux on x86_64 and aarch64, with .deb and .rpm packages, GStreamer playback, and offline downloads.
summary: Packages, the GStreamer plugins to install, what plays without transcoding, and HDR.
platform: Linux
updated: '2026-12-27'
order: 2
---

Jellocal runs on Linux on x86_64 and aarch64. It plays through GStreamer, so what it can play
directly depends on the GStreamer plugins your system has.

## Install

With [Homebrew](https://brew.sh) on Linux:

```sh
brew install mattsverse/tap/jellocal
```

The formula installs only the binary, so GStreamer's plugins come from your distribution's
packages (below). You can also install the `.deb` or `.rpm` from the
[latest release](https://github.com/mattsverse/jellocal/releases/latest), which depend on
GStreamer and its plugins, or unpack an archive from the same page.

## Vulkan driver

Jellocal needs a working Vulkan driver to display video. With only the Vulkan loader installed,
the interface may open while the video stays blank. Install the Vulkan driver for your GPU.
If your GPU lacks Vulkan support or you're running in a virtual machine, try Mesa's software
driver (Lavapipe). Debian, Ubuntu and Fedora include it in `mesa-vulkan-drivers`.

## GStreamer plugins

Playback needs the good, bad and libav plugin sets:

- Debian and Ubuntu: `apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav`
- Fedora: `dnf install gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-libav`
- Arch: `pacman -S gst-plugins-good gst-plugins-bad gst-libav`

## What plays directly

Whatever the installed plugins decode plays as it is, Matroska included. Jellocal tells the
server exactly what they play, so anything else is converted by your Jellyfin server into a
format they read (usually MKV for video, MP3 for music) instead of failing. *Original* downloads
are saved exactly as the server has them.

## HDR

HDR10, HDR10+, HLG and Dolby Vision with an HDR10, HLG or SDR base layer (profile 7 included)
play as they are, tone-mapped to your display. Only Dolby Vision profile 5, which has no such
base layer, is converted by the server.

## Audio tracks, subtitles and speed

GStreamer switches between a file's audio tracks itself, so a download that keeps every track
can switch between them offline. Playback speed goes from 0.5× to 2× and keeps the pitch, using
`scaletempo` from the good plugins.

## Game controllers

Xbox, PlayStation, Switch Pro and other controllers work while Jellocal's window is in front.
Jellocal finds them through `libudev`.

## Where your data lives

Downloads, settings and sign-ins are in `~/.local/share/jellocal`. Your access token is stored
with Secret Service.

## Updates

Archive installs check GitHub every six hours, or when you ask in Settings → Updates, and
update themselves after checking the download against the release's `SHA256SUMS`. A Homebrew install is updated with
`brew upgrade`, and a `.deb` or `.rpm` install by your package manager.
