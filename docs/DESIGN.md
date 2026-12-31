# Design

## A page

A `Page` holds the scan, its resolution, one `PageEdit` and the edits before it. A `PageEdit` is everything done to a
page: shape (as scanned, straightened, or four corners), quarter turns, and look (mode, brightness, contrast).
`picture` and `preview` apply it to the scan each time. The flattened page and its paper analysis are kept until the
shape or turn changes, so moving a slider only repeats the last step.

## Filler (`filler.rs`)

A driver may add rows, or columns, to make a page as large as was asked for. They are cut away before anything else is
looked for. One value from end to end is not enough, since white paper can read so too: at one end of the last row
before them the scanner's inside, or paper less white, must stop without the blur of a scanned edge. White columns
beside the dark are left, as they may be a white sheet.

It is done twice by the same rule. A scan's rows are looked at before they become a JPEG, where filler is exact and
where it also keeps the page small: a feeder asked for its whole length hands over the whole length. A page that
came as a file, or was kept with its filler, is looked at when it is cleaned, allowing for the blocks of a JPEG.

## Finding the sheet (`find.rs`)

On a copy 1100 px long, each side is searched from outside in along many lines for the first step in brightness. A
line is fitted to those steps and the corners are where the lines cross, then each side is fitted again at full size.
A side where the sheet touches the picture's edge runs like the sides that are seen. A wedge of the dark there gives its
place; without one it lies outside the picture, so that nothing is cut off.

A lid or an inside darker than 60 of 255 is told from paper for certain. A step out of it must be larger, as it has
streaks. No side with paper outside it counts beside one with the dark outside, and outside a side in the dark there
must be nothing else. So one side is enough: a sheet pushed in at the left with its start and end cut off shows no more.
A small sheet in a long dark stretch is searched for in a part of the picture. A white inside leaves only a shadow, and
the rules below hold.

The outline is used only at confidence 0.5 or more. A lower one is handed out as a suggestion (`Judged::suggested`). It is refused or marked unsure when the sides are not roughly
parallel and square, when steps lie outside it (print taken for an edge), and when a side shows only a faint dark line
with the same brightness on both sides (a shadow cannot be told from a printed frame).

The inside's own marks, thin bright strokes, are allowed for in the dark, but not in a narrow wedge, where the edge of the
sheet would pass for them.

### By the look of the inside (`inside.rs`)

When the steps give no sure outline and the picture shows a dark inside, the inside is learned from an even strip at the
left or right: its color and how much that varies. The sheet is what clearly differs from it in red, green or blue, so
colorful sheets and dark ones of another color are found. Dust, marks and small print are smoothed away. At least two
sides must be there, each alike along 85 % of its length, parallel and square, and the sheet must begin within a tenth of
the picture's width from its top, as it does in a feeder. Otherwise the answer stays what it was.

### Dark pages (`beyond.rs`)

A black page looks like the inside, and a picture on it like a sheet. So whatever way an outline was found, the dark
beyond it is searched for print: groups of pixels unlike the inside, about 10 mm across or more. With any, the page is left
as scanned. Smaller groups are dust. Narrow bands along the whole height, or near a side along all that the sheet leaves free, are marks and streaks of the inside. What
hangs together with the sheet is its own rim. A black page with a picture and no other print is cropped to the picture;
only plain black is lost.

## Sheets that turn on their way (`turned.rs`, `curve.rs`)

A feeder scans one row at a time, so a sheet that turns, slides or changes speed meanwhile gets bent sides. The outline is
searched for twice: in the scan as it is, and with the rows moved so that the bent sides are straight. The second is
used when the first is not sure, or is clearly less so. On a white lid, where edges are faint, it takes a sure first
outline and a strong bend, or no first outline at all.

Only the four corners are kept. `turned::flatten` works out the sheet's way from the scan and the corners each time:

- Both sides give the place of every row, or one side and the sheet's width. Where no even step runs along them, they
  are followed by their difference from the inside.
- Sides cannot tell a turn from a slide. The first and last edge of the sheet and rows of print can, as they must come out
  level. A sheet is taken to turn one way only; to and fro counts as sliding.
- The outline is laid flat as any other when the sides are straight, do not end at the corners (corners moved by
  hand), when nothing but a slight bend speaks for a turn, or when the print would get less sharp.

A change of speed alone leaves the sides straight and is not undone.

## Straightening without edges (`skew.rs`)

Ink pixels are projected at angles up to 45 degrees. The angle where they fall into the sharpest rows (or columns) wins,
which gives the turn to the nearest quarter; orientation settles the rest. Up to 15 degrees the sharpest angle is enough.
A wider one must show in rows and square to them, and be 3 times sharper than any near upright. A single stroke is not
evidence. Otherwise the page is left as it is. With the dark around the sheet and no outline, no angle is looked for: the
slant of the sheet's rim would be taken for print.

## Upright (`ocr.rs`)

Tesseract's orientation of the cropped page, or of the middle of a long one, used from confidence 2.0. Uncropped, a dark
inside and filler leave it too little to go by. Without tesseract, or below that, the page is not turned.
Tesseract runs as its own program, niced, one thread, with a time limit.

A page that does not say (posters and flyers mostly) is shown as it lies and then read again, one page at a time: made
1700 long, in all four directions (`--psm 11`). Counted are words of three letters or more at a confidence above 70.
It is turned to a direction with at least 5 of them and 3 times as many as the next, and otherwise left. The turn is a
step, so Undo takes it back. A page turned by hand, a saved document and a file being written are left alone.

A page without any word, from the feeder, follows the rest of its scan: of the same side, two or more pages that told
must all agree, and lie the same way round as it does.

## Common sizes (`sizing.rs`, the table in `scan-paper`)

A sheet that was cropped to its found edges, and is nearly Letter, Legal, Half Letter, Executive, A4, A5, A6, B5, a
4x6, 5x7 or 8x10 photo or a card, either way round, is made exactly that size. Each side may be 1.2 % off, at most
2.5 mm, and at most 1.5 mm where the size's side is under 160 mm; the nearest wins. No two sizes overlap within
that. A wider allowance takes a 127 x 175 mm sheet for a 5x7 photo.

A scanner known to measure wrong (`BROTHER.md`) has a scale range for each direction. There both sides must fall in
a size's range, only one size may, and the picture is resampled to it.

The Epson ES-50 makes a sheet about 3 % short: an A4 sheet, checked with a tape measure, came out 210 x 287 and
210 x 289 mm. It has such a range too, also for a sheet whose sides do not show. A sheet that fits none of its ranges is
measured as from any other scanner. Other small Epsons may do the same; none has been measured.

Otherwise the picture is never stretched. What is too much comes off both sides evenly, unless something is printed there:
then the page keeps its own size. What is missing is filled with the paper's color beside each edge.

A sheet may lie against one side of the scan, or fill it, where an edge cannot be seen; it is sized like any other.
Corners set by hand that trim at most 3 % off the width or length found keep the sheet's size; set farther in, they cut a
part out, which keeps its own. A picture whose resolution is a guess (a file that states none, or a camera's 72) is never
resized. The PDF page of a picture with exactly a size's
pixels has exactly that size in points.

A feeder with a dark inside leaves a dark rim, up to 1 mm on the ES-50, where a side of the sheet is too near the
picture's edge to be found. The outline of a fed sheet is moved in past it, 3 mm at most (`rim.rs`).

## Looks (`look.rs`)

The paper's color is measured in cells and filled in under pictures. Pictures are found from clearly dark cells and
spread to what touches them. The light falling on the glass is taken as a plane fitted to the paper, so that a dim
side is not taken for a picture.

- **Color**: the scan.
- **Clean**: every pixel divided by the paper's color, nearly white made white, grays darkened; strong colors and
  pictures keep their tones.
- **Gray**: the brightness of what Clean makes: paper white, light evened out, nothing showing through.
- **Black and white**: a threshold half way between paper and the darkest print nearby, never above 0.80 of paper.
  Pictures become a dot pattern.

## Files

PDF pages have the real size from the resolution. Color and gray are JPEG, black and white is CCITT Group 4 (no good
JBIG2 encoder exists in Rust). Recognized words lie unseen over the picture in a font written by `glyphless.rs`; they
are read from the page in plain gray. Where that leaves print unread, Tesseract also reads a black and white rendering
without dot patterns, and the better reading is kept.

Pages are read while the app is idle (`engine/text.rs`): one at a time on one thread at low priority, not while pages
are scanned, cleaned or saved, and stopped when the page changes. The words are kept beside the scan in the data folder
and read again only when crop, turn, picture or reader change. Saving uses them. A reader that sends pages off the
computer is only given pages that are being saved.

Tesseract reads the desktop's languages that are installed, and English. Other installed ones are turned on in Scan
settings (`prefs.rs`); the app installs none. "Text only" saves the words as one text file, an empty line between
paragraphs.

## Scanning

SANE is the road to scanners: its drivers for USB scanners, `sane-airscan` for network ones. Brother's network
feeder scanners are the exception: the helper speaks to them directly (`BROTHER.md`), lists them in place of what
`airscan` finds at the same address, and goes through `airscan` when they do not answer. libsane is loaded by
`scan-device`, a program of its own, so that a driver that crashes or hangs never takes the window along. The
app talks to it in frames over its input and output (`scan-device/src/proto.rs`), checks every length before it
allocates, and kills it when it does not answer. Without libsane the app starts and says so.

Asking every backend takes many seconds, so a search asks the usual ones each in a helper of its own, all at
once, and hands out what each finds as it answers (`engine/search.rs`, `scan-device/src/search.rs`). All backends
together ask every device on the network, so they are searched only at the start when the usual ones found
nothing, and with Search again. The scanner used last is opened right away, before it is found. A scanner found
more than once is shown once, matched by address, else by maker and model, from `airscan` first.

The scanner the person picked, scanned from or changed a setting of stays the choice. While searches miss it, it
is listed as not connected and no other is taken. One on the network is asked at its address before that is said, and
again with Search again: a scanner that sleeps may not announce itself. `airscan` numbers its scanners afresh in each program and can
open another scanner for a name it does not list, so its scanners are never opened by the kept name: the helper
lists them, finds the one by its own name and address (`search::open_listed`) and opens the name it has now. One
that answers late is looked for over 10 seconds, with Cancel in the window; one at a new address is taken after 3,
when only one has its name.

A scan stops the search: helpers that only ask the network are killed, one that may be talking to a USB scanner is
left to finish, and the scan from such a scanner waits for it. A driver that may not open a USB scanner lists
nothing, so when nothing is found `/sys` and udev are asked whether one is plugged in that cannot be written to.

USB scanners plugged in and pulled out are followed (`scan-device/src/hotplug.rs`): udev's news over netlink says
when to read `/sys` again, or a look every 2 seconds where that socket cannot be had. A scanner is what libsane's
rules list, or a printer-like or vendor's-own device of a known maker. One that came is searched for, among the
usual USB backends, half a second later; the card of one that went says Not connected and keeps its place. While
the list of scanners is open, one has to be chosen, or the chosen one is away, the network backends are asked again every 10 seconds.
Nothing is looked for by time while the window is out of use, and nothing at all while a scan runs.

A listed scanner that no driver lists, though every backend was asked, is reset once by the helper
(`USBDEVFS_RESET`, no root), never one that another program has open or whose interfaces are taken, and not again
until it has answered or been pulled out. If it stays silent its card says Not responding (`engine/usb.rs`). Where
a driver's name does not say which USB device it means, none is taken for silent. Tests use a made-up `/sys`
(`SCANNER_USB` in window checks) and reset through `usb::Port`.

What a scanner offers is read for each source, since a feeder may reach less far and less finely than the glass.
Where a driver has no black and white, gray is scanned and shown with the app's black and white look.

Automatic asks for the whole area, at most 20,000 rows, and leaves the rest to the crop. It is the first choice for a
feeder, where a sheet longer than asked for loses its end; the glass starts with Letter or A4. A driver fills the rows
after the sheet with one value, which are cut off (`filler.rs`), so the length of a white sheet is known even where its
sides do not show. A Letter, A4 or Legal length makes it that size (`sizing::fit_length`). Paper kept for such a scanner before there was
Automatic counts as not chosen (`Prefs::automatic`).

Pages cross as 8 bit gray or color, or 1 bit black and white. Each is written to disk as it comes, made a JPEG (PNG
for black and white) when whole, kept like an added picture and then cleaned. A jam or Cancel drops only the page
under way. A scanner with a feeder and no glass may take one sheet at a time, and no option says so: unless it is on
the network or is known to take a stack (`prefs::waits_for_sheets`), when a pass through it gave a single sheet, it
is tried once a second until the next sheet is in or Done is pressed. A stack of two or more that runs out ends the
scan. Done ends the wait in the window at once. The try under way is called off unless the driver has already taken
a sheet, which the helper decides (`sheet.rs`); that sheet is read to its end and the window says so.

With a glass and a feeder, and no source chosen by the person, a scan asks the feeder, and reads the glass when the
feeder's first try answers that there is no paper (`ScanJob::otherwise`). `sane-airscan` answers so whether or not
the scanner reports what its feeder holds. One that slept may say so with paper in it, so the first scan in three
minutes asks the feeder once more, four seconds later. From starts with "Automatic",
which is that state; a source picked in From or by the Both sides switch is kept, and an empty feeder then says so.
A photo goes on the glass unless a feeder is picked.

Cancel is passed to the driver (`sane_cancel`) at once, from the thread that listens, since some drivers block for
a whole page in one call. The helper is killed only for silence: 180 seconds before a page's first rows, 90 between
them.

Resolutions above 600 dpi are not offered: such a page is longer than is taken in.

## Threads

`threads::run` uses half the cores, at most 8, at lower priority.

## The window

`crates/scanner`. The UI thread holds the pages (`doc.rs`): what was found on each, what the person chose, and the
steps that can be taken back. It holds no full scan. Everything slow runs elsewhere (`engine.rs`): one thread opens
files, three clean pages at low priority, one renders what is on screen, one writes the list of unsaved pages and one
saves.

- Pictures on screen are rendered from small flattened copies (proofs), so a change of look does not read the scan
  again. The large view holds a few larger proofs, the zoomed view one with every pixel. The large pictures of the
  pages beside the one on screen, are read ahead.
- A PDF given as input is rendered page by page with `pdftoppm` inside bubblewrap (`sandbox.rs`).
- Unsaved pages and their scans are kept in the app's data folder (`store.rs`), up to 500 pages and 2 GiB, and only
  while 1 GiB stays free. Scans of deleted pages are removed when the window closes. After a scan has found the space
  full, saving or starting over also frees it, at the next scan or added file, and the steps back end there.
- A saved file is written beside its place and moved there when whole (`output.rs`). A file already there is replaced
  only when the person says so.

The page on screen is large; the side bar holds the scanner, Document or Photo, Scan and the pages, and in a window
under 760 wide all of it lies under the page. One click picks the page on screen; Ctrl, Shift and the check mark pick
several; with the keys, Shift and the arrows pick a run, Ctrl and the arrows move without changing it and Space picks a
page or takes it out. While a sheet comes in it is what is shown, and no command reaches a page that is not; a page
picked meanwhile stays until the arriving one is pressed. The context drawer holds the page's looks, the scan settings and the scanners to choose from. Cropping is on
the page itself, by its corners and sides.

Document scans color at 300 dpi and cleans the page; Photo scans color at the finest resolution up to 600 dpi and
leaves it as it is. A change to either is kept for that scanner and that kind.

The picture of a scanner comes from what it says of itself (`kind.rs`): the sources it offers, what it announces over
mDNS (asked of Avahi over D-Bus, beside the search and never holding it up) and, on USB, `bmAttributes` and the
interfaces in `/sys`. A printer that scans is an all-in-one. A feeder without glass is a portable one when it runs
from the USB cable, and a desktop one when it has its own power or is on the network. Where nothing tells, what a scan
showed decides. No list of models is kept.

A page is marked for a look at its edges only when something besides the paper is left in it (`engine/surround.rs`):
a dark strip along a side, or an unsure outline whose surround differs from it.

The big button says what a press does: Scan, or Next page once there are pages, then Cancel, or Done while a next
sheet is waited for. Try again stands only where the scanner is asked again and no page is taken. A second press
within half a second does nothing, since the button says something else by then. The card and the list of scanners
say the chosen scanner's state in the same words.

Discard (above the pages, in File, Ctrl+N; only while the document is not saved) takes out all pages and the typed name at once, with Undo, and gives up
a scan under way: nothing it still sends is taken.

Swap front and back (Edit) lets the two sides of each sheet read on both change places, for sheets fed with the wrong
side first. A whole stack fed turned over comes out last page first, which Reverse page order puts right.

Scan again takes one sheet and puts it where the page is, as one step, when the scan has ended; a scan canceled or
failed leaves the page. A page from the glass is read from the glass. Another is read from the feeder, which is waited
for: the glass is not looked at instead. Both sides are read where the page came from a sheet read on both, and each
new side takes the place of the old one that is still there.

The name, the format and folder, and Save stand at the bottom of the side bar, and in one line under the page where the
side bar is put away or the window is narrow. Once the document as it stands is saved, that place shows the file, with
Open and Show in Files, which picks the file out in the file manager. Save writes without asking, under that name and in the folder last used, and adds a number to a
name that is taken. There is no saving while a sheet goes through or a page is being cleaned. While a next sheet is waited for,
Save ends the wait as Done does and then writes. After a save, New scan takes the saved pages out as soon as
it is pressed, and so does the first page that is added; both start a new document, with Undo; pages changed since, or never saved, stay.
