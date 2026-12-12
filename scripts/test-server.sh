#!/usr/bin/env bash
# Starts a throwaway Jellyfin in Docker with generated test media, finishes its setup wizard, and
# prints the environment the live tests (src/live_tests.rs) need.
#
#   eval "$(scripts/test-server.sh)" && cargo test
#
# Needs docker, ffmpeg, curl and python3. Stop it with: docker rm -f jellocal-test
# (JELLOCAL_TEST_CONTAINER, _ROOT and _PORT run a second one beside it.)
set -euo pipefail
ROOT="${JELLOCAL_TEST_ROOT:-/tmp/jellocal-test-server}"
PORT="${JELLOCAL_TEST_PORT:-18096}"
NAME="${JELLOCAL_TEST_CONTAINER:-jellocal-test}"
B="http://127.0.0.1:$PORT"
log() { echo "$@" >&2; }
# Jellyfin answers its public info before the setup endpoints are ready, so calls retry.
retry() { for _ in $(seq 1 30); do "$@" && return 0; sleep 2; done; log "failed: $*"; return 1; }

mkdir -p "$ROOT/config" "$ROOT/cache" "$ROOT/media/movies/Test Pattern (2024)" "$ROOT/media/movies/Matroska Sample (2023)" \
  "$ROOT/media/movies/Two Voices (2022)" "$ROOT/media/movies/Subtitled Sample (2022)" \
  "$ROOT/media/shows/Test Show/Season 01" "$ROOT/media/shows/Test Show/Season 02" "$ROOT/media/music/Test Artist/Test Album"
cd "$ROOT/media/movies"
# Three 20-second chapters, for the player's chapter marks and list.
printf ';FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=0\nEND=20000\ntitle=Opening\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=20000\nEND=40000\ntitle=Middle\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=40000\nEND=60000\ntitle=Ending\n' > "$ROOT/chapters.txt"
[ -f "Test Pattern (2024)/Test Pattern (2024).mp4" ] || ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=1280x720:rate=30 \
  -f lavfi -i sine=frequency=440 -i "$ROOT/chapters.txt" -map 0:v -map 1:a -map_chapters 2 -t 60 \
  -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart "Test Pattern (2024)/Test Pattern (2024).mp4"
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
# Subtitles: an embedded text track (English), an embedded bitmap track (French, PGS, which the
# server burns in: a white bar low in the frame) and an external German .srt beside the file.
SUBS="Subtitled Sample (2022)"
if [ ! -f "$SUBS/$SUBS.mkv" ]; then
  srt() { printf '1\n00:00:01,000 --> 00:00:09,000\n%s one\n\n2\n00:00:10,000 --> 00:00:19,500\n%s two\n' "$1" "$1"; }
  srt "English line" > "$ROOT/eng.srt"
  srt "Deutsche Zeile" > "$SUBS/$SUBS.de.srt"
  # ffmpeg can't draw text into bitmaps, so the PGS stream is written by hand: two display sets
  # (1-9 s and 10-19.5 s), each a 600x80 white box, and a clear after each.
  python3 - "$ROOT/fre.sup" <<'PY'
import struct, sys
W, H, BW, BH = 1280, 720, 600, 80
def seg(kind, pts, body):
    return b"PG" + struct.pack(">IIBH", pts, pts, kind, len(body)) + body
def rle():
    line = bytes([0, 0xC0 | (BW >> 8), BW & 0xFF, 1]) + b"\0\0"
    return line * BH
def show(pts, n):
    pcs = struct.pack(">HHBHBBBB", W, H, 0x10, n, 0x80, 0, 0, 1) + struct.pack(">HBBHH", 0, 0, 0, (W - BW) // 2, H - BH - 60)
    wds = struct.pack(">BBHHHH", 1, 0, (W - BW) // 2, H - BH - 60, BW, BH)
    pds = struct.pack(">BB", 0, 0) + bytes([1, 235, 128, 128, 255])
    data = rle()
    ods = struct.pack(">HBB", 0, 0, 0xC0) + (len(data) + 4).to_bytes(3, "big") + struct.pack(">HH", BW, BH) + data
    return seg(0x16, pts, pcs) + seg(0x17, pts, wds) + seg(0x14, pts, pds) + seg(0x15, pts, ods) + seg(0x80, pts, b"")
def clear(pts, n):
    pcs = struct.pack(">HHBHBBBB", W, H, 0x10, n, 0x00, 0, 0, 0)
    wds = struct.pack(">BBHHHH", 1, 0, (W - BW) // 2, H - BH - 60, BW, BH)
    return seg(0x16, pts, pcs) + seg(0x17, pts, wds) + seg(0x80, pts, b"")
with open(sys.argv[1], "wb") as f:
    f.write(show(90000, 0) + clear(810000, 1) + show(900000, 2) + clear(1755000, 3))
PY
  ffmpeg -loglevel error -y -f lavfi -i testsrc=size=1280x720:rate=25 -f lavfi -i sine=frequency=550 \
    -i "$ROOT/eng.srt" -i "$ROOT/fre.sup" -t 30 -map 0:v -map 1:a -map 2:s -map 3:s \
    -c:v libx264 -pix_fmt yuv420p -c:a aac -c:s:0 srt -c:s:1 copy \
    -metadata:s:s:0 language=eng -metadata:s:s:1 language=fre "$SUBS/$SUBS.mkv"
fi
# A named SSA style is lost when older Jellyfin versions convert the script to ASS.
if [ ! -f "$SUBS/$SUBS.it.ssa" ]; then
  cat > "$SUBS/$SUBS.it.ssa" <<'SSA'
[Script Info]
ScriptType: v4.00
PlayResX: 640
PlayResY: 360
[V4 Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, TertiaryColour, BackColour, Bold, Italic, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, AlphaLevel, Encoding
Style: Sign,Arial,32,65535,65535,0,0,-1,0,1,2,0,6,10,10,24,0,1
[Events]
Format: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: Marked=0,0:00:00.00,0:00:25.00,Sign,,0,0,0,,Cartello
SSA
  SCAN=1
fi
# A show over two seasons and an album, for what plays next (across the season boundary).
for ep in "Season 01/Test Show S01E01" "Season 01/Test Show S01E02" "Season 02/Test Show S02E01"; do
  [ -f "$ROOT/media/shows/Test Show/$ep.mp4" ] || ffmpeg -loglevel error -y -f lavfi -i testsrc2=size=640x360:rate=25 \
    -f lavfi -i sine=frequency=550 -t 30 -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart "$ROOT/media/shows/Test Show/$ep.mp4"
done
n=0
for title in First Second Third; do
  n=$((n + 1))
  f="$ROOT/media/music/Test Artist/Test Album/0$n $title.m4a"
  [ -f "$f" ] || ffmpeg -loglevel error -y -f lavfi -i "sine=frequency=$((300 + n * 100))" -t 8 -c:a aac \
    -metadata title="$title" -metadata track="$n" -metadata album="Test Album" \
    -metadata artist="Test Artist" -metadata album_artist="Test Artist" "$f"
done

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
fi
TOKEN=$(curl -sf -X POST "$B/Users/AuthenticateByName" -H "$H" -H "$J" -d '{"Username":"admin","Pw":"testpass123"}' \
  | python3 -c 'import json,sys; print(json.load(sys.stdin)["AccessToken"])')
A="$H, Token=\"$TOKEN\""
# Libraries missing from an older test server are added too.
have=$(curl -sf "$B/Library/VirtualFolders" -H "$A")
for lib in "Movies movies movies" "Shows tvshows shows" "Music music music"; do
  read -r name kind dir <<<"$lib"
  if ! grep -q "\"Name\":\"$name\"" <<<"$have"; then
    curl -sf -X POST "$B/Library/VirtualFolders?name=$name&collectionType=$kind&paths=%2Fmedia%2F$dir&refreshLibrary=false" \
      -H "$A" -H "$J" -d '{"LibraryOptions":{}}'
    SCAN=1
  fi
done
# One scan once every library is there: a scan already running misses libraries added during it.
if [ "${SCAN:-0}" = 1 ]; then
  log "Scanning the libraries…"
  curl -sf -X POST "$B/Library/Refresh" -H "$A"
  scanning() {
    curl -sf "$B/ScheduledTasks?isHidden=false" -H "$A" \
      | python3 -c 'import json,sys; sys.exit(0 if any(t["Key"] == "RefreshLibrary" and t["State"] != "Idle" for t in json.load(sys.stdin)) else 1)'
  }
  for _ in $(seq 1 5); do scanning && break; sleep 1; done
  for _ in $(seq 1 90); do scanning || break; sleep 2; done
fi
echo "export JELLOCAL_TEST_SERVER=$B"
echo "export JELLOCAL_TEST_ADMIN_TOKEN=$TOKEN"
