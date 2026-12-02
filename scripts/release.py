#!/usr/bin/env python3
"""Release metadata for Jellocal (Python 3.11+), following Postden's release scheme.

    release.py version [--tag TAG]       the version Cargo.toml (or a release/nightly tag) builds
    release.py nightly-tag --build N     the tag for nightly build N of the next patch
    release.py plist --output PATH       the app's Info.plist, versioned for --tag
    release.py check-config              release-please bumps Cargo.toml and Cargo.lock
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
VERSION = re.compile(r"(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)")
# A nightly build of the next patch release; the updater (src/updates/version.rs) reads the same form.
NIGHTLY = re.compile(rf"({VERSION.pattern})-nightly\.([1-9][0-9]*)")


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
    if nightly and nightly.group(1) == next_patch(version):
        return tag.removeprefix("v")
    raise ValueError(
        f"Release tag {tag!r} must match Cargo.toml: v{version}, or v{next_patch(version)}-nightly.N"
    )


def write_plist(output, version, build_number="1"):
    if not re.fullmatch(r"[1-9][0-9]{0,3}", build_number):
        raise ValueError("The bundle build number must be an integer from 1 to 9999")
    with (ROOT / "assets/macos/Info.plist").open("rb") as source:
        metadata = plistlib.load(source)
    # macOS wants major.minor.patch here, so a nightly shows the release it leads up to.
    metadata["CFBundleShortVersionString"] = version.split("-", 1)[0]
    metadata["CFBundleVersion"] = build_number
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open("wb") as target:
        plistlib.dump(metadata, target)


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
    args = parser.parse_args()
    if args.command == "check-config":
        check_config()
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
