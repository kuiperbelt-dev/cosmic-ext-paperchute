#!/usr/bin/env python3
"""A text reader for Paperchute, as small as one can be: it asks tesseract."""

import json
import subprocess
import sys

asked = json.load(sys.stdin)
if asked["version"] != 1:
    sys.exit("unknown version")

table = subprocess.run(
    ["tesseract", asked["picture"], "stdout",
     "-l", "+".join(asked["languages"]), "--dpi", str(asked["dpi"]), "tsv"],
    check=True, capture_output=True, text=True,
).stdout

words, lines = [], {}
for row in table.splitlines():
    f = row.split("\t")
    if len(f) < 12 or f[0] != "5" or not f[11].strip():
        continue
    words.append({
        "left": int(f[6]), "top": int(f[7]), "width": int(f[8]), "height": int(f[9]),
        "text": f[11],
        # One number for each line of the page.
        "line": lines.setdefault(tuple(f[2:5]), len(lines)),
        "confidence": max(0.0, float(f[10])) / 100,
    })

json.dump({"version": 1, "words": words}, sys.stdout)
