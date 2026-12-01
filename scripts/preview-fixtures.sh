#!/usr/bin/env bash
# Writes one small fixture file of each kind the web app's Preview pane shows
# (text with HTML markup, UTF-16 text, PNG, PDF, WAV, WebM, zip, tar.gz,
# binary, an HTML file, a folder) into DIR, for checking the Preview by hand:
#
#   scripts/preview-fixtures.sh DIR
#
# Needs python3; the WebM (a 20 s video, so that seeking needs range requests)
# only with ffmpeg. See web/README.md, "Checking the Preview by hand".
set -euo pipefail
dir="${1:?usage: scripts/preview-fixtures.sh DIR}"
mkdir -p "$dir/folder/sub"
printf '<b>not bold</b> <img src=x onerror=alert(1)> <script>alert(2)</script>\nline two\n' >"$dir/markup.txt"
printf 'aaaa' >"$dir/folder/a.txt"
printf 'b' >"$dir/folder/sub/b.txt"
printf '\0\1\2\3 binary \xff\xfe' >"$dir/binary.dat"
printf '<h1>HTML file</h1><script>alert(3)</script>' >"$dir/page.html"
if command -v ffmpeg >/dev/null; then
  ffmpeg -nostdin -v error -y -f lavfi -i testsrc2=size=320x240:rate=25:duration=20 \
    -c:v libvpx -b:v 2M -minrate 2M -maxrate 2M "$dir/clip.webm" </dev/null || true
fi
python3 - "$dir" <<'PY'
import math, struct, sys, tarfile, wave, zipfile, zlib, io, os
d = sys.argv[1]

def png(path, w=160, h=120):
    raw = b"".join(b"\0" + bytes(c for x in range(w) for c in (x * 255 // w, y * 255 // h, 90)) for y in range(h))
    def chunk(t, data):
        return struct.pack(">I", len(data)) + t + data + struct.pack(">I", zlib.crc32(t + data))
    open(path, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b""))

def pdf(path):
    body = "0 0 0 rg 20 20 160 80 re f BT /F1 24 Tf 20 140 Td (locate64 pdf) Tj ET"
    objs = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
            f"<< /Length {len(body)} >>\nstream\n{body}\nendstream", "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    out = b"%PDF-1.4\n"; offs = []
    for i, o in enumerate(objs):
        offs.append(len(out)); out += f"{i+1} 0 obj\n{o}\nendobj\n".encode()
    x = len(out)
    out += f"xref\n0 {len(objs)+1}\n0000000000 65535 f \n".encode() + b"".join(f"{o:010d} 00000 n \n".encode() for o in offs)
    out += f"trailer\n<< /Size {len(objs)+1} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n".encode()
    open(path, "wb").write(out)

png(f"{d}/photo.png"); pdf(f"{d}/paper.pdf")
with wave.open(f"{d}/tone.wav", "wb") as w:
    w.setnchannels(1); w.setsampwidth(2); w.setframerate(8000)
    w.writeframes(b"".join(struct.pack("<h", int(8000 * math.sin(i / 8))) for i in range(8000 * 3)))
with zipfile.ZipFile(f"{d}/bundle.zip", "w") as z:
    z.writestr("readme.txt", "hello"); z.writestr("src/main.rs", "fn main() {}")
with tarfile.open(f"{d}/bundle.tar.gz", "w:gz") as t:
    for n in ("a.txt", "dir/b.txt"):
        i = tarfile.TarInfo(n); i.size = 3; t.addfile(i, io.BytesIO(b"abc"))
open(f"{d}/utf16.txt", "wb").write(b"\xff\xfe" + "Grüße, UTF-16".encode("utf-16-le"))
PY
ls -l "$dir"
