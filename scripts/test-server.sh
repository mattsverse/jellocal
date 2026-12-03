#!/usr/bin/env bash
# Starts a throwaway Jellyfin in Docker with generated test media, finishes its setup wizard, and
# prints the environment the live tests (src/live_tests.rs) need.
#
#   eval "$(scripts/test-server.sh)" && cargo test
#
# Needs docker, ffmpeg, curl and python3. Stop it with: docker rm -f jellocal-test
# (JELLOCAL_TEST_CONTAINER, _ROOT and _PORT run a second one beside it.)
set -euo pipefail
NAME="${JELLOCAL_TEST_CONTAINER:-jellocal-test}"
ROOT="${JELLOCAL_TEST_ROOT:-/tmp/jellocal-test-server}"
PORT="${JELLOCAL_TEST_PORT:-18096}"
B="http://127.0.0.1:$PORT"
log() { echo "$@" >&2; }
# Jellyfin answers its public info before the setup endpoints are ready, so calls retry.
retry() { for _ in $(seq 1 30); do "$@" && return 0; sleep 2; done; log "failed: $*"; return 1; }

mkdir -p "$ROOT/config" "$ROOT/cache" "$ROOT/media/movies/Test Pattern (2024)" "$ROOT/media/movies/Matroska Sample (2023)" \
  "$ROOT/media/movies/Two Voices (2022)"
cd "$ROOT/media/movies"
[ -f "Test Pattern (2024)/Test Pattern (2024).mp4" ] || ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=440 -t 60 -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart "Test Pattern (2024)/Test Pattern (2024).mp4"
# Matroska with Opus: macOS has to be sent a transcode, which exercises that path.
[ -f "Matroska Sample (2023)/Matroska Sample (2023).mkv" ] || ffmpeg -loglevel error -y -f lavfi -i smptebars=size=1280x720:rate=25 \
  -f lavfi -i sine=frequency=660 -t 45 -c:v libx264 -pix_fmt yuv420p -c:a libopus "Matroska Sample (2023)/Matroska Sample (2023).mkv"
# Three audio tracks (English, an English commentary, French), for choosing between them.
[ -f "Two Voices (2022)/Two Voices (2022).mp4" ] || ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=640x360:rate=25 \
  -f lavfi -i sine=frequency=440 -f lavfi -i sine=frequency=550 -f lavfi -i sine=frequency=660 -t 30 \
  -map 0:v -map 1:a -map 2:a -map 3:a -c:v libx264 -pix_fmt yuv420p -c:a aac \
  -metadata:s:a:0 language=eng -metadata:s:a:1 language=eng -metadata:s:a:1 title=Commentary -metadata:s:a:1 handler_name=Commentary \
  -metadata:s:a:2 language=fre -disposition:a:0 default -disposition:a:1 0 -disposition:a:2 0 \
  -movflags +faststart "Two Voices (2022)/Two Voices (2022).mp4"

if ! docker inspect "$NAME" >/dev/null 2>&1; then
  docker run -d --name "$NAME" -p "127.0.0.1:$PORT:8096" -v "$ROOT/config:/config" -v "$ROOT/cache:/cache" \
    -v "$ROOT/media:/media:ro" jellyfin/jellyfin:latest >/dev/null
fi
docker start "$NAME" >/dev/null
for _ in $(seq 1 90); do curl -sf "$B/System/Info/Public" >/dev/null && break; sleep 2; done

H='Authorization: MediaBrowser Client="setup", Device="cli", DeviceId="jellocal-setup", Version="1"'
J='Content-Type: application/json'
if curl -s "$B/System/Info/Public" | grep -qi '"startupWizardCompleted":false'; then
  log "Running the setup wizard…"
  retry curl -sf -X POST "$B/Startup/Configuration" -H "$H" -H "$J" -d '{"UICulture":"en-US","MetadataCountryCode":"US","PreferredMetadataLanguage":"en"}'
  retry curl -sf "$B/Startup/User" -H "$H" >/dev/null
  retry curl -sf -X POST "$B/Startup/User" -H "$H" -H "$J" -d '{"Name":"admin","Password":"testpass123"}'
  retry curl -sf -X POST "$B/Startup/RemoteAccess" -H "$H" -H "$J" -d '{"EnableRemoteAccess":true,"EnableAutomaticPortMapping":false}'
  retry curl -sf -X POST "$B/Startup/Complete" -H "$H"
  NEW=1
fi
TOKEN=$(curl -sf -X POST "$B/Users/AuthenticateByName" -H "$H" -H "$J" -d '{"Username":"admin","Pw":"testpass123"}' \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["AccessToken"])')
if [ "${NEW:-0}" = 1 ]; then
  A="$H, Token=\"$TOKEN\""
  curl -sf -X POST "$B/Library/VirtualFolders?name=Movies&collectionType=movies&paths=%2Fmedia%2Fmovies&refreshLibrary=true" \
    -H "$A" -H "$J" -d '{"LibraryOptions":{}}'
  log "Scanning the library…"
  sleep 20
fi
echo "export JELLOCAL_TEST_SERVER=$B"
echo "export JELLOCAL_TEST_ADMIN_TOKEN=$TOKEN"
