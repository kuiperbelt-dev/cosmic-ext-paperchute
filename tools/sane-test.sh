#!/bin/sh
# Runs the tests that need libsane, in a container with no network and no devices.
set -eu
cd "$(dirname "$0")/.."
root=$(pwd -P)
target=$(readlink -f "${CARGO_TARGET_DIR:-target}")
image=scanner-sane
docker image inspect "$image" >/dev/null 2>&1 || docker build -q -t "$image" tools/sane >/dev/null

# Built first and listed after, so that a build that fails stops here.
built=$(nice -n 10 cargo test -q -p scan-device --test sane --test escl --no-run --message-format=json)
programs=$(printf '%s\n' "$built" |
    python3 -c 'import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if m.get("executable") and m["target"]["name"] in ("sane", "escl"):
        print(m["executable"])')
[ -n "$programs" ]

# The same paths inside as outside: the test program knows where the helper is.
for program in $programs; do
    docker run --rm --network none --name "scanner-sane-test-$$" --user "$(id -u):$(id -g)" \
        -v "$root:$root:ro" -v "$target:$target:ro" "$image" \
        "$program" --include-ignored
done
