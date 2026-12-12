---
title: How to watch Jellyfin offline | Jellocal
heading: How to watch Jellyfin offline
description: Download films, episodes and music from your Jellyfin server with Jellocal, watch them with no connection, and sync your watched position afterwards.
summary: Download from your server, watch with no connection, and sync your position later.
updated: '2026-12-12'
order: 4
---

Jellocal saves films, episodes and music from your Jellyfin server to your computer. A download
always plays from the local file, whether or not the server is reachable, and the position you
watched to syncs back when it is.

## 1. Allow downloads on the server

Jellocal signs in with Quick Connect, so it has to be enabled (Dashboard → General). Downloads
follow the account's *Allow media downloading* permission, which an administrator sets per user.

## 2. Pick where downloads go

Settings → Downloads chooses the folder. It can be on an external drive: a download on a drive
that's unplugged is kept, shown as unavailable, and plays again once the drive is back. Choosing
a new folder moves your existing downloads there in the background.

## 3. Choose quality and audio, then download

Beside **Download**, pick a quality and an audio track:

- **Original** with the file's default audio track saves the file exactly as it is, with every
  track. An interrupted original download continues where it stopped, using HTTP range requests.
- **A quality cap** (1080p at 20 Mbps down to 360p at 720 kbps), or another audio track, has the
  server convert the file into a format your computer plays, usually MKV for video and MP3 for
  music. A converted download starts over if it's interrupted, and shows no total size, since
  the server doesn't know it in advance.

A download that keeps every audio track can switch between them while you watch offline.

Text subtitles are saved beside the media as `.vtt` files. Chapters, and intro and credits
markers, are saved too, so Skip intro works offline.

## 4. Watch with no connection

Open Downloads and play. When an episode ends, *Up next* offers the next *downloaded* episode.

## 5. Let the position sync

When the server is reachable again (at launch, on Retry, and after you watch something), each
download's position is compared with the server's, and whichever changed last wins. A position
from offline viewing is sent with the time you watched it, so Jellyfin's history shows when it
happened. Finishing an item marks it played.
