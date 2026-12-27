#!/usr/bin/env python3
"""Release metadata for Jellocal (Python 3.11+), following Postden's release scheme.

    release.py version [--tag TAG]       the version Cargo.toml (or a release/nightly tag) builds
    release.py nightly-tag --build N     the tag for nightly build N of the next patch
    release.py plist --output PATH       the app's Info.plist, versioned for --tag
    release.py check-config              release-please bumps Cargo.toml and Cargo.lock
    release.py formula --tag TAG --sums SHA256SUMS --output PATH   the Homebrew formula (Linux)
    release.py cask --tag TAG --sums SHA256SUMS --output PATH      the Homebrew cask (macOS)
"""

import argparse
import json
import os
from pathlib import Path
import plistlib
import re
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent
CRATE = "jellocal"
REPOSITORY = "mattsverse/jellocal"
DESCRIPTION = "Jellyfin client with offline downloads and local-first playback"
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
# A nightly build of the next patch release; the updater (src/updates/version.rs) reads the same form.
NIGHTLY = re.compile(rf"(?P<version>{VERSION.pattern})-nightly\.(?P<build>[1-9][0-9]*)")
# The version line of a formula or cask already in the tap.
TAP_VERSION = re.compile(r'^  version "([^"]+)"$', re.MULTILINE)


def version_parts(version):
    if not VERSION.fullmatch(version):
        raise ValueError(f"Expected a stable major.minor.patch version, got {version!r}")
    return tuple(map(int, version.split(".")))


def project_version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    version_parts(version)
    return version


def validate_tag(tag, version):
    if tag != f"v{version}":
        raise ValueError(f"Release tag {tag!r} must match Cargo.toml: v{version}")


def next_patch(version):
    major, minor, patch = version_parts(version)
    return f"{major}.{minor}.{patch + 1}"


def nightly_tag(version, build):
    """The tag of a nightly build `build` made after the release `version`."""
    if not re.fullmatch(r"[1-9][0-9]*", build):
        raise ValueError(f"A nightly build number must be a positive integer, got {build!r}")
    return f"v{next_patch(version)}-nightly.{build}"


def tag_version(tag, version):
    """The version `tag` builds: Cargo.toml's `version`, or a nightly build of the next patch."""
    if tag == f"v{version}":
        return version
    nightly = NIGHTLY.fullmatch(tag.removeprefix("v")) if tag.startswith("v") else None
    if nightly and nightly["version"] == next_patch(version):
        return tag.removeprefix("v")
    raise ValueError(
        f"Release tag {tag!r} must match Cargo.toml: v{version}, or v{next_patch(version)}-nightly.N"
    )


def write_plist(output, version, build_number="1"):
    if not re.fullmatch(r"[1-9][0-9]*", build_number):
        raise ValueError("The bundle build number must be a positive integer")
    # Two schedule ticks per hour exhaust a four-digit run number in seven months.
    # CFBundleVersion allows four digits followed by two components of two digits each.
    # Keep the existing sequence through 999, then count from 1000.0.0.
    if NIGHTLY.fullmatch(version) and len(build_number) >= 4:
        major, rest = divmod(int(build_number) - 1000, 10000)
        if major >= 9000:
            raise ValueError("Nightly run number exceeds CFBundleVersion")
        build_number = f"{1000 + major}.{rest // 100}.{rest % 100}"
    elif len(build_number) > 4:
        raise ValueError("The bundle build number must be an integer from 1 to 9999")
    with (ROOT / "assets/macos/Info.plist").open("rb") as source:
        metadata = plistlib.load(source)
    # macOS wants major.minor.patch here, so a nightly shows the release it leads up to.
    metadata["CFBundleShortVersionString"] = version.split("-", 1)[0]
    metadata["CFBundleVersion"] = build_number
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("wb") as target:
        plistlib.dump(metadata, target)


def stable_tag_version(tag):
    """The version a release tag names, refusing nightlies: only releases go to the tap."""
    if not tag.startswith("v"):
        raise ValueError(f"Expected a release tag such as v1.2.3, got {tag!r}")
    version = tag.removeprefix("v")
    version_parts(version)
    return version


def tap_assets(version):
    """The release assets the Homebrew cask (macOS) and formula (Linux) install, as release.yml
    names them."""
    return {
        "macos": f"Jellocal-{version}-universal.dmg",
        "linux_arm": f"jellocal-{version}-aarch64-unknown-linux-gnu.tar.gz",
        "linux_intel": f"jellocal-{version}-x86_64-unknown-linux-gnu.tar.gz",
    }


def parse_sums(text):
    """Reads `sha256sum` output into {file name: digest}."""
    sums = {}
    for line in text.splitlines():
        if not line.strip():
            continue
        match = re.fullmatch(r"([0-9a-f]{64}) [ *]?(\S+)", line.strip())
        if not match:
            raise ValueError(f"Malformed SHA256SUMS line: {line!r}")
        sums[match.group(2)] = match.group(1)
    return sums


def render_formula(version, sums):
    version_parts(version)
    base = f"https://github.com/{REPOSITORY}/releases/download/v{version}"
    assets = {key: name for key, name in tap_assets(version).items() if key != "macos"}
    missing = sorted(name for name in assets.values() if name not in sums)
    if missing:
        raise ValueError(f"SHA256SUMS lacks the formula's assets: {missing}")
    url = {key: f"{base}/{name}" for key, name in assets.items()}
    sha = {key: sums[name] for key, name in assets.items()}
    return f'''# Generated by scripts/release.py in {REPOSITORY}; edits are overwritten on release.
class Jellocal < Formula
  desc "{DESCRIPTION}"
  homepage "https://github.com/{REPOSITORY}"
  version "{version}"
  license "MIT"

  # macOS installs the app with the cask of the same name.
  depends_on :linux

  if Hardware::CPU.arm?
    url "{url["linux_arm"]}"
    sha256 "{sha["linux_arm"]}"
  else
    url "{url["linux_intel"]}"
    sha256 "{sha["linux_intel"]}"
  end

  def install
    bin.install "jellocal"
  end

  def caveats
    <<~EOS
      Video playback needs a Vulkan driver in addition to the loader listed below.
      Install your GPU's driver or try Mesa's software driver (mesa-vulkan-drivers).

      Install the Vulkan loader, libxkbcommon and GStreamer plugins with your package manager.
        Debian/Ubuntu: sudo apt install gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav libxkbcommon0 libvulkan1
        Fedora:        sudo dnf install gstreamer1-plugins-good gstreamer1-plugins-bad-free gstreamer1-libav libxkbcommon vulkan-loader
    EOS
  end

  test do
    assert_predicate bin/"jellocal", :executable?
  end
end
'''


def render_cask(version, sums):
    version_parts(version)
    name = tap_assets(version)["macos"]
    if name not in sums:
        raise ValueError(f"SHA256SUMS lacks the cask's asset: {name}")
    return f'''# Generated by scripts/release.py in {REPOSITORY}; edits are overwritten on release.
cask "jellocal" do
  version "{version}"
  sha256 "{sums[name]}"

  # One universal app, signed and notarized, for Apple silicon and Intel Macs.
  url "https://github.com/{REPOSITORY}/releases/download/v#{{version}}/Jellocal-#{{version}}-universal.dmg"
  name "Jellocal"
  desc "{DESCRIPTION}"
  homepage "https://github.com/{REPOSITORY}"

  # The app replaces itself in place when a release comes out.
  auto_updates true
  depends_on macos: :ventura

  app "Jellocal.app"

  uninstall quit: "com.matteogassend.jellocal"

  zap trash: [
    "~/Library/Application Support/jellocal",
    "~/Library/Preferences/com.matteogassend.jellocal.plist",
    "~/Library/Saved Application State/com.matteogassend.jellocal.savedState",
  ]
end
'''


def write_tap_file(output, version, contents):
    """Writes a formula or cask, refusing to replace a newer version already in the tap."""
    if output.exists():
        current = TAP_VERSION.search(output.read_text())
        if current and version_parts(current.group(1)) > version_parts(version):
            raise ValueError(f"The tap already has {current.group(1)}; refusing to downgrade to {version}")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(contents)


def write_formula(output, version, sums_text):
    write_tap_file(output, version, render_formula(version, parse_sums(sums_text)))


def write_cask(output, version, sums_text):
    write_tap_file(output, version, render_cask(version, parse_sums(sums_text)))


def check_config():
    """Fail when release-please wouldn't bump the crate: only its `rust` type updates Cargo.toml
    and Cargo.lock (the `simple` type writes a version.txt nothing reads)."""
    config = json.loads((ROOT / "release-please-config.json").read_text())
    package = config["packages"]["."]
    if package.get("release-type") != "rust":
        raise ValueError("release-please-config.json must use the rust release type")
    if package.get("extra-files"):
        raise ValueError("the rust release type bumps Cargo.toml and Cargo.lock; drop extra-files")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    metadata = commands.add_parser("version")
    metadata.add_argument("--tag")
    plist = commands.add_parser("plist")
    plist.add_argument("--output", type=Path, required=True)
    plist.add_argument("--tag", help="The tag being built, when it's a nightly's")
    plist.add_argument("--build-number", default=os.environ.get("GITHUB_RUN_NUMBER", "1"))
    commands.add_parser("check-config")
    nightly = commands.add_parser("nightly-tag", help="The tag for a nightly build of main")
    nightly.add_argument("--build", required=True, help="The build's number, such as its time")
    for kind in ("formula", "cask"):
        tap = commands.add_parser(kind, help=f"Write the Homebrew {kind} for a release")
        tap.add_argument("--tag", required=True, help="A release's tag; nightlies aren't in the tap")
        tap.add_argument("--sums", type=Path, required=True, help="The release's SHA256SUMS")
        tap.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "check-config":
        check_config()
        return
    if args.command in ("formula", "cask"):
        # The version comes from the tag rather than Cargo.toml, so this script can write the tap
        # files for a release tagged before it had these commands.
        version = stable_tag_version(args.tag)
        write = write_formula if args.command == "formula" else write_cask
        write(args.output, version, args.sums.read_text())
        return
    version = project_version()
    if args.command == "version":
        print(tag_version(args.tag, version) if args.tag else version)
    elif args.command == "nightly-tag":
        print(nightly_tag(version, args.build))
    elif args.command == "plist":
        if args.tag:
            version = tag_version(args.tag, version)
        write_plist(args.output, version, args.build_number)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as error:
        sys.exit(str(error))
