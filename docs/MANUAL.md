# Paperchute manual

A document scanner: pages from a scanner, pictures or PDF files become a searchable PDF.

## The window

![A scanned document of several pages](images/pages.png)

- The page you are looking at is large.
- Beside it are the scanner, **Document** or **Photo**, the scan button and the pages.
- At the bottom there: the file name, the format and folder, and **Save**.
- In a narrow window all of that lies under the page.
- The page's size stands beside its number: Letter, A4, or its measures.

## Scanners

![Choosing a scanner](images/scanners.png)

- USB and network scanners appear by themselves. Turn the scanner on, and have it on USB or the same network.
- With several, pick one. Paperchute keeps to it while it is switched off.
- **View > Scanners…** lists them, with **Search again**.
- **Connecting…**: a network scanner is waking up. **Not connected**: it is off or unplugged.
- **Not responding**: it was found but does not answer.
- Brother network feeder scanners work without Brother's driver. Finding them needs the Avahi service (`avahi-daemon`).

## Scanning

![The scanner, ready to scan](images/scan.png)

- **Document** cleans up pages. **Photo** leaves them as they come, at a finer resolution.
- **Scan** reads the feeder if there is paper in it, else the glass. Once there are pages the button says **Next page**.
- A scanner that takes one sheet at a time waits for the next. **Done** ends the wait.
- **Cancel** stops the scan. Pages already in stay.
- After a paper jam, the pages before it stay.
- A page is seen being cleaned: edges found, turned level, words read. **Show cleaning steps** in Scan settings turns this off.
- **View > Scan settings…** has size, resolution, color and where to scan from.

## Adding pictures and PDF files

- **File > Add pictures or PDF…**, or drop files on the window ([Dragging things in](#dragging-things-in)).
- JPEG, PNG, TIFF, WebP and PDF. Of a TIFF with several pages only the first is added.

## Dragging things in

Drop it anywhere on the window to add it as pages. The place that takes the drop is marked while you drag.

| From | What you get |
|---|---|
| A web page in Brave | The picture as the page shows it |
| A web page in Firefox | The picture, encoded again by Firefox |
| Your file manager | The picture or PDF files |

- Chrome, Chromium and Edge work like Brave inside, so they should do the same. They have not been tried.
- A website may show a smaller copy than the original. For the full size, download the picture and drag in the file.
- Paperchute takes a copy and fetches nothing: a link is not added.
- The file name field takes text only. Let go of a picture elsewhere.

## Dragging pages out

Drag a page from the list out of the window and drop it on another app to give it a copy. Drag one of several picked pages to take them all.

- Hold until the page appears on the pointer, then let go. Many pages take a moment.
- When you save as PDF, you get one PDF with those pages. A single page also comes as a picture.
- Otherwise you get a picture of each page, JPEG or PNG as set for saving. With **Text only**, JPEG.
- The files carry the document's name, and the page number when there are several pages.

## Pages

![A page's choices](images/page.png)

- Pages are straightened, cropped and turned the right way up. Blank ones are left out; **View > Show blank pages** shows them.
- Looks: **Original**, **Clean**, **Grayscale**, **Black and white**, for one page or all.
- **Look** above the page also has the automatic steps, **Use original** and **Leave out**. Black and white has a
  **Strength** slider.
- Ctrl+click or Shift+click picks several pages, Ctrl+A all of them. Turn, delete, drag and **Look** then act on
  all picked.
- Ctrl+plus and Ctrl+minus zoom the page, Ctrl+0 fits it to the window.
- Drag pages in the list to change their order.
- **Swap sides**, above the pages, exchanges front and back of sheets read on both sides.
- **Edit > Reverse page order** is for a stack that went in turned over.
- Turn, delete or scan a page again from its right-click menu. **Undo** takes it back.
- A page marked **Check the crop** has edges that were not certain.

### Cropping

![Cropping a page by its corners](images/crop.png)

- **Edit > Crop**, then drag the corners and sides.
- **Reset** and **Use suggested corners** start over.

## Words

- Drag over words on a page to mark them, then Ctrl+C. With nothing marked, Ctrl+C copies the page's text.
- Ctrl+Shift+C copies the text of the whole document.
- Ctrl+F searches all pages.
- Words are read in English and in your desktop's language, where Tesseract has it.
- **Also read** in Scan settings turns on other installed languages.
- [Other text readers](https://github.com/kuiperbelt-dev/cosmic-ext-paperchute/blob/main/docs/READERS.md) can be added.

## Saving

![The choices for saving](images/save.png)

- **Save**, under the pages, writes the file with the name and folder shown. It never replaces a file.
- The name is suggested from the date and title on the first page. A name you type stays.
- **PDF in Documents**, under the name, chooses the type, folder and quality.
- The types are PDF with searchable text, PDF, pictures and text only.
- After saving, **Open** and **Show in Files** stand where Save was.
- The next scan then starts a new document. **Undo** brings the saved pages back.
- **Discard** (Ctrl+N) throws an unsaved document away, with **Undo**.

Unsaved pages come back after you close the window.

## Keys

| Key | Does |
|---|---|
| Ctrl+Enter | Scan |
| Ctrl+O | Add pictures or PDF files |
| Ctrl+S | Save |
| Ctrl+Shift+S | Save as |
| Ctrl+F | Search the pages |
| Ctrl+R | Turn right |
| Alt+Left, Alt+Right | Move the page |
| Delete | Delete the page |
| Ctrl+K | Crop |
| Ctrl+Z | Undo |

**View > Keyboard shortcuts** lists the rest.

## When something is wrong

- **No scanner found**: turn it on, check the cable or network, then **Search again**.
- **This account may not use the scanner**: unplug it, plug it in again and try again.
- A scan that breaks off says so above the page, with how many pages came.
- Problems are written to the system log, without names or contents of your pages.
