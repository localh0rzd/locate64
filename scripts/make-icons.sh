#!/usr/bin/env bash
# Generates the app icon files from the one source, packaging/linux/locate64.svg:
#   packaging/icons/locate64-<size>.png   (16 32 48 64 128 256)
#   packaging/icons/locate64.ico          (all sizes, for the Windows .exe and installer)
#   web/public/favicon.svg                (the web UI's favicon: the same picture)
# Needs inkscape, ImageMagick (magick) and python3; run it after editing the SVG and commit the results.
#   scripts/make-icons.sh
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
svg="$here/packaging/linux/locate64.svg"
out="$here/packaging/icons"
sizes=(16 32 48 64 128 256)
for tool in inkscape magick python3; do
  command -v "$tool" >/dev/null || { echo "$tool not found" >&2; exit 1; }
done
mkdir -p "$out" "$here/web/public"
pngs=()
for s in "${sizes[@]}"; do
  inkscape "$svg" -w "$s" -h "$s" -o "$out/locate64-$s.png" >/dev/null 2>&1
  magick "$out/locate64-$s.png" -strip -define png:exclude-chunks=date,time "PNG32:$out/locate64-$s.png"
  pngs+=("$out/locate64-$s.png")
done
# An .ico whose images are the PNGs themselves (Vista and later read them; much smaller than BMP entries).
python3 -I - "$out/locate64.ico" "${pngs[@]}" <<'PY'
import struct, sys
dest, files = sys.argv[1], sys.argv[2:]
images = [open(f, "rb").read() for f in files]
head = struct.pack("<HHH", 0, 1, len(images))
offset = 6 + 16 * len(images)
entries = b""
for data in images:
    w, h = struct.unpack(">II", data[16:24])
    entries += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(data), offset)
    offset += len(data)
open(dest, "wb").write(head + entries + b"".join(images))
PY
cp "$svg" "$here/web/public/favicon.svg"
ls -l "$out" "$here/web/public/favicon.svg"
