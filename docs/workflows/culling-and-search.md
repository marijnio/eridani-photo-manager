# Browsing, Culling & Search

Eridani is designed to stay fast even with large RAW archives — using virtualized scrolling, SIMD WebP thumbnails, keyboard-first `.xmp` culling, and cached offline proxies.

## Browsing Albums: Grid & Folders Views

On the **Albums** view, switch between:

- **Grid view** — all albums in the selected root/year, with intermediate folder breadcrumbs on each card, sync status badges, and an **`N exp`** chip when an album contains attached exports.
- **Folders view** — interactive folder-tree drill-down with clickable breadcrumbs, showing folder cards summarizing album count, shot count, total size, pending changes, and conflicts.

Search filters match album titles, dates, **and** intermediate folder names (such as a client or project folder).

![Eridani Photo Archive Overview](../screenshots/albums.png)

## Photo Grid & Batch Actions

Inside any album:

- Use the filter chips to narrow by rating, pick/reject flags, or **`Exports`** (shows shots with attached exports and standalone `Export` units).
- Tiles display subtle badges (`Export` for standalone exports, **`N exp`** for shots with attached versions).
- Hold <kbd>⌘</kbd>/<kbd>Ctrl</kbd> or <kbd>Shift</kbd> while clicking (or toggle **Select**) to select multiple shots and apply batch ratings, flags, or keyword edits.
- Companion and standalone videos play directly via HTTP `Range` streaming.

## Lightbox Culling, Loupe & Version Switching

Click any shot to open the darkroom **Lightbox**:

![Eridani Lightbox with grouped RAW + JPEG + sidecars and inspector](../screenshots/lightbox.png)

- **Fast `.xmp` culling:** Rate with <kbd>1</kbd>–<kbd>5</kbd> (<kbd>0</kbd> to clear), Pick with <kbd>P</kbd>, and Reject with <kbd>X</kbd>. Updates write immediately to standard `.xmp` sidecars.
- **100% Loupe Zoom:** Press <kbd>Z</kbd> (or scroll) to inspect focus at 1:1, drag to pan, and press <kbd>R</kbd> to reset.
- **Version Switcher (Original / Edited / Exports):** When a shot has edit renders or attached exports, use the mode bar (inline buttons for up to 3 exports, dropdown menu for 4+) or press <kbd>O</kbd> to cycle through available views. Open the **Exports** section in the right-hand inspector to preview any export or click **Reveal** to locate that exact file on disk.
- **Open & Reveal:** Launch your configured RAW editor directly from the Lightbox, or reveal the active file in Finder (macOS), Explorer (Windows), or Files (Linux).

## Side-by-Side Compare

Press <kbd>C</kbd> in the Lightbox (when an album has at least 2 photos) to open **Compare** mode with synchronized zoom and pan. Press <kbd>S</kbd> to swap left and right frames — ideal for picking the sharpest shot in a burst.

![Eridani side-by-side Lightbox Compare mode](../screenshots/compare.png)

## Cross-Album Search (`⌘K` / `Ctrl+K`)

Press <kbd>⌘K</kbd> (macOS) or <kbd>Ctrl+K</kbd> (Windows/Linux) from anywhere — or click **Search** in the sidebar — to filter instantaneously across every album:

- Filenames, album names, keywords, titles, and captions
- Camera model, ratings, pick/reject flags, and media types
- Offloaded **Cloud only** shoots (backed by cached offline WebP proxies and metadata in `redb`)

![Eridani Cross-Album Faceted Search](../screenshots/search.png)
