<img src="https://raw.githubusercontent.com/kuiperbelt-dev/cosmic-ext-paperchute/main/crates/scanner/res/dev.kuiperbelt.Paperchute.svg" alt="" width="96" align="right">

# Paperchute

A document scanner for the COSMIC desktop. It scans from USB and network scanners, or opens pictures and PDF files, straightens and crops the pages, and saves them as a searchable PDF.

[Manual](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/docs/MANUAL.md) · [kuiperbelt.dev/paperchute](https://kuiperbelt.dev/paperchute/) · [What's new](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/CHANGELOG.md)

![The window with a scanned document of several pages and the Save button](https://raw.githubusercontent.com/kuiperbelt-dev/cosmic-ext-paperchute/main/docs/images/pages.png)

It scans from the glass, the feeder or both sides. With a scanner that takes one sheet at a time, put them in one after another and click **Done**. Pages are straightened, cropped and turned the right way up, and blank ones are left out. You can reorder, turn, crop and delete them, with **Undo**, and swap front and back if sheets went in the wrong way around.

You can select and copy the words on a page, or search all pages. **Save** makes a searchable PDF, a PDF, pictures or text only, and suggests a file name from the date and title on the first page.

Pictures can be dragged in from a web browser, and picture and PDF files from the file manager. Pages can be dragged from the list into another app, to give it a copy.

## Install

For Pop!_OS, Ubuntu 24.04 or newer, Debian 13, and Fedora 44 and 45, on 64-bit Intel and AMD processors.

On Pop!_OS, Ubuntu and Debian, add my package source once, and you get updates with the rest of your system:

```sh
wget https://apt.kuiperbelt.dev/kuiperbelt-archive.deb
sudo apt install ./kuiperbelt-archive.deb
sudo apt update
sudo apt install cosmic-ext-paperchute
```

After that all my apps are in COSMIC Store too.

On Fedora:

```sh
sudo curl -Lo /etc/yum.repos.d/kuiperbelt.repo \
  https://dnf.kuiperbelt.dev/kuiperbelt.repo
sudo dnf install cosmic-ext-paperchute
```

To install without the package source, download the `.deb` from the [releases page](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/releases), open a terminal in that folder and run `sudo apt install ./cosmic-ext-paperchute_*_amd64.deb`. The Fedora `.rpm` is on the same page.

## First steps

Turn your scanner on, start Paperchute and choose the scanner. Put the pages in and click **Scan**. When the pages look right, click **Save**.

| Key | Does |
|---|---|
| Ctrl+Enter | Scan |
| Ctrl+O | Add pictures or PDF files |
| Ctrl+S | Save |
| Ctrl+F | Search the pages |
| Delete | Delete the page |
| Ctrl+K | Crop |
| Ctrl+Z | Undo |

**View > Keyboard shortcuts** lists the rest.

## Scanners

Scanners are reached through SANE: USB scanners with its drivers, network scanners (eSCL, WSD) with `sane-airscan`. The package brings both. Brother network feeder scanners work without Brother's driver ([how](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/docs/BROTHER.md)). Where the Avahi service (`avahi-daemon`) runs, Paperchute can tell a network printer with a scanner from a scanner, and find those Brother scanners.

Words are read with Tesseract, in English and in the language of your desktop where its language package is installed, such as `tesseract-ocr-deu`. Other installed languages can be turned on in **Scan settings**. Other text readers can be added ([how](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/docs/READERS.md)).

## Known limits

- It has been tried with scanners from Epson and Brother only.
- With a Brother feeder scanner spoken to directly, a paper jam or an open cover shows as a general error.
- English only.

## Privacy and files

Paperchute doesn't collect anything. It looks for scanners on your computer and your network, and reads the words on your computer. A text reader you add can send pages away; it is off until you turn it on.

| Where | What |
|---|---|
| `~/.local/share/cosmic-ext-paperchute/` | Unsaved pages and the words read on them, not encrypted, and your choices for scanning and saving |
| The folder you choose | The files you save |
| The system log | Problems, without names or contents of your pages |

## Build it yourself

You need a current stable [Rust](https://rustup.rs) and these packages:

```sh
sudo apt install build-essential just pkg-config libxkbcommon-dev libwayland-dev
git clone https://github.com/kuiperbelt-dev/cosmic-ext-paperchute
cd cosmic-ext-paperchute
just build-release
sudo just install
```

A program installed with `just install` also needs `bubblewrap`, `libsane1`, `sane-airscan`, `poppler-utils`, `tesseract-ocr`, `tesseract-ocr-eng` and `tesseract-ocr-osd` to run.

## Feedback and contributing

My apps don't phone home, so I only know what you tell me. What broke, what's missing, what gets on your nerves? [Send feedback](https://kuiperbelt.dev/feedback/) or open an [issue](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/issues). Tell me if you like something, too.

If you like to tinker, it's all here. Take Paperchute apart, build your own version, send me a pull request.

## License

[GPL-3.0-only](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/LICENSE). [THIRD-PARTY-LICENSES.md](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/THIRD-PARTY-LICENSES.md) lists everything built into it.

COSMIC is a trademark of System76, Inc. Paperchute is an independent project and is not affiliated with or endorsed by System76.

This project was written with substantial help from AI coding tools, and reviewed and tested by a human.
