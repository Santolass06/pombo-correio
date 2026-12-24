#!/usr/bin/env bash
: <<'HELP'
Draws the icon for every system from the drawings in
ui/src-tauri/icons/source. Up to 32 px it uses the simpler one, without the
letter, which at that size is only a smudge.

  scripts/icons.sh
HELP
set -euo pipefail
cd "$(dirname "$0")/../ui/src-tauri/icons"
D=$(mktemp -d /var/tmp/pombo-icons.XXXXXX)
trap 'rm -r "$D"' EXIT

(cd ../.. && npx tauri icon src-tauri/icons/source/manifest.json) >"$D/log" 2>&1 || { cat "$D/log"; exit 1; }
rm -r ios
rsvg-convert -w 32 -h 32 source/small.svg -o "$D/32.png"
magick "$D/32.png" -define png:color-type=6 32x32.png
rsvg-convert -w 30 -h 30 source/small.svg -o "$D/30.png"
magick "$D/30.png" -define png:color-type=6 Square30x30Logo.png
for size in 16 24 32; do rsvg-convert -w $size -h $size source/small.svg -o "$D/s$size.png"; done
for size in 48 64 256; do rsvg-convert -w $size -h $size source/icon.svg -o "$D/l$size.png"; done
magick "$D/s32.png" "$D/s16.png" "$D/s24.png" "$D/l48.png" "$D/l64.png" "$D/l256.png" icon.ico
cp source/small.svg ../../public/favicon.svg
echo "icons drawn"
