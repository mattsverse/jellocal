---
title: Jellyfin client for Windows | Jellocal
heading: A Jellyfin client for Windows
description: Jellocal is a free, open-source Jellyfin desktop client for Windows on x86_64. Plays MKV, AV1 and HDR directly and downloads for offline viewing.
summary: Download, what plays directly, HDR, and where your data lives.
platform: Windows
updated: '2026-12-12'
order: 3
---

Jellocal runs on Windows on x86_64.

## Install

Download the Windows archive from the
[latest release](https://github.com/mattsverse/jellocal/releases/latest), check it against the
release's `SHA256SUMS`, unzip it and run `jellocal.exe`. Release builds update themselves.

## What plays directly

Jellocal plays through GStreamer, which comes in the archive next to the app, so there's nothing
else to install. It plays what Jellyfin libraries usually hold as it is: MKV, MP4, WebM and
other containers, with H.264, HEVC, AV1 or VP9 video and AAC, Opus, DTS, TrueHD or other audio.
Your server converts anything else to MKV while you watch.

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

Downloads, settings and sign-ins are in `%APPDATA%\jellocal`. Your access token is stored in
Credential Manager.

## Updates

Release builds check GitHub every six hours, or when you ask in Settings → Updates. An update is
checked against the release's `SHA256SUMS` before it replaces the app.
