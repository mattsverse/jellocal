#!/bin/bash
# Renders the app icon (assets/icons/icon.svg) into the macOS .icns and the Linux hicolor PNGs.
# Needs resvg (from mise) and macOS's iconutil; rerun after editing the SVG and commit the output.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname -s)" == Darwin ]] || { echo 'Making the .icns needs macOS (iconutil).' >&2; exit 1; }

svg=assets/icons/icon.svg
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
iconset="$work/AppIcon.iconset"
mkdir -p "$iconset" assets/linux/icons
for size in 16 32 128 256 512; do
  resvg -w "$size" -h "$size" "$svg" "$iconset/icon_${size}x${size}.png"
  resvg -w $((size * 2)) -h $((size * 2)) "$svg" "$iconset/icon_${size}x${size}@2x.png"
done
iconutil -c icns "$iconset" -o assets/macos/AppIcon.icns
for size in 32 48 64 128 256 512; do
  resvg -w "$size" -h "$size" "$svg" "assets/linux/icons/$size.png"
done
echo "Wrote assets/macos/AppIcon.icns and assets/linux/icons/*.png"
