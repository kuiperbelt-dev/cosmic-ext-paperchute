#!/bin/bash
# build.sh DOWNLOADS OUT: builds cosmic-ext-paperchute-reader-pp_VERSION_amd64.deb in OUT, from
# files already in DOWNLOADS. Nothing is fetched; every input is checked against its SHA-256.
#
# DOWNLOADS holds onnxruntime-linux-x64-1.32.0.tgz (github.com/microsoft/onnxruntime releases)
# and the folders PP-OCRv6_small_det_onnx and PP-OCRv6_small_rec_onnx (huggingface.co/PaddlePaddle).
# Needs g++, libpng-dev, python3-yaml and dpkg-deb.
set -euo pipefail
umask 022
[ $# = 2 ] || { echo "usage: $0 DOWNLOADS OUT" >&2; exit 2; }
from=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
here=$(dirname "$(realpath "$0")")

name=cosmic-ext-paperchute-reader-pp
version=0.1.0
runtime=onnxruntime-linux-x64-1.32.0

(cd "$from" && sha256sum --check --strict --quiet "$here/SHA256SUMS")

work=$(mktemp -d "$out/work.XXXXXX")
trap 'rm -rf "$work"' EXIT
tar -xzf "$from/$runtime.tgz" -C "$work"
root=$work/root
lib=$root/usr/lib/$name
doc=$root/usr/share/doc/$name
readers=$root/usr/share/cosmic-ext-paperchute/readers
install -d "$root/DEBIAN" "$lib" "$doc" "$readers"

g++ -O2 -std=c++17 -s -I "$work/$runtime/include" "$here/ppocr.cpp" -o "$lib/ppocr" \
    -L "$work/$runtime/lib" -lonnxruntime -lpng -Wl,-rpath,'$ORIGIN'
install -m 0644 "$work/$runtime/lib/libonnxruntime.so.1" "$lib/libonnxruntime.so.1"
install -m 0644 "$from/PP-OCRv6_small_det_onnx/inference.onnx" "$lib/det.onnx"
install -m 0644 "$from/PP-OCRv6_small_rec_onnx/inference.onnx" "$lib/rec.onnx"
# The characters the model tells apart, one to a line. Every one is text, `~` and `null` too.
python3 -I - "$from/PP-OCRv6_small_rec_onnx/inference.yml" > "$lib/dict.txt" <<'PY'
import sys, yaml
with open(sys.argv[1], encoding="utf-8") as f:
    model = yaml.load(f, Loader=yaml.BaseLoader)
sys.stdout.buffer.write("".join(c + "\n" for c in model["PostProcess"]["character_dict"]).encode())
PY

at=/usr/lib/$name
cat > "$readers/ppocr-small.json" <<JSON
{
  "protocol": 1,
  "name": "PP-OCRv6 small",
  "version": "6",
  "license": "Apache-2.0",
  "languages": ["eng"],
  "command": ["$at/ppocr", "$at/det.onnx", "$at/rec.onnx", "$at/dict.txt", "1600", "4"],
  "sends_pages": false
}
JSON

install -m 0644 "$here/copyright" "$doc/copyright"
install -m 0644 /usr/share/common-licenses/Apache-2.0 "$doc/LICENSE.Apache-2.0"
install -m 0644 "$work/$runtime/LICENSE" "$doc/onnxruntime-LICENSE"
install -m 0644 "$work/$runtime/ThirdPartyNotices.txt" "$doc/onnxruntime-ThirdPartyNotices.txt"

cat > "$root/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Architecture: amd64
Maintainer: Preston Brown <7024735+prestonbrown@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6, libstdc++6, libgcc-s1, libpng16-16t64 | libpng16-16
Enhances: cosmic-ext-paperchute
Section: graphics
Priority: optional
Description: PP-OCRv6 text reader for Paperchute
 Reads the words on scanned pages with the PP-OCRv6 small models, on this computer.
 Better than Tesseract on photographed pages and posters. It takes more memory.
 Choose it in Paperchute's Scan settings.
CONTROL

dpkg-deb --root-owner-group --build "$root" "$out/${name}_${version}_amd64.deb"
