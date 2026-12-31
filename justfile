# Tests and tools never need a display, a session bus or a device.
clean-env := 'env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS KUIPERBELT_LOG=stderr'

name := 'cosmic-ext-paperchute'
appid := 'dev.kuiperbelt.Paperchute'
rootdir := ''
prefix := '/usr'
base-dir := absolute_path(clean(rootdir / prefix))
bin-src := env('CARGO_TARGET_DIR', 'target') / 'release' / name
res := 'crates/scanner/res'
bin-dst := base-dir / 'bin' / name
helper-src := env('CARGO_TARGET_DIR', 'target') / 'release' / 'scan-device'
# The program that talks to scanners, started by the app.
helper-dst := base-dir / 'libexec' / name / 'scan-device'
desktop-dst := base-dir / 'share' / 'applications' / (appid + '.desktop')
metainfo-dst := base-dir / 'share' / 'metainfo' / (appid + '.metainfo.xml')
man-dst := base-dir / 'share' / 'man' / 'man1' / (name + '.1')
icon-dst := base-dir / 'share' / 'icons' / 'hicolor' / 'scalable' / 'apps' / (appid + '.svg')

default: build-release

build-release *args:
    cargo build --release -p cosmic-ext-paperchute -p scan-device {{args}}

build-vendored: vendor (build-release '--frozen --offline')

install:
    install -Dm0755 {{bin-src}} {{bin-dst}}
    install -Dm0755 {{helper-src}} {{helper-dst}}
    install -Dm0644 {{res}}/{{appid}}.desktop {{desktop-dst}}
    install -Dm0644 {{res}}/{{appid}}.metainfo.xml {{metainfo-dst}}
    install -Dm0644 {{res}}/{{name}}.1 {{man-dst}}
    install -Dm0644 {{res}}/{{appid}}.svg {{icon-dst}}

uninstall:
    rm -f {{bin-dst}} {{helper-dst}} {{desktop-dst}} {{metainfo-dst}} {{man-dst}} {{icon-dst}}

vendor:
    #!/usr/bin/env bash
    set -euxo pipefail
    rm -rf .cargo .cargo-vendor
    mkdir -p .cargo
    cargo vendor --locked .cargo-vendor > .cargo/config.toml

# Builds the .deb via dpkg-buildpackage (runs `just install` through debian/rules)
package:
    #!/usr/bin/env bash
    set -euxo pipefail
    # A .cargo folder left here would point every later build, also in worktrees below, at the vendored copy.
    trap 'rm -rf .cargo .cargo-vendor' EXIT
    dpkg-buildpackage -us -uc -b

# Rewrites THIRD-PARTY-LICENSES.md and fails if a crate's license does not fit GPL-3.0.
third-party:
    scripts/gen-third-party.py > THIRD-PARTY-LICENSES.md

build-try:
    cargo build --release -p scan-try

test *args:
    {{clean-env}} cargo test --workspace {{args}}
    {{clean-env}} tools/sane-test.sh

check:
    cargo fmt --check
    cargo clippy --workspace --all-targets -- -D warnings

accuracy *args: build-try
    {{clean-env}} nice -n 10 target/release/scan-try accuracy {{args}}

# How often made-up sheets from a feeder are cropped right.
feeder *args: build-try
    {{clean-env}} nice -n 10 target/release/scan-try feeder {{args}}

# Sheets that turn while they are fed, against the truth.
turned *args: build-try
    {{clean-env}} nice -n 10 target/release/scan-try turned {{args}}

bench *args: build-try
    {{clean-env}} nice -n 10 target/release/scan-try bench {{args}}

ui-check shots='':
    {{clean-env}} cargo build -p cosmic-ext-paperchute --bins --example made-pages
    {{clean-env}} cargo build -p scan-device --features fake --example fake-scanner
    {{clean-env}} nice -n 10 tools/ui-check.sh {{shots}}

sheets dir='target/shots': build-try
    {{clean-env}} nice -n 10 target/release/scan-try sheets {{dir}} --dpi 150
