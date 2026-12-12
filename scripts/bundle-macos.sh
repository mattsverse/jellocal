#!/bin/bash
# Builds Jellocal.app into dist/. CI sets JELLOCAL_VERSION and JELLOCAL_REPOSITORY, which the
# updater compiles in (src/updates/mod.rs).
set -euo pipefail
cd "$(dirname "$0")/.."

[[ "$(uname -s)" == Darwin ]] || { echo 'Bundling the macOS app needs macOS.' >&2; exit 1; }

# By default this builds for the current Mac. `--universal` builds for both Apple
# Silicon and Intel Macs. Releases build those in parallel and pass their artifacts to
# `--prebuilt-universal DIR`. `--dev` builds an unoptimized bundle for the current
# Mac into the host target directory, so it reuses what `cargo test` already compiled (CI does this).
dev=
prebuilt=
case "${1:-}" in
  '') targets=("$(rustc -vV | sed -n 's/^host: //p')") ;;
  --universal|--prebuilt-universal)
    targets=(aarch64-apple-darwin x86_64-apple-darwin)
    if [[ "$1" == --prebuilt-universal ]]; then prebuilt="${2:?Missing artifact directory}"; fi
    ;;
  --dev) dev=1 ;;
  *) echo "Usage: $0 [--universal | --prebuilt-universal DIR | --dev]" >&2; exit 2 ;;
esac

# The app carries the parts of GStreamer it plays with, in Contents/Frameworks/GStreamer.framework,
# from GSTREAMER_ROOT (`scripts/gstreamer.py fetch`, as releases do).
[[ -n "${GSTREAMER_ROOT:-}" ]] || {
  echo 'Set GSTREAMER_ROOT to the macOS GStreamer from scripts/gstreamer.py fetch.' >&2
  exit 1
}
export PKG_CONFIG_PATH="$GSTREAMER_ROOT/lib/pkgconfig"
# Its libraries are universal, so the Intel build links to them from an Apple Silicon Mac.
export PKG_CONFIG_ALLOW_CROSS=1

# Keep artifact paths deterministic even with a user-configured target directory.
desktop=()
if [[ -n "$dev" ]]; then
  # No deployment target here: setting it would rerun build scripts that `cargo test` already ran.
  cargo build --locked --target-dir "$PWD/target"
  desktop+=(target/debug/jellocal)
elif [[ -n "$prebuilt" ]]; then
  for target in "${targets[@]}"; do
    desktop+=("$prebuilt/$target/jellocal")
  done
else
  export MACOSX_DEPLOYMENT_TARGET=13.0
  for target in "${targets[@]}"; do
    cargo build --release --locked --target "$target" --target-dir "$PWD/target"
    desktop+=("target/$target/release/jellocal")
  done
fi

bundle="$PWD/dist/Jellocal.app"
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
lipo -create "${desktop[@]}" -output "$bundle/Contents/MacOS/jellocal"
# GitHub artifact downloads lose the executable bit.
chmod +x "$bundle/Contents/MacOS/jellocal"
if [[ ${#desktop[@]} == 2 ]]; then
  lipo "$bundle/Contents/MacOS/jellocal" -verify_arch arm64
  lipo "$bundle/Contents/MacOS/jellocal" -verify_arch x86_64
fi
# A release build passes RELEASE_TAG, which may be a nightly's.
python3 scripts/release.py plist ${RELEASE_TAG:+--tag "$RELEASE_TAG"} --output "$bundle/Contents/Info.plist"
cp LICENSE assets/macos/AppIcon.icns "$bundle/Contents/Resources/"
python3 scripts/gstreamer.py bundle --root "$GSTREAMER_ROOT" \
  --dest "$bundle/Contents/Frameworks/GStreamer.framework" --binary "$bundle/Contents/MacOS/jellocal"
source scripts/sign-frameworks.sh
sign_frameworks "$bundle" --sign -
codesign --force --sign - "$bundle"
echo "Ready: $bundle"
