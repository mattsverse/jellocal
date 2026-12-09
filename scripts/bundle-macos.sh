#!/bin/bash
# Builds Jellocal.app into dist/. CI sets JELLOCAL_VERSION and JELLOCAL_REPOSITORY, which the
# updater compiles in (src/updates/mod.rs).
set -euo pipefail
cd "$(dirname "$0")/.."

[[ "$(uname -s)" == Darwin ]] || { echo 'Bundling the macOS app needs macOS.' >&2; exit 1; }

# By default this builds for the current Mac. `--universal` builds for both Apple
# Silicon and Intel Macs, as releases ship. `--dev` builds an unoptimized bundle for the current
# Mac into the host target directory, so it reuses what `cargo test` already compiled (CI does this).
dev=
case "${1:-}" in
  '') targets=("$(rustc -vV | sed -n 's/^host: //p')") ;;
  --universal) targets=(aarch64-apple-darwin x86_64-apple-darwin) ;;
  --dev) dev=1 ;;
  *) echo "Usage: $0 [--universal | --dev]" >&2; exit 2 ;;
esac

# With GSTREAMER_ROOT (from `scripts/gstreamer.py fetch`, as releases do), the app plays with
# GStreamer and carries the parts of it that it uses, in Contents/Frameworks/GStreamer.framework.
# Without it, it plays with AVFoundation.
features=()
if [[ -n "${GSTREAMER_ROOT:-}" ]]; then
  features=(--features gstreamer)
  export PKG_CONFIG_PATH="$GSTREAMER_ROOT/lib/pkgconfig"
  # Its libraries are universal, so the Intel build links to them from an Apple Silicon Mac.
  export PKG_CONFIG_ALLOW_CROSS=1
fi

# Keep artifact paths deterministic even with a user-configured target directory.
desktop=()
if [[ -n "$dev" ]]; then
  # No deployment target here: setting it would rerun build scripts that `cargo test` already ran.
  cargo build --locked ${features[@]+"${features[@]}"} --target-dir "$PWD/target"
  desktop+=(target/debug/jellocal)
else
  export MACOSX_DEPLOYMENT_TARGET=13.0
  for target in "${targets[@]}"; do
    cargo build --release --locked ${features[@]+"${features[@]}"} --target "$target" --target-dir "$PWD/target"
    desktop+=("target/$target/release/jellocal")
  done
fi

bundle="$PWD/dist/Jellocal.app"
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
lipo -create "${desktop[@]}" -output "$bundle/Contents/MacOS/jellocal"
# A release build passes RELEASE_TAG, which may be a nightly's.
python3 scripts/release.py plist ${RELEASE_TAG:+--tag "$RELEASE_TAG"} --output "$bundle/Contents/Info.plist"
cp LICENSE assets/macos/AppIcon.icns "$bundle/Contents/Resources/"
if [[ -n "${GSTREAMER_ROOT:-}" ]]; then
  python3 scripts/gstreamer.py bundle --root "$GSTREAMER_ROOT" \
    --dest "$bundle/Contents/Frameworks/GStreamer.framework" --binary "$bundle/Contents/MacOS/jellocal"
fi
source scripts/sign-frameworks.sh
sign_frameworks "$bundle" --sign -
codesign --force --sign - "$bundle"
echo "Ready: $bundle"
