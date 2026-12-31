# Text readers

Paperchute reads the words on a page with Tesseract. Other readers can be added. A
reader is a program of its own: it is started once for each page, is told where the
picture is, and writes the words it found.

## Where they go

| Folder | For | Used |
|---|---|---|
| `/usr/share/cosmic-ext-paperchute/readers/` | packages | at once, unless it sends pages away |
| `~/.local/share/cosmic-ext-paperchute/readers/` | one person | after that person turned it on |

Each reader is a manifest, `NAME.json`, with whatever it needs beside it. `NAME` is how
the reader is known. A reader cannot take the name `tesseract`, and one in the person's
folder cannot take the name of one in the system's. Turning a reader on holds for its
manifest as it is: after a change to the manifest it has to be turned on again.

## The manifest

```json
{
  "protocol": 1,
  "name": "Example",
  "version": "1",
  "license": "GPL-3.0-only",
  "languages": ["eng"],
  "command": ["example/read.py"],
  "sends_pages": false
}
```

| Field | |
|---|---|
| `protocol` | 1 |
| `name` | what the person sees, up to 60 characters |
| `version` | the reader's own |
| `license` | an SPDX identifier where there is one |
| `languages` | Tesseract's names, such as `eng` or `deu` |
| `command` | the program and its arguments; a relative path starts at the manifest's folder, a bare name is looked up on the `PATH` |
| `sends_pages` | `true` when a page, or anything read from it, leaves the computer. It must be given |
| `orientation` | optional: the answer says which way up the page is |
| `handwriting` | optional: it reads handwriting |

## The request

One JSON object on standard input:

```json
{"version": 1, "picture": "/tmp/.tmpA1b2/page.png", "dpi": 300, "languages": ["eng"]}
```

The picture is a gray PNG of the page, cropped and straightened but not cleaned up, upright
as far as is known. It is gone when the
program ends.

## The answer

One JSON object on standard output, and exit code 0:

```json
{"version": 1, "orientation": 0, "words": [
  {"left": 120, "top": 88, "width": 210, "height": 34,
   "text": "Orchard", "line": 0, "confidence": 0.97}
]}
```

- Boxes are in pixels of the picture and start inside it.
- Words with the same `line` are on the same line. Give words in reading order.
- `confidence` is from 0 to 1.
- `orientation` is optional: the quarter turns clockwise (0 to 3) that set the page upright.
- A word holds no control characters and is at most 500 bytes.

An answer that does not fit this is refused as a whole.

## Limits

- 120 seconds for a page.
- 1.5 GB of memory for each of its processes. Asking for more fails.
- It is stopped at once, with all it started, when the person cancels.
- 8 MB of output. Standard error is thrown away.
- It runs at low priority (nice 10). Use few threads.
- Where bubblewrap (`bwrap`) is installed, the reader sees `/usr`, `/opt`, its manifest's
  folder, the page's folder and an empty `/tmp`, which is also its `HOME`. It has no network
  unless `sends_pages` is true. Links that lead out of these folders do not work.
- Without bubblewrap the reader runs as any program of the person's, and nothing keeps
  it off the network.

If the chosen reader fails, Tesseract reads the page and the rest of the document, and
Paperchute says so.

## PP-OCRv6

`tools/reader-pp/build.sh DOWNLOADS OUT` builds the package
`cosmic-ext-paperchute-reader-pp`: the PP-OCRv6 small models (Apache-2.0) on ONNX Runtime
(MIT). It fetches nothing; the script says which files `DOWNLOADS` must hold and checks
them. Installing it adds the reader to Scan settings. Standard (Tesseract) stays chosen until the
person picks it. It takes 64 MB installed and about 500 MB of memory while reading.

## Try one

`readers-example/` holds a small reader in Python that asks Tesseract:

```sh
mkdir -p ~/.local/share/cosmic-ext-paperchute/readers
cp -r docs/readers-example/. ~/.local/share/cosmic-ext-paperchute/readers/
```
