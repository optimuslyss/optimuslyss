#!/usr/bin/env bash
# Renders the avatars and writes web/public/avatars/<id>.webp (128 px: the largest tile, 64 px, on a 2x screen; no metadata).
# Needs Blender 5 and ImageMagick. Usage: scripts/avatars/build.sh [id ...]
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
blender --background --factory-startup --python-exit-code 1 --python "$root/scripts/avatars/render.py" -- "$tmp" "$@" >"$tmp/log" 2>&1 || {
  tail -30 "$tmp/log" >&2
  exit 1
}
for png in "$tmp"/*.png; do
  magick "$png" -filter Lanczos -resize 128x128 -strip -define webp:method=6 -define webp:alpha-quality=90 -quality 82 \
    "$root/web/public/avatars/$(basename "$png" .png).webp"
done
