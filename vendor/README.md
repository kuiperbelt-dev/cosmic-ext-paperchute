# Code carried in this repository

`cosmic-ext-parts/` is a copy of code shared with other apps: menus, drawer, empty page, named widgets, the pictures of
scanners, the feedback address and, under `new-id/`, the move from the old app ID. Do not edit it here. `tools/copy-to.sh` of that repository
makes the copy, its `--check` fails when the copy differs from the source, and `SOURCE` names the commit.
License: GPL-3.0-or-later.

`cosmic-ext-devices/` is a second crate from the same place: what the app does the same way as Print Queue to find devices
and to pick the region's paper. `tools/copy-to.sh --crate cosmic-ext-devices` copies it.

`smithay-clipboard/` is the toolkit's clipboard and drag library with a small patch, so that a picture dragged from a
browser can be taken. It is kept with the parts: `tools/copy-to.sh --crate smithay-clipboard` copies it.
`smithay-clipboard/PATCH.md` says what is changed and when to drop it. License: MIT.
