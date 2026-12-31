# Browsing, Culling & Search

Eridani is designed to stay fast even with large RAW archives — using virtualized scrolling, SIMD WebP thumbnails, keyboard-first `.xmp` culling, live histograms, full-resolution loupe zoom, and cached offline proxies.

## Browsing Albums: Grid & Folders Views

On the **Albums** view, switch between:

- **Grid view** — all albums in the selected root/year, with intermediate folder breadcrumbs on each card, sync status badges, custom album covers (saved portably in `<archive>/.eridani/album-covers.json`), and an **`N exp`** chip when an album contains attached exports.
- **Folders view** — interactive folder-tree drill-down with clickable breadcrumbs, showing folder cards summarizing album count, shot count, total size, pending changes, and conflicts.

Search filters match album titles, dates, **and** intermediate folder names (such as a client or project folder).

![Eridani Photo Archive Overview](../screenshots/albums.png)

## Photo Grid, Organization & Batch Actions

Inside any album:

- **Sorting & Density:** Sort by *Capture Date*, *Filename*, *Rating*, or *File Size* (ascending/descending, persisted in `localStorage`), and adjust thumbnail size continuously (`140`–`380px`) with the density slider.
- **Multi-Dimensional Filtering:** Combine media tabs (`All`, `Edited`, `Exports`, `Picks`, `RAW`, `Video`) with secondary filters for **Flag**, **Star Rating**, and **Color Label** (`Red`, `Yellow`, `Green`, `Blue`, `Purple`), plus a one-click **Clear** reset.
- **Keyboard Grid Culling:** Move focus with arrow keys, open in Lightbox with <kbd>Enter</kbd>/<kbd>Space</kbd>, rate (<kbd>1</kbd>–<kbd>5</kbd>, <kbd>0</kbd> clear), label (<kbd>6</kbd>–<kbd>9</kbd>), flag (<kbd>P</kbd>/<kbd>X</kbd>), compare (<kbd>C</kbd>), undo (<kbd>⌘Z</kbd>/<kbd>Ctrl+Z</kbd>), or send to trash (<kbd>Delete</kbd>/<kbd>Backspace</kbd>).
- **Album Organization:** Click the **pencil** icon next to a local album title to rename its folder cleanly on disk (updating covers, collections, sync baselines, and publish rules automatically).
- **Safe Non-Destructive Trash:** Click **Purge Rejected (N)** or **Move to Trash** in the batch bar (with inline confirmation) to move grouped RAW/JPEG/sidecar/export files safely into `<archive>/.eridani/trash/<batch>/`.
- **Multi-Select Batch Bar:** Hold <kbd>⌘</kbd>/<kbd>Ctrl</kbd> or <kbd>Shift</kbd> while clicking (or toggle **Select**) to:
  - Apply batch ratings, flags, color labels, titles, captions, or keyword edits.
  - Click **Move to…** to split or merge selected shots into another existing or brand-new album folder.
  - Click **+ Collection…** to add shots to a portable [Collection](/workflows/collections-and-export).
  - Click **Export…** to run [Quick Export](/workflows/collections-and-export) with resize, quality, and GPS/EXIF privacy presets.
  - Click **Compare (2)** to open side-by-side comparison directly on the selected pair.
- **Video Playback:** Companion and standalone videos play directly via HTTP `Range` streaming.

## Lightbox Culling, Histogram, Filmstrip & 1:1 HD Loupe

Click any shot to open the darkroom **Lightbox**:

![Eridani Lightbox with grouped RAW + JPEG + sidecars, histogram, filmstrip, and inspector](../screenshots/lightbox.png)

- **Fast `.xmp` culling & Sidecar Sync:** Rate with <kbd>1</kbd>–<kbd>5</kbd> (<kbd>0</kbd> to clear), assign color labels with <kbd>6</kbd>–<kbd>9</kbd>, Pick with <kbd>P</kbd>, and Reject with <kbd>X</kbd>. Press <kbd>A</kbd> to toggle **Auto-Advance**, <kbd>⌘Z</kbd>/<kbd>Ctrl+Z</kbd> to undo, and <kbd>Delete</kbd>/<kbd>Backspace</kbd> for a 2-step **Move to Trash** confirmation. Read-only **embedded XMP** metadata (JPEG APP1, PNG iTXt, WebP, CR3 UUID) is displayed when no sidecar exists and seeds a `.xmp` file on first edit. Choose **Standard XMP**, **Dual Sync** (updates metadata in `.rrdata` while preserving adjustments/masks/crop/history), or **RapidRAW Native** in **Settings**.
- **Native RAW Previews & Modern Formats:** Direct fast-path preview extraction for Fujifilm `.RAF` headers and Canon `.CR3` ISO-BMFF `PRVW`/`THMB` + `CMT1`/`CMT2`/`CMT3` boxes, alongside expanded format recognition (`.nrw`, `.3fr`, `.x3f`, `.heif`, `.hif`, `.avif`) and speculative `±3` neighbor preloading.
- **Full-Resolution 1:1 HD Loupe:** Press <kbd>Z</kbd>, double-click, or scroll to zoom smoothly (`1×`–`6×`) toward your cursor. When zoomed past `1.05×`, Eridani seamlessly loads the full-resolution image (`?variant=full`) with an **`ETag`** cache and displays a **`1:1 HD`** indicator pill. Press <kbd>R</kbd> to reset.
- **Focus Peaking & AF / Face / Eye Overlay:** Press <kbd>Shift+F</kbd> for a WebGL2 Sobel edge-energy **Focus Peaking** overlay (configurable color: red/green/cyan/amber and sensitivity: low/med/high, persisted in `localStorage`, with Canvas2D fallback). Press <kbd>Shift+A</kbd> to display camera MakerNote AF points (Sony, Fujifilm, Nikon, Canon including CR3 `CMT3`, Panasonic, Olympus/OM), EXIF `SubjectArea`, or XMP `mwg-rs:Regions` face/eye boxes rotated to match EXIF orientation.
- **Fullscreen Slideshow:** Press <kbd>Shift+S</kbd> to launch a distraction-free crossfade slideshow with auto-hiding HUD (<kbd>Space</kbd> to pause/resume, `2s`/`3s`/`5s`/`10s` interval, Loop toggle, <kbd>Esc</kbd> to exit).
- **Live RGB + Luminance Histogram (`Lin` / `Log`):** The inspector renders a Retina-scaled RGB + Luminance histogram with 5-stop gridlines, shadow/highlight clipping warnings (`≥ 0.5%`), and a persisted **Lin / Log** scale toggle.
- **Toggleable Bottom Filmstrip:** Press <kbd>F</kbd> to show/hide the auto-scrolling thumbnail filmstrip for quick jumping across a shoot.
- **Rich Inspector, Rights & Capture Date Override:** View dimensions/megapixels, 35mm equivalent focal length, exposure bias, exposure program, metering mode, white balance, flash, and color space; edit **Title**, **Caption**, **Creator**, **Copyright**, **Usage Terms**, and **Keywords** directly; override or time-shift (`±` minutes) **Capture Date** (badged **`Manual date`**) with a one-click **Move to matching dated album?** prompt when the date diverges from a dated album prefix; click **Set as Album Cover** or **Add to collection…**.
- **Version Switcher (Original / Edited / Exports):** When a shot has edit renders or attached exports, use the mode bar (inline buttons for up to 3 exports, dropdown menu for 4+) or press <kbd>O</kbd> to cycle views.

## Side-by-Side & 2×2 Compare with Reference Pin

Press <kbd>C</kbd> in the Photo Grid or Lightbox (when an album has at least 2 photos) to open **Compare** mode with synchronized zoom and pan, toggleable **2-up / 2×2** layouts (**`A`/`B`/`C`/`D`** HUD badges), **Pin A** to lock a reference frame while stepping candidates, automatic edited-preview fallback, and the bottom filmstrip. Press <kbd>S</kbd> to swap the focused frame with **A** (when unpinned).

![Eridani side-by-side Lightbox Compare mode](../screenshots/compare.png)

## Cross-Album Search (`⌘K` / `Ctrl+K`)

Press <kbd>⌘K</kbd> (macOS) or <kbd>Ctrl+K</kbd> (Windows/Linux) from anywhere — or click **Search** in the sidebar — to filter instantaneously across every album:

- Filenames, album names, keywords, titles, and captions
- **Camera**, **Lens**, **Year**, **Star Rating**, **Color Label** (`Red`–`Purple`), **Pick / Rejected** toggles, and media types
- Color label dots directly on result tiles and **Load More** pagination for large result sets
- Offloaded **Cloud only** shoots (backed by cached offline WebP proxies and metadata in `redb`)

![Eridani Cross-Album Faceted Search](../screenshots/search.png)
