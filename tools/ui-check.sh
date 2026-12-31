#!/bin/bash
# The main ways through the window, in a virtual desktop with made-up pages: scan, add pictures,
# delete and undo, close and come back, save, save again, discard, open the saved file.
#
#   tools/ui-check.sh [SHOTDIR]
#
# Needs: just ui-check builds the programs; vdesk, jq, pdftotext, tesseract.
# Exits 1 when a step fails. Every step waits for what it needs; WAIT is the seconds it may take.
set -euo pipefail
REPO=$(cd "$(dirname "$0")/.." && pwd)
SHOTS=${1:-}
[ -z "$SHOTS" ] || mkdir -p "$SHOTS"
export VDESK_NAME=${VDESK_NAME:-paperchute-check}
# shellcheck source=tools/desk.sh
source "$REPO/tools/desk.sh"

picture() { [ -z "$SHOTS" ] || shot "$SHOTS/$1.png"; }
doc() { jq -r "$1" "$RIG/data/cosmic-ext-paperchute/unsaved/document.json" 2>/dev/null; }
# is FILTER VALUE
is() { [ "$(doc "$1")" = "$2" ]; }
ready() { is '[.pages[] | select(.ready)] | length' "$1"; }
logged() { grep -q -- "$1" "$RIG/app.log"; }
files() { find "$RIG/home/Documents" -name '*.pdf' | wc -l; }
files_are() { [ "$(files)" = "$1" ]; }
# until_true WHAT COMMAND...
until_true() {
    local what=$1 end=$((SECONDS + ${WAIT:-120}))
    shift
    while [ "$SECONDS" -lt "$end" ]; do
        "$@" && { say "ok: $what"; return 0; }
        sleep 0.1
    done
    doc . >&2 || true
    fail "$what"
}

desk_start
rig_up
theme dark
"$MADE" "$RIG/pages" 2 150 >/dev/null

export FAKE_SCANNER="pages=3,delay-ms=120"
start_app
until_true "a scanner is found" logged "offered"
chord ctrl enter
until_true "three scanned pages arrive" ready 3
until_true "the scan ends well" logged "scan is over without an error"
picture scanned

# A start that does not find the running app becomes one of its own, which the limit ends.
in_rig timeout 60 "$BIN" "$RIG"/pages/*.jpg >>"$RIG/app.log" 2>&1 || fail "the second start did not hand over its files"
until_true "two pictures are added after them" ready 5
pause 1
key delete
until_true "a page is deleted" is '.pages | length' 4
chord ctrl z
until_true "and Undo brings it back" is '.pages | length' 5

stop_app
start_app
until_true "unsaved pages come back after the app is killed" logged "started with 5 pages"
chord ctrl n
until_true "Discard takes every page" is '.pages | length' 0
chord ctrl z
until_true "and Undo brings them back" is '.pages | length' 5
chord ctrl s
until_true "Save writes a file" files_are 1
first=$(find "$RIG/home/Documents" -name '*.pdf')
until_true "and the document is saved" is '.saved' true
words=$(pdftotext "$first" - | wc -w)
[ "$words" -gt 100 ] || fail "the PDF holds $words words"
before=$(sha256sum <"$first")
picture saved

chord ctrl r
until_true "a page is turned" is '[.pages[] | select(.turn != 0)] | length' 1
chord ctrl s
until_true "saving again writes a second file" files_are 2
[ "$(sha256sum <"$first")" = "$before" ] || fail "the first file changed"
until_true "and the document is saved again" is '.saved' true

chord ctrl r
until_true "a page is turned back" is '.saved' false
chord ctrl n
until_true "the changed document is discarded" is '.pages | length' 0

vdesk portal >/dev/null || fail "no file chooser in the virtual desktop"
vdesk choose "$first" >/dev/null
chord ctrl o
until_true "the pages of the saved file open again" ready 5
picture reopened

! grep -qi 'panicked' "$RIG/app.log" || fail "the app panicked"
say "ui-check: ok"
