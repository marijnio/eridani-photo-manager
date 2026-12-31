# Core Concepts

Eridani stays small and predictable because it builds on four straightforward ideas. Once these click, every tab in the app makes immediate sense.

## 1. Tiered Archive: Local Working Set vs. Cold Master Archive

Most photographers want recent shoots fast on their laptop SSD without keeping terabytes of old RAW files permanently filling it up.

- **Local Workspace** is your fast working set — ingest here, cull here, edit here.
- **Cold Master Archive** (Cloud Sync Folder, External Drive, SSH/NAS, or `rclone` remote) holds the canonical full-resolution backup of every shoot.
- **Verify & Offload** removes an album's files from your local SSD *only after* `rsync --checksum` or `rclone check` confirms an identical copy exists in your archive.
- **Pull Back Locally** restores any *Cloud only* album whenever you want to revisit or re-edit it.

Even after offloading, Eridani keeps lightweight offline cover thumbnails and photo proxies cached in `~/.eridani/archives/<archive-id>/cache/eridani-cache.redb`, so your entire archive stays browsable and searchable.

## 2. Master Archive vs. Derived Published Galleries

Your master archive contains heavy RAWs, unculled frames, sidecars, and private shoots. Gallery apps and client links should **never** index your master archive directly.

Instead, Eridani maintains independent **Publish Profiles**:

- Private roots stay excluded by default (`publishByDefault: false`).
- Each profile exports one-way resized web JPEGs (with configurable EXIF/GPS/ICC metadata policy) matching its own rating/pick filter.
- Deterministic fingerprints track which photos changed since the last publish, so only modified shots re-render and rejected/removed shots are pruned automatically.

## 3. One Logical Photo Unit

A single photo on disk often involves several files with the same base name:

```text
2025-07-14 Coastal Walk/
├── IMG_0042.ARW             # RAW negative
├── IMG_0042.JPG             # Companion camera JPEG
├── IMG_0042.xmp             # Ratings, flags, keywords (shared standard)
├── IMG_0042.ARW.pp3         # RAW editor recipe (e.g. RawTherapee / Darktable / RapidRAW)
└── Exports/
    ├── Web/
    │   └── IMG_0042.jpg     # Matched export version ("Web")
    └── IMG_0042-bw.jpg      # Second matched export version ("bw")
```

Eridani groups all of those into **one logical shot** in the grid and Lightbox. Ratings, flags, color labels, sync operations, moves, safe trash deletions, and editor launches treat the shot and its sidecars as a unit, while the Lightbox lets you switch between Original, Edited, and every matched Export version.

Unmatched export files (such as stitched panoramas or composites that have no matching RAW) still appear as standalone units badged **Export**.

## 4. Filesystem as Source of Truth (Rebuildable Caches)

Eridani does **not** lock your library inside a proprietary database:

- All albums, photo metadata, ratings, flags, color labels, keywords, and edits live on disk as real folders and standard sidecar files.
- Lightweight portable archive data lives under `<archive>/.eridani/`:
  - `archive.json` — roots, folder rules, ingest templates, and non-secret cloud/publish definitions.
  - `album-covers.json` — custom album cover photo selections.
  - `collections.json` — cross-album portfolio & client collections (updated automatically when albums are renamed or photos move/delete).
  - `trash/<batch>/` — non-destructive staging area for shots removed via **Move to Trash** or **Purge Rejected**.
- Everything inside `~/.eridani/archives/<archive-id>/cache/` (WebP thumbnails, EXIF summaries, offline proxies, and the cross-album search index) is purely a performance cache — you can delete it at any time and Eridani rebuilds it automatically from your folders.
