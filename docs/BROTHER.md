# Brother network scanners

Some Brother network scanners can be spoken to without Brother's driver. This is what the app does, worked out from
the traffic of an ADS-2800W. The code is in `crates/scan-device/src/brother/`.

## Finding one

It announces itself over mDNS as `_scanner._tcp` on port 54921, with TXT records such as `mfg=Brother`,
`mdl=ADS-2800W`, `feeder=T` and `flatbed=F`. The app speaks directly to a Brother that has a feeder and no flatbed.
Others are left to `sane-airscan`, and so is one that does not answer on the port.

## The connection

Plain TCP. On connecting the scanner sends `+OK 200\r\n`. Another number means it is busy or refuses.

A request is `ESC`, a letter, `\n`, lines of `KEY=value\n`, and the byte `0x80`.

| Request | Keys | Answer |
|---------|------|--------|
| `I`, what it offers | `R=300,300`, `M=CGRAY` | `0x00`, length (u16, low byte first), text |
| `X`, start a scan | see below | blocks |
| `ESC R`, stop | none, nothing else follows | none |

The text of the answer to `I` is like `300,300,1,215,2539,0,0,` and a zero byte: resolution across and down, an
unknown number, width in millimeters, width in pixels, two unknown numbers.

Keys of `X`:

- `R=300,300`: resolution. 100, 200, 300 and 600 are offered.
- `M=CGRAY`: color. Gray and black and white modes are not known.
- `C=JPEG`, `J=MID`, `B=50`, `N=50`: format, compression, brightness, contrast.
- `A=left,top,right,bottom`: the area in pixels. A right of 2539 gives rows of 2544 pixels.
- `D=DUP` for both sides, `D=SIN` for one.
- `S=NORMAL_SCAN`, `P=0`, `E=1`.

## What comes after `X`

With nothing in the feeder, one byte `0xC2`. Otherwise blocks, then one byte `0x80` at the end.

| First byte | Then |
|------------|------|
| `0x64`, part of a page | header length (u16), header, data length (u16), data |
| `0x82`, a page is complete | header length (u16), header |

The header is 7 bytes. The first is the page. Pages are numbered on through the stack: 1 and 2 are the first sheet,
3 and 4 the second, odd for a front and even for a back. Blocks of a sheet's two sides come mixed, and either side can
be complete first: a stack of three sheets completed its pages in the order 2, 1, 4, 3, 5, 6. A back is held until its
front is handed over. The app takes a page's place from its number, counting on when the byte wraps. There is one `0x80`, at the end of the stack, and nothing between sheets.

Three sheets, both sides, took 19.7 s at 300 dpi. A page can be 3.3 MB.

Each page's data is one baseline JPEG. Its header states the height asked for, and the data stops where the paper
ended. The page is as high as the whole rows of blocks that came: an A4 sheet gives 3,300 to 3,460 of the
4,200 rows asked for.

## How it measures

Seen on an ADS-2800W at 300 dpi:

- Across it is true: an A4 sheet is 2469 to 2485 pixels wide, 0.996 to 1.002 of 2480.
- Along the way of the sheet it is short, by a different amount for each sheet: 3312 to 3455 pixels of 3508,
  0.944 to 0.985.
- The app takes a measured sheet for a common size within 0.985 to 1.005 across and 0.94 to 1.0 along, and
  resamples it to that size. The width tells A4 from Letter. No two sizes can be one measured sheet within
  these.
- Fronts have a black strip over columns 0 to about 191, in every row, over the paper, which begins near column
  36. Brother's own driver gives it too. Backs have none.
- The front's surround is blue, the back's gray. The two sides lie mirrored: a front edge at x is the back's at
  width minus x, within a few pixels.

The strip is left out before the sheet is looked for (`scan-core/src/strip.rs`). The edges are found where the
surround's color ends (`scan-core/src/known.rs`); a side with no surround is where the picture ends.
A Letter sheet is as wide as the scan and shows the surround only below it. Without any the general finder is used. A front takes the size from its back, is
placed by the edges it shows, and the part under the strip is painted as paper.

The blue cast of a front is taken off by a power for each channel that brings the color around it to the color
around the back (`scan-core/src/tint.rs`). The powers are kept for scans of one side. The file of the scan stays as
it came.

## Not known

The bytes for a jam, an open cover or a busy scanner, the gray and black and white modes, the numbering when one
side is scanned, and the rest of the header.
An unknown byte ends the scan with a general error and is logged. Pages already handed over are kept. With both
sides, a back that waits for an unfinished front is not.

## Trying a scanner

```sh
KUIPERBELT_LOG=stderr scan-try brother HOST --out pages
```

The trace shows the headers of the blocks and any unknown byte, and nothing of the pages.
