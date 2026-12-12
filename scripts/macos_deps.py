"""Find a compatible Cargo dependency artifact from a trusted GitHub Actions run."""

import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib


def artifact_name(target, deployment, toolchain):
    # release-please bumps Jellocal's own version in both files. We always rebuild it.
    manifest = tomllib.loads(Path("Cargo.toml").read_text())
    lock = tomllib.loads(Path("Cargo.lock").read_text())
    del manifest["package"]["version"]
    for package in lock["package"]:
        if package["name"] == "jellocal" and "source" not in package:
            del package["version"]
    digest = hashlib.sha256(json.dumps([manifest, lock, deployment, toolchain]).encode())
    digest.update(Path("scripts/gstreamer.py").read_bytes())
    return f"macos-deps-v1-{target}-{digest.hexdigest()}"


def trusted(run, branch, test):
    if run["conclusion"] != "success" or run["head_branch"] != branch:
        return False
    source = run["path"], run["event"]
    if test:
        return source == (".github/workflows/release.yml", "workflow_dispatch")
    return branch == "main" and source in {
        (".github/workflows/nightly.yml", "schedule"),
        (".github/workflows/release-please.yml", "push"),
    }


def api(path):
    endpoint = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/{path}"
    return json.loads(subprocess.check_output(["gh", "api", endpoint], timeout=20))


def find_run(name, branch, test):
    # A name alone is not proof of origin. PRs can upload artifacts with arbitrary names.
    for artifact in api(f"artifacts?name={name}")["artifacts"]:
        run = artifact["workflow_run"]
        if (artifact["expired"] or not run or run["head_branch"] != branch
                or str(run["head_repository_id"]) != os.environ["GITHUB_REPOSITORY_ID"]):
            continue
        if trusted(api(f"runs/{run['id']}"), branch, test):
            return run["id"]
    return ""


if __name__ == "__main__":
    tools = [subprocess.check_output(cmd, text=True) for cmd in (
        ["rustc", "-vV"], ["xcodebuild", "-version"], ["xcrun", "--show-sdk-build-version"]
    )]
    name = artifact_name(sys.argv[1], os.environ["MACOSX_DEPLOYMENT_TARGET"], tools)
    print(f"name={name}")
    test = not os.environ["RELEASE_TAG"]
    try:
        run_id = find_run(name, os.environ["GITHUB_REF_NAME"] if test else "main", test)
        print(f"run={run_id}")
    except (subprocess.SubprocessError, OSError, ValueError) as error:
        print(f"Dependency lookup failed, building from scratch: {error}", file=sys.stderr)
