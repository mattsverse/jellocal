#!/bin/bash
# Archives the release binary for one Linux or Windows target into dist/; on Linux, also builds
# .deb and .rpm packages (with nfpm, from mise).
set -euo pipefail
cd "$(dirname "$0")/.."

target="${1:?Usage: $0 <rust target triple>}"
# CI passes the validated version; locally, read it from Cargo.toml.
version="${VERSION:-$(python3 scripts/release.py version)}"
# On Windows, with GSTREAMER_ROOT (from `scripts/gstreamer.py fetch`, as releases do), the app
# plays with GStreamer and the archive carries the parts of it that it uses. Without it, it plays
# with Media Foundation. Linux always uses the system's GStreamer.
features=()
if [[ "$target" == *-windows-* && -n "${GSTREAMER_ROOT:-}" ]]; then
  features=(--features gstreamer)
  export PKG_CONFIG_PATH="$GSTREAMER_ROOT/lib/pkgconfig"
  if [[ -e "$GSTREAMER_ROOT/bin/pkg-config.exe" ]]; then
    export PKG_CONFIG="$GSTREAMER_ROOT/bin/pkg-config.exe"
  fi
fi
cargo build --release --locked ${features[@]+"${features[@]}"} --target "$target" --target-dir "$PWD/target"

name="jellocal-$version-$target"
staging="$PWD/target/package/$name"
rm -rf "$staging"
mkdir -p "$staging" dist
cp README.md LICENSE "$staging/"
case "$target" in
  *-windows-*)
    cp "target/$target/release/jellocal.exe" "$staging/"
    if [[ "${#features[@]}" -gt 0 ]]; then
      python scripts/gstreamer.py bundle --root "$GSTREAMER_ROOT" --dest "$staging" \
        --binary "$staging/jellocal.exe"
    fi
    # The files this release puts in the app's folder, so the next update retires only what it
    # dropped (src/updates/install/folder.rs). Not the docs, which updates leave alone.
    (cd "$staging" && find . -type f ! -path ./README.md ! -path ./LICENSE | sed 's|^\./||' |
      LC_ALL=C sort > "$staging.files")
    mv "$staging.files" "$staging/jellocal-files.txt"
    rm -f "dist/$name.zip"
    (cd "$staging/.." && pwsh -NoProfile -Command "Compress-Archive -Path '$name' -DestinationPath '../../dist/$name.zip'")
    echo "Ready: dist/$name.zip"
    ;;
  *)
    cp "target/$target/release/jellocal" "$staging/"
    tar -C "$staging/.." -czf "dist/$name.tar.gz" "$name"
    echo "Ready: dist/$name.tar.gz"
    ;;
esac

case "$target" in
  x86_64-unknown-linux-gnu) arch=amd64 ;;
  aarch64-unknown-linux-gnu) arch=arm64 ;;
  *) exit 0 ;;
esac
# assets/linux/nfpm.yaml reads the binary from here, and VERSION and NFPM_ARCH from the environment.
mkdir -p target/package/linux
cp "target/$target/release/jellocal" target/package/linux/jellocal
for packager in deb rpm; do
  VERSION="$version" NFPM_ARCH="$arch" nfpm pkg -f assets/linux/nfpm.yaml -p "$packager" -t dist/
done
