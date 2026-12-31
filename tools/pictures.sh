#!/bin/bash
# Pictures of every state, dark, light and at 460 wide.
#
#   tools/pictures.sh OUTDIR
#   SIZE_W=460 tools/pictures.sh OUTDIR
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:?a folder for the pictures}
mkdir -p "$OUT"
export VDESK_NAME=${VDESK_NAME:-paperchute-pictures}
export SIZE_W=${SIZE_W:-1100}
source "$REPO/tools/desk.sh"
WIDTH=$([ "$SIZE_W" -gt 700 ] && echo wide || echo narrow)

# at WIDE_X WIDE_Y NARROW_X NARROW_Y: a click at the place for this width.
at() { if [ "$WIDTH" = wide ]; then click "$1" "$2"; else click "$3" "$4"; fi; }

screens() {
    local out="$OUT/$WIDTH-$1"
    rig_up
    theme "$1"
    "$MADE" "$RIG/pages" 10 150 >/dev/null
    FAKE_SCANNER="two=1" SCANNER_MDNS_BROWSE="$REPO/tools/fake-mdns.sh" start_app
    pause 2
    shot "$out-cards.png"
    stop_app
    rm -rf "$RIG/data/cosmic-ext-paperchute"
    FAKE_SCANNER="none=1" start_app
    pause 4
    shot "$out-none.png"
    stop_app
    rm -rf "$RIG/data/cosmic-ext-paperchute"
    FAKE_SCANNER="" start_app
    pause 2
    shot "$out-opening.png"
    stop_app
    printf '%s' '{"last":"Example Gone 1","device":{"name":"x:0","vendor":"Example","model":"Gone 1","kind":""},"of":{}}' \
        >"$RIG/data/cosmic-ext-paperchute/scanners.json"
    FAKE_SCANNER="" start_app
    pause 3
    shot "$out-away.png"
    stop_app
    rm -rf "$RIG/data/cosmic-ext-paperchute"
    FAKE_SCANNER="pages=10,delay-ms=250" start_app
    pause 2
    chord ctrl enter
    pause 2
    shot "$out-arriving.png"
    key esc
    pause 1
    chord ctrl a
    key delete
    pause 1
    stop_app
    FAKE_SCANNER="feeder-only=1,pages=10,jam-after=2" start_app
    pause 2
    chord ctrl enter
    pause 6
    shot "$out-jam.png"
    chord ctrl a
    key delete
    pause 1
    stop_app
    FAKE_SCANNER="pages=2,one-sheet=3" start_app
    pause 2
    chord ctrl enter
    pause 6
    shot "$out-next-sheet.png"
    key esc
    pause 1
    chord ctrl a
    key delete
    pause 1
    stop_app
    start_app "$RIG"/pages/*.jpg
    pause 10
    shot "$out-pages.png"
    pointer "press ctrl"
    at 206 285 126 487
    pointer "release ctrl"
    pause 1
    shot "$out-selected.png"
    key esc
    at 1000 66 364 72
    pause 2
    shot "$out-page-drawer.png"
    key esc
    at 261 126 429 643
    pause 1
    shot "$out-settings.png"
    key esc
    at 145 75 230 585
    pause 1
    shot "$out-scanners.png"
    key esc
    chord ctrl k
    pause 2
    shot "$out-crop.png"
    key esc
    at 80 643 302 693
    pause 1
    shot "$out-save-choices.png"
    key esc
    chord ctrl s
    pause 45
    shot "$out-saved.png"
    chord ctrl enter
    pause 2
    shot "$out-new-document.png"
    stop_app
}

desk_start
screens dark
screens light
say "pictures in $OUT"
