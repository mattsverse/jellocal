#!/usr/bin/env bash
# Generates the static icons and the web manifest into website/public/ using resvg. The social
# card is scripts/og.ts.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PUBLIC="$ROOT/public"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$PUBLIC"

# Tightly framed SVG favicon (fills the viewport cleanly in browser tabs and bookmarks).
cat > "$PUBLIC/favicon.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="100 100 824 824">
  <rect x="100" y="100" width="824" height="824" rx="185" fill="#151830"/>
  <path d="M272 520 C272 360 384 268 512 268 C640 268 752 360 752 520
           C712 500 672 540 632 520 C592 500 552 540 512 520
           C472 500 432 540 392 520 C352 500 312 540 272 520 Z" fill="#8fb4ff"/>
  <path d="M380 360 C400 320 440 300 480 296" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="22" stroke-linecap="round"/>
  <g fill="none" stroke="#a98bff" stroke-width="30" stroke-linecap="round">
    <path d="M352 560 C332 610 372 650 352 700 C336 740 360 770 352 800"/>
    <path d="M512 560 C492 620 532 670 512 730 C498 770 520 790 512 820"/>
    <path d="M672 560 C652 610 692 650 672 700 C656 740 680 770 672 800"/>
  </g>
</svg>
EOF

# Square full-bleed SVG for apple-touch-icon (iOS/macOS applies its own corner mask).
cat > "$TMP/apple-touch.svg" <<'EOF'
<svg xmlns="http://www.w3.org/2000/svg" viewBox="100 100 824 824">
  <rect x="100" y="100" width="824" height="824" fill="#151830"/>
  <path d="M272 520 C272 360 384 268 512 268 C640 268 752 360 752 520
           C712 500 672 540 632 520 C592 500 552 540 512 520
           C472 500 432 540 392 520 C352 500 312 540 272 520 Z" fill="#8fb4ff"/>
  <path d="M380 360 C400 320 440 300 480 296" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="22" stroke-linecap="round"/>
  <g fill="none" stroke="#a98bff" stroke-width="30" stroke-linecap="round">
    <path d="M352 560 C332 610 372 650 352 700 C336 740 360 770 352 800"/>
    <path d="M512 560 C492 620 532 670 512 730 C498 770 520 790 512 820"/>
    <path d="M672 560 C652 610 692 650 672 700 C656 740 680 770 672 800"/>
  </g>
</svg>
EOF

# The 1200x630 social card (og.png) needs the site's web fonts, so Chrome renders it:
# see scripts/og.ts.

resvg --width 32 --height 32 "$PUBLIC/favicon.svg" "$PUBLIC/favicon-32.png"
resvg --width 180 --height 180 "$TMP/apple-touch.svg" "$PUBLIC/apple-touch-icon.png"
resvg --width 192 --height 192 "$PUBLIC/favicon.svg" "$PUBLIC/icon-192.png"
resvg --width 512 --height 512 "$PUBLIC/favicon.svg" "$PUBLIC/icon-512.png"

cat > "$PUBLIC/site.webmanifest" <<'EOF'
{
  "name": "Jellocal",
  "short_name": "Jellocal",
  "description": "The desktop Jellyfin client that keeps playing offline.",
  "start_url": "/",
  "display": "standalone",
  "background_color": "#0e0a09",
  "theme_color": "#0e0a09",
  "icons": [
    { "src": "/icon-192.png", "sizes": "192x192", "type": "image/png" },
    { "src": "/icon-512.png", "sizes": "512x512", "type": "image/png" }
  ]
}
EOF

ls -lh "$PUBLIC"
