#!/usr/bin/env python3
"""A deterministic stand-in for Jellyfin, so every build is measured against the same answers.

    bench/mock_server.py --port 18200 --assets DIR     (makes its media in DIR with ffmpeg once)

It serves what the app asks for: 1,000 films, 120 series and 40 albums with posters and backdrops,
one H.264/AAC film with byte ranges, and playback reports. GET /bench/stats says what was asked.
"""
import argparse, collections, hashlib, json, pathlib, re, subprocess, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

SERVER, USER, TOKEN = "be" * 16, "ad" * 16, "bench-token"
TICKS = 10_000_000
POSTERS = 48


def iid(*parts):
    return hashlib.md5("/".join(map(str, parts)).encode()).hexdigest()


def item(kind, name, **more):
    i = iid(kind, more.get("SeriesName", ""), more.get("ParentIndexNumber", ""), name)
    n = int(i[:6], 16)
    base = {
        "Id": i, "ServerId": SERVER, "Name": name, "Type": kind, "IsFolder": False,
        "ProductionYear": 1960 + n % 65, "ImageTags": {"Primary": f"p{n % POSTERS}"},
        "BackdropImageTags": [f"b{n % POSTERS}"],
        "Overview": "A deterministic synopsis, long enough to wrap over a few lines on the page it "
                    "belongs to and short enough to stay out of the way. " * 2,
        "UserData": {"PlaybackPositionTicks": 0, "Played": n % 5 == 0},
        "CommunityRating": 5 + n % 50 / 10,
    }
    return {**base, **more}


def film(name, seconds=5400, **more):
    return item("Movie", name, MediaType="Video", RunTimeTicks=seconds * TICKS, Container="mp4", **more)


LIBRARIES = [item("CollectionFolder", n, CollectionType=c, IsFolder=True)
             for n, c in (("Movies", "movies"), ("Shows", "tvshows"), ("Music", "music"))]
FILMS = [film(f"Film {n:04}") for n in range(999)]
PLAYABLE = film("Aardvark, the Benchmark", 120)
FILMS.insert(0, PLAYABLE)
SERIES = [item("Series", f"Series {n:03}", IsFolder=True, Status="Ended") for n in range(120)]
ALBUMS = [item("MusicAlbum", f"Album {n:02}", IsFolder=True, AlbumArtist=f"Artist {n % 9}") for n in range(40)]
RESUME = [{**f, "UserData": {"PlaybackPositionTicks": 900 * TICKS, "Played": False}} for f in FILMS[10:26]]
CHILDREN = {LIBRARIES[0]["Id"]: FILMS, LIBRARIES[1]["Id"]: SERIES, LIBRARIES[2]["Id"]: ALBUMS}
for s in SERIES:
    seasons = [item("Season", f"Season {n}", SeriesName=s["Name"], SeriesId=s["Id"], IndexNumber=n, IsFolder=True)
               for n in (1, 2, 3)]
    CHILDREN[s["Id"]] = seasons
    for season in seasons:
        CHILDREN[season["Id"]] = [
            item("Episode", f"Episode {e}", SeriesName=s["Name"], SeriesId=s["Id"], MediaType="Video",
                 ParentIndexNumber=season["IndexNumber"], IndexNumber=e, RunTimeTicks=2400 * TICKS)
            for e in range(1, 9)]
for a in ALBUMS:
    CHILDREN[a["Id"]] = [item("Audio", f"{a['Name']} track {t}", MediaType="Audio", AlbumId=a["Id"], Album=a["Name"],
                              IndexNumber=t, RunTimeTicks=200 * TICKS) for t in range(1, 11)]
BY_ID = {i["Id"]: i for group in ([LIBRARIES] + list(CHILDREN.values())) for i in group}
SOURCE = {
    "Id": "source", "Container": "mp4", "SupportsDirectPlay": True, "SupportsDirectStream": True,
    "SupportsTranscoding": True, "DefaultAudioStreamIndex": 1,
    "MediaStreams": [
        {"Index": 0, "Type": "Video", "Codec": "h264", "Width": 1920, "Height": 1080, "VideoRangeType": "SDR"},
        {"Index": 1, "Type": "Audio", "Codec": "aac", "Language": "eng", "Channels": 2, "IsDefault": True}],
}
PEOPLE = [{"Id": iid("person", n), "Name": f"Person {n}", "Role": f"Part {n}", "Type": "Actor",
           "PrimaryImageTag": f"p{n}"} for n in range(16)]
STATS, LOCK = collections.Counter(), threading.Lock()


def details(i):
    return {**i, "MediaSources": [SOURCE], "People": PEOPLE, "Genres": ["Drama", "Mystery"],
            "Studios": [{"Name": "Studio One", "Id": "s1"}], "Taglines": ["The same every time."],
            "Chapters": [{"StartPositionTicks": n * 30 * TICKS, "Name": f"Chapter {n + 1}"} for n in range(4)]}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    disable_nagle_algorithm = True

    def log_message(self, *a):
        pass

    def body(self, code, data, kind, extra=()):
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            try:
                self.wfile.write(data)
            except (BrokenPipeError, ConnectionResetError):
                self.close_connection = True

    def json(self, value):
        self.body(200, json.dumps(value).encode(), "application/json")

    def items(self, found, q):
        start, limit = int(q.get("startindex", 0)), int(q.get("limit", len(found) or 1))
        self.json({"Items": found[start:start + limit], "TotalRecordCount": len(found)})

    def media(self):
        data = self.server.film
        match = re.match(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
        if not match:
            return self.body(200, data, "video/mp4", [("Accept-Ranges", "bytes")])
        first, last = int(match[1]), int(match[2] or len(data) - 1)
        if first >= len(data):
            return self.body(416, b"", "video/mp4", [("Content-Range", f"bytes */{len(data)}")])
        last = min(last, len(data) - 1)
        self.body(206, data[first:last + 1], "video/mp4",
                  [("Accept-Ranges", "bytes"), ("Content-Range", f"bytes {first}-{last}/{len(data)}")])

    def do_GET(self):
        url = urlsplit(self.path)
        path, q = url.path, {k.lower(): v[0] for k, v in parse_qs(url.query).items()}
        with LOCK:
            STATS[re.sub(r"[0-9a-f]{32}", "ID", path)] += 1
        parts = path.strip("/").split("/")
        if path == "/bench/stats":
            return self.json(STATS)
        if path == "/System/Info/Public":
            return self.json({"ServerName": "Bench", "Version": "10.11.0", "Id": SERVER})
        if path == "/Users/Me":
            return self.json({"Id": USER, "Name": "bench", "Policy": {"EnableContentDownloading": True}})
        if path == "/QuickConnect/Enabled":
            return self.json(True)
        if path == "/UserViews":
            return self.items(LIBRARIES, {})
        if path == "/UserItems/Resume":
            return self.items(RESUME, q)
        if path == "/Items/Filters":
            return self.json({"Genres": ["Drama", "Mystery"], "Years": list(range(1960, 2025)), "OfficialRatings": ["PG"]})
        if path == "/Items":
            if "ids" in q:
                found = [BY_ID[i] for i in q["ids"].split(",") if i in BY_ID]
            elif "searchterm" in q:
                found = [i for i in BY_ID.values() if q["searchterm"].lower() in i["Name"].lower()]
            else:
                found = CHILDREN.get(q.get("parentid"), [])
            return self.items(found, q)
        if parts[0] == "MediaSegments":
            return self.json({"Items": []})
        if parts[0] == "Shows":
            return self.items([e for s in CHILDREN[parts[1]] for e in CHILDREN[s["Id"]]], {})
        if "Images" in parts:
            tag = q.get("tag", "p0")
            wide = "Backdrop" in parts
            n = int(re.sub(r"\D", "", tag) or 0) % POSTERS
            return self.body(200, self.server.images[wide][n], "image/jpeg")
        if parts[0] in ("Videos", "Audio") or parts[-1] == "Download":
            return self.media()
        if parts[0] == "Items" and parts[-1] == "Similar":
            return self.items(FILMS[30:42], q)
        if parts[0] == "Items" and parts[1] in BY_ID:
            return self.json(details(BY_ID[parts[1]]))
        self.body(404, b"", "text/plain")

    do_HEAD = do_GET

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        path = urlsplit(self.path).path
        with LOCK:
            STATS["POST " + re.sub(r"[0-9a-f]{32}", "ID", path)] += 1
        if path.endswith("/PlaybackInfo"):
            return self.json({"MediaSources": [SOURCE], "PlaySessionId": "bench"})
        self.body(204, b"", "text/plain")


def make_assets(root):
    """The film, the posters and the backdrops: three independent jobs, run together."""
    root.mkdir(parents=True, exist_ok=True)
    jobs = []
    if not (root / "film.done").exists():
        jobs.append(("film", ["-f", "lavfi", "-i", "testsrc2=size=1920x1080:rate=24", "-f", "lavfi", "-i", "sine=frequency=440",
                              "-t", "120", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "26", "-g", "48", "-pix_fmt", "yuv420p",
                              "-c:a", "aac", "-movflags", "+faststart", str(root / "film.mp4")]))
    for name, size in (("poster", "400x600"), ("backdrop", "1280x720")):
        if not (root / f"{name}.done").exists():
            jobs.append((name, ["-f", "lavfi", "-i", f"gradients=size={size}:n=6:seed=7:speed=0.4:rate=2,noise=alls=9:all_seed=3",
                                "-frames:v", str(POSTERS), "-q:v", "4", str(root / f"{name}-%d.jpg")]))
    running = [(n, subprocess.Popen(["ffmpeg", "-nostdin", "-loglevel", "error", "-y", *args])) for n, args in jobs]
    for name, process in running:
        if process.wait():
            raise SystemExit(f"ffmpeg couldn't make the {name}")
        (root / f"{name}.done").touch()


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=18200)
    ap.add_argument("--assets", type=pathlib.Path, required=True)
    a = ap.parse_args()
    make_assets(a.assets)
    server = ThreadingHTTPServer(("127.0.0.1", a.port), Handler)
    server.daemon_threads = True
    server.film = (a.assets / "film.mp4").read_bytes()
    server.images = {w: [(a.assets / f"{n}-{i}.jpg").read_bytes() for i in range(1, POSTERS + 1)]
                     for w, n in ((False, "poster"), (True, "backdrop"))}
    print(f"ready on {a.port}: play {PLAYABLE['Id']}", flush=True)
    server.serve_forever()
