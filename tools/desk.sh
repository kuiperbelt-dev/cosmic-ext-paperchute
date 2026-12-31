# shellcheck shell=bash
# Sourced by ui-check.sh and pictures.sh: the window in a virtual desktop, with made-up pages and
# folders of its own. Never the live desktop. Needs REPO set.
export VDESK_NAME=${VDESK_NAME:-paperchute-window}
[ "$VDESK_NAME" != default ] || { echo "desk: the vdesk instance 'default' is not ours" >&2; exit 1; }
unset WAYLAND_DISPLAY DISPLAY DBUS_SESSION_BUS_ADDRESS
SIZE_W=${SIZE_W:-1100}
SIZE_H=${SIZE_H:-720}
BIN=${BIN:-$REPO/target/debug/cosmic-ext-paperchute}
MADE=${MADE:-$REPO/target/debug/examples/made-pages}
# The made-up scanner stands in for the helper: no window run ever asks a real one.
FAKE_SCANNER_BIN=${FAKE_SCANNER_BIN:-$REPO/target/debug/examples/fake-scanner}
RIG=""
APP_PID=""

say() { echo "$(date +%H:%M:%S.%3N) $*" >&2; }
fail() {
    say "FAIL: $*"
    [ -z "${SHOTS:-}" ] || vdesk shot "$SHOTS/failed.png" >/dev/null 2>&1 || true
    [ -z "$RIG" ] || tail -25 "$RIG/app.log" >&2 || true
    exit 1
}

# SLOW=3 stretches every wait, for a busy machine.
pause() { sleep "$(awk "BEGIN { print ${1:-0.6} * ${SLOW:-1} }")"; }

desk_env() { sed -n "s/^$1=//p" "$XDG_RUNTIME_DIR/vdesk-$VDESK_NAME/env"; }

# Runs a command with the app's environment: the virtual desktop's display and bus, and a home,
# runtime folder and XDG folders under $RIG. What the app asks another program to open is written
# to $RIG/opened and nothing is opened.
in_rig() {
    local wayland
    wayland=$(desk_env WAYLAND_DISPLAY)
    case "$wayland" in
        wayland-0 | wayland-1 | "") fail "not a virtual desktop's display: '$wayland'" ;;
        /*) ;;
        *) wayland="$XDG_RUNTIME_DIR/$wayland" ;;
    esac
    # Searches go to the one backend the made-up scanner answers as, whatever this machine has.
    mkdir -p "$RIG/sane" && echo test >"$RIG/sane/dll.conf"
    env -i PATH="$RIG/bin:$PATH" SCAN_DEVICE="$FAKE_SCANNER_BIN" FAKE_SCANNER="${FAKE_SCANNER:-}" \
        SCANNER_MDNS_BROWSE="${SCANNER_MDNS_BROWSE:-}" SCANNER_USB="${SCANNER_USB:-}" COSMIC_SCALE="${COSMIC_SCALE:-1}" \
        SANE_CONFIG_DIR="$RIG/sane" \
        LANG=en_US.UTF-8 HOME="$RIG/home" XDG_RUNTIME_DIR="$RIG/run" \
        XDG_CONFIG_HOME="$RIG/config" XDG_DATA_HOME="$RIG/data" XDG_CACHE_HOME="$RIG/cache" \
        XDG_STATE_HOME="$RIG/state" WAYLAND_DISPLAY="$wayland" XDG_CURRENT_DESKTOP=sway \
        DBUS_SESSION_BUS_ADDRESS="$(desk_env DBUS_SESSION_BUS_ADDRESS)" \
        DBUS_SYSTEM_BUS_ADDRESS="unix:path=$RIG/none" KUIPERBELT_LOG=stderr "$@"
}

# start_app [FILE...]: its output goes to $RIG/app.log.
start_app() {
    : >>"$RIG/app.log"
    local said
    said=$(grep -c ' started with ' "$RIG/app.log" || true)
    in_rig "$BIN" "$@" >>"$RIG/app.log" 2>&1 &
    APP_PID=$!
    for _ in $(seq 600); do
        [ "$(grep -c ' started with ' "$RIG/app.log" || true)" -gt "$said" ] && break
        sleep 0.1
    done
    local end=$((SECONDS + 120))
    until focused; do
        alive || fail "the app did not stay up"
        [ "$SECONDS" -lt "$end" ] || fail "the app's window did not get the keys"
        sleep 0.1
    done
    pause 0.5
}

# Whether sway gives the keys to the app's window.
focused() {
    vdesk sh swaymsg -t get_tree 2>/dev/null | jq -e --argjson pid "$APP_PID" \
        '[recurse(.nodes[]?, .floating_nodes[]?) | select(.focused and .pid == $pid)] | length > 0' >/dev/null
}

alive() { [ -n "$APP_PID" ] && kill -0 "$APP_PID" 2>/dev/null; }

stop_app() {
    [ -n "$APP_PID" ] || return 0
    # Only the process this run started.
    kill "$APP_PID" 2>/dev/null || true
    for _ in $(seq 50); do kill -0 "$APP_PID" 2>/dev/null || break; sleep 0.1; done
    APP_PID=""
}

# rig_up: fresh folders.
rig_up() {
    rig_down
    mkdir -p "${TMPDIR:-/var/tmp}"
    RIG=$(mktemp -d "${TMPDIR:-/var/tmp}/paperchute-desk.XXXXXX")
    mkdir -p "$RIG"/{home/Documents,config,data,cache,state,pages}
    mkdir -m 700 "$RIG/run"
    mkdir "$RIG/bin"
    printf '#!/bin/sh\nprintf "%%s\\n" "$@" >>"%s/opened"\n' "$RIG" >"$RIG/bin/xdg-open"
    chmod +x "$RIG/bin/xdg-open"
}

rig_down() {
    stop_app
    [ -z "$RIG" ] || rm -rf -- "$RIG"
    RIG=""
}

# theme dark|light
theme() {
    local dir=$RIG/config/cosmic/com.system76.CosmicTheme.Mode/v1 v=false
    [ "$1" = dark ] && v=true
    mkdir -p "$dir"
    echo -n "$v" >"$dir/is_dark"
    echo -n false >"$dir/auto_switch"
}

desk_stop() {
    rig_down
    [ -z "${POINTER_PID:-}" ] || kill "$POINTER_PID" 2>/dev/null || true
    vdesk stop >/dev/null 2>&1 || true
}

desk_start() {
    [ -x "$BIN" ] || fail "build first: cargo build"
    [ -x "$MADE" ] || fail "build first: cargo build --example made-pages"
    [ -x "$FAKE_SCANNER_BIN" ] || fail "build first: cargo build -p scan-device --features fake --example fake-scanner"
    trap desk_stop EXIT
    vdesk start "${SIZE_W}x${SIZE_H}" >/dev/null 2>&1 || fail "vdesk '$VDESK_NAME' did not start"
    SOCK=$XDG_RUNTIME_DIR/$(desk_env WAYLAND_DISPLAY)
    # One pointer for the whole run: what a pointer sends just before it goes away can be lost.
    coproc POINTER { python3 -I "$REPO/tools/vinput.py" "$SOCK" "$SIZE_W" "$SIZE_H"; }
}

pointer() {
    local c
    for c in "$@"; do
        echo "$c" >&"${POINTER[1]}"
        local done_
        read -r -t 30 done_ <&"${POINTER[0]}" || fail "the virtual pointer stopped"
    done
}
move() { pointer "move $1 $2"; }
click() { pointer "move $(($1 + 1)) $2" "move $1 $2" "wait 0.05" down "wait 0.05" up "wait 0.2"; }
key() { pointer "key $1" "wait 0.15"; }
chord() { pointer "chord $(IFS=+; echo "$*")" "wait 0.15"; }
shot() { pause 0.4; vdesk shot "$1" >/dev/null; }
