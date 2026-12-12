"""Find a compatible Cargo dependency artifact from a trusted GitHub Actions run."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent


def toolchain(target):
    commands = [["rustc", "-vV"]]
    if target.endswith("-apple-darwin"):
        commands += [["xcodebuild", "-version"], ["xcrun", "--show-sdk-build-version"]]
    else:
        # Windows cross-builds also compile host tools on Ubuntu.
        commands += [["cc", "--version"], ["ld", "--version"]]
        if target.endswith("-windows-msvc"):
            commands += [["cargo-xwin", "--version"], ["clang", "--version"], ["lld-link", "--version"]]
        else:
            commands.append([
                "dpkg-query", "-W", "libc6-dev", "libclang-dev", "libxkbcommon-dev",
                "libwayland-dev", "libdbus-1-dev", "libudev-dev", "libgstreamer1.0-dev",
                "libgstreamer-plugins-base1.0-dev", "libass-dev",
            ])
    versions = [subprocess.check_output(cmd, text=True) for cmd in commands]
    if target.endswith("-windows-msvc"):
        versions.append(os.environ["XWIN_SDK_SHA256"])
    return versions


def artifact_name(target, deployment, tools):
    # release-please bumps Jellocal's own version in both files. We always rebuild it.
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    del manifest["package"]["version"]
    for package in lock["package"]:
        if package["name"] == "jellocal" and "source" not in package:
            del package["version"]
    digest = hashlib.sha256(json.dumps([manifest, lock, deployment, tools]).encode())
    if target.endswith("-apple-darwin"):
        platform = "macos"
    elif target.endswith("-windows-msvc"):
        platform = "windows"
    else:
        platform = "linux"
    if platform != "linux":
        digest.update((ROOT / "scripts/gstreamer.py").read_bytes())
    return f"{platform}-deps-v1-{target}-{digest.hexdigest()}"


def trusted(run, branch, dry_run):
    if run["conclusion"] != "success" or run["head_branch"] != branch:
        return False
    source = run["path"], run["event"]
    if dry_run:
        return source == (".github/workflows/release.yml", "workflow_dispatch")
    return branch == "main" and source in {
        (".github/workflows/nightly.yml", "schedule"),
        (".github/workflows/release-please.yml", "push"),
    }


def api(path):
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint], timeout=20))


def find_run(name, branch, dry_run):
    # A name alone is not proof of origin. PRs can upload artifacts with arbitrary names.
    for artifact in api(f"artifacts?name={name}")["artifacts"]:
        run = artifact["workflow_run"]
        if (
            artifact["expired"]
            or not run
            or run["head_branch"] != branch
            or str(run["head_repository_id"]) != os.environ["GITHUB_REPOSITORY_ID"]
        ):
            continue
        if trusted(api(f"runs/{run['id']}"), branch, dry_run):
            return run["id"]
    return ""


if __name__ == "__main__":
    target = sys.argv[1]
    name = artifact_name(target, os.environ.get("MACOSX_DEPLOYMENT_TARGET"), toolchain(target))
    print(f"name={name}")
    dry_run = not os.environ["RELEASE_TAG"]
    try:
        run_id = find_run(name, os.environ["GITHUB_REF_NAME"] if dry_run else "main", dry_run)
        print(f"run={run_id}")
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        print(f"Dependency lookup failed, building from scratch: {error}", file=sys.stderr)
