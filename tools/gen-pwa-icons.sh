#!/usr/bin/env bash
# Regenerates the PWA icons in crates/aether-server/assets/pwa from the Aether mark
# (crates/aether-web/assets/favicon.svg). Needs rsvg-convert and ImageMagick 7 (`magick`).
set -euo pipefail
cd "$(dirname "$0")/.."
SRC=crates/aether-web/assets/favicon.svg
OUT=crates/aether-server/assets/pwa
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
# Maskable: full-bleed ground, the mark inside the 80 % safe zone.
sed -e 's|<rect width="64" height="64" rx="14" fill="#0d1420"/>|<rect width="64" height="64" fill="#0d1420"/><g transform="translate(6.4 6.4) scale(0.8)">|' \
    -e 's|</svg>|</g></svg>|' "$SRC" > "$TMP/maskable.svg"
for s in 48 72 96 128 192 256 512; do
  rsvg-convert -w $s -h $s "$SRC" -o "$TMP/any-$s.png"
  magick "$TMP/any-$s.png" -strip -define webp:lossless=true "$OUT/icon-$s.webp"
done
for s in 192 512; do
  rsvg-convert -w $s -h $s "$TMP/maskable.svg" -o "$TMP/mask-$s.png"
  magick "$TMP/mask-$s.png" -strip -define webp:lossless=true "$OUT/icon-maskable-$s.webp"
done
rsvg-convert -w 180 -h 180 "$TMP/maskable.svg" -o "$TMP/apple.png"
magick "$TMP/apple.png" -strip "$OUT/apple-touch-icon.png"
for s in 16 32 48; do rsvg-convert -w $s -h $s "$SRC" -o "$TMP/ico-$s.png"; done
magick "$TMP/ico-16.png" "$TMP/ico-32.png" "$TMP/ico-48.png" "$OUT/favicon.ico"
