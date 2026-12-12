#!/usr/bin/env python3
"""GStreamer for the macOS and Windows builds, from the official binaries (Python 3.11+).

    gstreamer.py fetch --dest DIR [--windows]
        Downloads this OS's GStreamer, checks it against the SHA-256 pinned below, and unpacks it
        into DIR (on Windows, installs it there). Build with PKG_CONFIG_PATH=DIR/lib/pkgconfig.
        With --windows on Linux, extract the MSVC installer with innex for cargo-xwin.
    gstreamer.py bundle --root DIR --dest DEST [--binary EXE]... [--windows]
        Copies the plugins Jellocal plays with (PLUGINS), and every GStreamer library they and
        each EXE link to, from the GStreamer in DIR into DEST, laid out as GStreamer looks for
        them relative to its own library: plugins in lib/gstreamer-1.0, its plugin scanner in
        libexec/gstreamer-1.0.
        - macOS: DEST is Jellocal.app/Contents/Frameworks/GStreamer.framework, with the files in
          Versions/1.0; the app's rpath (build.rs) points at its lib.
        - Windows: DEST is the folder holding jellocal.exe; the DLLs go next to it.

    gstreamer.py check --exe EXE
        Runs a packaged app (`EXE --formats`) with only the GStreamer it carries in reach, and
        fails unless it plays what any Jellyfin library is mostly made of (REQUIRED).

Bump VERSION and the hashes together (each download has a .sha256sum beside it).
"""

import argparse
import hashlib
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import urllib.request

VERSION = "1.28.9"
BASE = f"https://gstreamer.freedesktop.org/data/pkg/{{}}/{VERSION}"
# Each download, its SHA-256, and on macOS which of its folders to keep (all when None).
DOWNLOADS = {
    "macos": [
        (
            f"{BASE.format('osx')}/gstreamer-1.0-{VERSION}-universal.pkg",
            "05d27c8e9b4374bbcf1788cf1604bb4b1a4bdcbdc13bc37b67d3a225c8aa86a6",
            None,
        ),
        # The libass bindings generate their Rust interface from these headers. Skip the
        # remaining development headers and static libraries (over 3 GB).
        (
            f"{BASE.format('osx')}/gstreamer-1.0-devel-{VERSION}-universal.pkg",
            "54e27ccc9af096f7f12cff32b6111b7f1b867d968cb8888e80719ad46a97c777",
            ["lib/pkgconfig", "include/ass", "share/licenses"],
        ),
    ],
    "windows": [
        (
            f"{BASE.format('windows')}/msvc/gstreamer-1.0-msvc-x86_64-{VERSION}.exe",
            "ce4008705e8c6fe92803535b82fb3d6551e183f438e6ef26682ac4d0aca61076",
            None,
        ),
    ],
}

# Inno Setup mixes slashes and backslashes in its destination paths. Extract the MSVC import
# libraries, pkg-config files, libass headers and runtime, skipping static archives and symbols.
WINDOWS_FILES = (
    r"^\{app\}[/\\](.*\.(dll|lib|pc)$|include[/\\]ass[/\\]|libexec[/\\].*\.exe$|share[/\\]licenses[/\\])"
)

# What the player needs (src/player/gst.rs), and what opens and decodes the formats the device
# profile lists (src/player/formats.rs). Leaving a plugin out makes the server convert what it
# would have played; adding one makes the download bigger.
PLUGINS = {
    "common": [
        # playbin and what it plugs in around the decoders.
        "coreelements", "typefindfunctions", "playback", "app", "pbtypes",
        "videoconvertscale", "videofilter", "deinterlace",
        "audioconvert", "audioresample", "volume", "audiofx", "autodetect",
        # Streams from the server; conversions come as HLS, which can be seeked in. The legacy
        # `hls` plugin: `adaptivedemux2`'s `hlsdemux2` needs playbin3.
        "soup", "hls",
        # Containers.
        "matroska", "isomp4", "avi", "mpegtsdemux", "asf", "flv", "ogg", "wavparse", "aiff",
        "id3demux", "apetag", "icydemux", "audioparsers", "videoparsersbad", "opusparse",
        # Decoders: FFmpeg's for most codecs, dav1d for AV1.
        "libav", "dav1d", "vpx", "opus", "vorbis", "flac", "theora",
    ],
    # Sound, and hardware decoding.
    "macos": ["osxaudio", "applemedia"],
    "windows": ["wasapi2", "directsound", "d3d11", "d3d12"],
}

# Loaded at run time, so not among anything's linked libraries: libsoup (the soup plugin opens it)
# and GIO's TLS module, for https.
LOADED = {
    "macos": ["lib/libsoup-3.0.0.dylib", "lib/gio/modules/libgioopenssl.so"],
    "windows": ["bin/soup-3.0-0.dll", "lib/gio/modules/gioopenssl.dll"],
}

# What a packaged app must play, by `check`: if one is missing, a plugin or one of its libraries
# didn't make it into the package.
REQUIRED = {
    "containers": ["mkv", "mp4", "webm", "ts", "avi", "mp3", "flac"],
    "video": ["h264", "hevc", "av1", "vp9", "mpeg2video"],
    "audio": ["aac", "mp3", "opus", "flac", "ac3", "eac3", "dts", "truehd"],
    # Without it, converted streams can't be scrubbed.
    "streaming": ["hls"],
}

SCANNER = {
    "macos": "libexec/gstreamer-1.0/gst-plugin-scanner",
    "windows": "libexec/gstreamer-1.0/gst-plugin-scanner.exe",
}


def this_os():
    if sys.platform == "darwin":
        return "macos"
    if sys.platform == "win32":
        return "windows"
    sys.exit("Linux builds use the system's GStreamer.")


def download(url, sha256, dest):
    path = dest / url.rsplit("/", 1)[1]
    print(f"Downloading {url}", file=sys.stderr)
    digest = hashlib.sha256()
    with urllib.request.urlopen(url) as response, path.open("wb") as out:
        while chunk := response.read(1 << 20):
            digest.update(chunk)
            out.write(chunk)
    if digest.hexdigest() != sha256:
        path.unlink()
        sys.exit(f"{url} has SHA-256 {digest.hexdigest()}, expected {sha256}")
    return path


def fetch(dest, system):
    dest = dest.resolve()
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        files = [(download(url, sha, tmp), keep) for url, sha, keep in DOWNLOADS[system]]
        if system == "macos":
            # Unpacked rather than installed: no admin rights, and nothing in /Library. Each
            # component's payload is a piece of GStreamer.framework/Versions/1.0.
            dest.mkdir(parents=True, exist_ok=True)
            for pkg, keep in files:
                expanded = tmp / f"{pkg.stem}-expanded"
                subprocess.run(["pkgutil", "--expand-full", pkg, expanded], check=True)
                for payload in sorted(expanded.glob("*.pkg/Payload")):
                    for part in keep or ["."]:
                        # ditto merges, keeping symlinks; payloads share a few.
                        if (payload / part).is_dir():
                            subprocess.run(["ditto", payload / part, dest / part], check=True)
                shutil.rmtree(expanded)
        elif sys.platform != "win32":
            # Inno Setup 6.7 is newer than Ubuntu's innoextract.
            subprocess.run(
                ["innex", files[0][0], "--extract", dest, "--filter", WINDOWS_FILES], check=True
            )
        else:
            subprocess.run(
                [files[0][0], "/VERYSILENT", "/NORESTART", "/SUPPRESSMSGBOXES", "/ALLUSERS",
                 "/TYPE=devel", f"/DIR={dest}"],
                check=True,
            )
    if not (dest / "lib/pkgconfig/gstreamer-1.0.pc").is_file():
        sys.exit(f"GStreamer {VERSION} didn't unpack into {dest}")
    print(dest)


def macho_links(path):
    """The @rpath libraries a Mach-O file links to, by file name."""
    out = subprocess.run(["otool", "-L", path], check=True, capture_output=True, text=True).stdout
    return parse_otool(out)


def parse_otool(output):
    names = []
    for line in output.splitlines():
        line = line.strip()
        if line.startswith("@rpath/"):
            name = line.split()[0].removeprefix("@rpath/")
            if name not in names:
                names.append(name)
    return names


def pe_imports(data):
    """The DLLs a PE file (an .exe or .dll) imports, delay-loaded ones included."""
    u16 = lambda o: int.from_bytes(data[o:o + 2], "little")  # noqa: E731
    u32 = lambda o: int.from_bytes(data[o:o + 4], "little")  # noqa: E731
    pe = u32(0x3C)
    if data[:2] != b"MZ" or data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    coff = pe + 4
    sections, optional_size = u16(coff + 2), u16(coff + 16)
    optional = coff + 20
    # PE32+ (64-bit) and PE32 put the data directories at different offsets.
    directories = optional + (112 if u16(optional) == 0x20B else 96)
    table = [
        (u32(s + 12), max(u32(s + 8), u32(s + 16)), u32(s + 20))
        for s in range(optional + optional_size, optional + optional_size + 40 * sections, 40)
    ]

    def offset(rva):
        for start, size, raw in table:
            if start <= rva < start + size:
                return rva - start + raw
        raise ValueError(f"RVA {rva:#x} is in no section")

    def name(rva):
        start = offset(rva)
        return data[start:data.index(b"\0", start)].decode("ascii")

    names = []
    # The import directory (1) and the delay-load one (13): arrays of descriptors ending in an
    # all-zero one, holding the DLL name's RVA at 12 and 4 respectively.
    for index, size, name_at in ((1, 20, 12), (13, 32, 4)):
        rva = u32(directories + 8 * index)
        if not rva:
            continue
        at = offset(rva)
        while any(data[at:at + size]):
            names.append(name(u32(at + name_at)))
            at += size
    return names


def bundle(root, dest, binaries, system):
    root = root.resolve()
    libs = root / ("lib" if system == "macos" else "bin")
    suffix = ".dylib" if system == "macos" else ".dll"
    prefix = "libgst" if system == "macos" else "gst"
    plugins = [
        root / "lib/gstreamer-1.0" / f"{prefix}{name}{suffix}"
        for name in PLUGINS["common"] + PLUGINS[system]
    ]
    shipped = plugins + [root / p for p in LOADED[system]] + [root / SCANNER[system]]
    missing = [str(p) for p in shipped if not p.is_file()]
    if missing:
        sys.exit("Not in this GStreamer: " + ", ".join(missing))
    by_name = {p.name.lower(): p for p in libs.iterdir() if p.suffix == suffix}

    # Everything shipped, and every GStreamer library each of them (or the app) links to.
    queue = [Path(b) for b in binaries] + shipped
    seen = set()
    while queue:
        file = queue.pop()
        if file in seen:
            continue
        seen.add(file)
        links = macho_links(file) if system == "macos" else pe_imports(file.read_bytes())
        # System libraries aren't in GStreamer's folder, and stay out.
        queue += [by_name[n.lower()] for n in links if n.lower() in by_name]

    dest = dest.resolve()
    if system == "macos":
        # codesign takes any folder in Contents/Frameworks for a bundle, so GStreamer goes in a
        # framework, with no executable of its own: the app links to the libraries in it.
        if dest.exists():
            shutil.rmtree(dest)
        files = dest / "Versions/1.0"
        (files / "Resources").mkdir(parents=True)
        (dest / "Versions/Current").symlink_to("1.0")
        (dest / "Resources").symlink_to("Versions/Current/Resources")
        with (files / "Resources/Info.plist").open("wb") as plist:
            plistlib.dump(
                {
                    "CFBundleIdentifier": "com.matteogassend.jellocal.gstreamer",
                    "CFBundleName": "GStreamer",
                    "CFBundlePackageType": "FMWK",
                    "CFBundleShortVersionString": VERSION,
                    "CFBundleVersion": VERSION,
                    "CFBundleInfoDictionaryVersion": "6.0",
                },
                plist,
            )
    else:
        files = dest
    copied = 0
    for file in sorted(seen - {Path(b) for b in binaries}):
        rel = file.relative_to(root)
        # Windows: the DLLs beside the app, as bin/ is beside GStreamer's own tools.
        if system == "windows" and rel.parts[0] == "bin":
            rel = Path(*rel.parts[1:])
        target = files / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(file, target)
        copied += 1
    # The licenses of GStreamer and the libraries it's built from (LGPL for most), which ship with
    # their code.
    licenses = files / ("Resources/licenses" if system == "macos" else "licenses/gstreamer")
    shutil.copytree(root / "share/licenses", licenses, dirs_exist_ok=True)
    size = sum(f.stat().st_size for f in dest.rglob("*") if f.is_file())
    print(f"Copied {copied} GStreamer files ({size / 1e6:.0f} MB) into {dest}", file=sys.stderr)


def check(exe):
    exe = Path(exe).resolve()
    with tempfile.TemporaryDirectory() as tmp:
        # Nothing outside the app: no GStreamer on PATH or named by the environment, and a
        # registry of its own rather than one listing another GStreamer's plugins.
        env = {k: v for k, v in os.environ.items() if not k.startswith(("GST_", "DYLD_"))}
        if sys.platform == "win32":
            root = os.environ.get("SystemRoot", r"C:\Windows")
            env["PATH"] = os.pathsep.join([rf"{root}\System32", root])
        else:
            env["PATH"] = "/usr/bin:/bin"
        env["GST_REGISTRY_1_0"] = str(Path(tmp) / "registry.bin")
        env["GST_DEBUG"] = "2"
        result = subprocess.run([exe, "--formats"], env=env, capture_output=True, text=True)
    print(result.stdout, end="")
    print(result.stderr, end="", file=sys.stderr)
    if result.returncode != 0:
        sys.exit(f"{exe} --formats failed with {result.returncode}")
    missing = missing_formats(result.stdout)
    if missing:
        sys.exit("The packaged GStreamer doesn't play: " + ", ".join(missing))
    print(f"{exe} plays everything required", file=sys.stderr)


def missing_formats(report):
    """What `REQUIRED` lists that a `--formats` report leaves out."""
    listed = {}
    for line in report.splitlines():
        kind, _, names = line.partition(":")
        listed[kind.strip()] = names.split()
    return [
        f"{kind} {name}"
        for kind, names in REQUIRED.items()
        for name in names
        if name not in listed.get(kind, [])
    ]


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    get = commands.add_parser("fetch", help="Download and unpack this OS's GStreamer")
    get.add_argument("--dest", type=Path, required=True)
    copy = commands.add_parser("bundle", help="Copy what Jellocal plays with into the app")
    copy.add_argument("--root", type=Path, required=True)
    copy.add_argument("--dest", type=Path, required=True)
    copy.add_argument("--binary", action="append", default=[], help="Also copy what this links to")
    for command in (get, copy):
        command.add_argument("--windows", action="store_true", help="Target Windows from Linux")
    test = commands.add_parser("check", help="Check that a packaged app plays what it must")
    test.add_argument("--exe", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "fetch":
        fetch(args.dest, "windows" if args.windows else this_os())
    elif args.command == "bundle":
        bundle(args.root, args.dest, args.binary, "windows" if args.windows else this_os())
    else:
        check(args.exe)


if __name__ == "__main__":
    main()
