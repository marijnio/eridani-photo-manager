# Folder Layouts & Multi-Exports

Eridani uses a **"flexible above the album, role-based inside"** policy. You do not need to rename your archive to match one rigid template — Eridani discovers albums anywhere from 1 to 6 levels deep and understands common subfolders inside each album.

## Flexible Outer Hierarchies

Configure your roots in **Settings → Local Workspace** (or use **Switch Archive…** to open another archive folder). Eridani saves your **Archive Name**, **Library Roots**, **Ingest Templates**, and **Folder Rules** inside `<archive>/.eridani/archive.json` so they travel with the folder across devices. Eridani supports both modes:

- **Multi-Root (Default):** Separate top-level folders such as `Library/` (`publishByDefault: true`) and `Private/` (`publishByDefault: false`), each with its own label, icon, and sidebar filter.
- **Single-Root:** Treat your entire **Archive Folder** as one unified library root.

All of these folder layouts work out of the box (up to **6 folders deep**):

::: code-group

```text [Year / Date + Title]
Library/
└── 2025/
    ├── 20250412 Lisbon Trip/
    └── 2025-07-14 Coastal Walk/
```

```text [Year / Month / Day]
Library/
└── 2025/
    └── 07/
        └── 14/
            ├── IMG_0001.DNG
            └── IMG_0002.DNG
```

```text [Client / Project / Shoot]
Client Work/
└── Acme Studio/
    └── Summer Lookbook/
        └── 2025-06-03 Studio Day/
```

```text [Flat Single-Root]
MyPhotos/
├── Iceland/
├── Family BBQ 2024/
└── 2025-09-01 Berlin/
```

:::

### Recognized Date Patterns

Eridani automatically extracts dates and years for sorting, filtering, and search from:

- `YYYY-MM-DD Title` (e.g. `2025-07-14 Coastal Walk`)
- `YYYYMMDD Title` (e.g. `20250714 Coastal Walk`)
- Standalone `YYYY-MM-DD` or `YYYYMMDD` folders
- Nested `YYYY/MM/DD` date hierarchies

Intermediate folders above an album (such as `Acme Studio / Summer Lookbook`) appear as breadcrumbs on album cards and can be browsed interactively with the **Grid / Folders** toggle in the **Albums** view.

## Subfolder Roles Inside Albums

When Eridani reaches a folder containing media files, it classifies every immediate subfolder into one of four roles (case-insensitive). You can customize all three configurable lists in **Settings → Folder Structure & Subfolder Roles**.

| Role | Default Folder Names | How Eridani Handles It |
| --- | --- | --- |
| **Source** | `Raw`, `RAWs`, `Originals`, `Masters`, `DNG`, `JPG`, `JPEG`, `SOOC` | Files stay part of the **same album** and group with matching stems at the album root or in sibling source folders. |
| **Export** | `Exports`, `Export`, `Edits`, `Edited`, `Final`, `Finals`, `Output`, `Web`, `Print`, `Social`, `Selects`, `darktable_exported` | Scanned recursively (up to **4 levels deep**). Files attach to their matching shot as `exports[]`, or appear as standalone `Export` units if unmatched. |
| **Ignored** | `CaptureOne`, `.dtrash`, `Lightroom`, `Proxies`, `Cache`, `Trash`, `Rejects` | Completely skipped during scanning, search indexing, sync, and offload. Dot-prefixed names (like `.dtrash`) are allowed here. |
| **Unrecognized (Unknown)** | Anything else (e.g. `Drone/`, `Day 2/`, `BTS/`) | Treated as a **separate child album**. It never mixes into the parent album, and parent sync/offload explicitly excludes it. |

::: warning Child-album offload safety
If an album contains an unrecognized subfolder that holds photos (for example `Iceland/Drone/`), Eridani creates two albums: `Iceland` and `Iceland/Drone`. When you sync or **Verify & Offload** `Iceland`, Eridani explicitly excludes `Drone/` (`rsync --exclude=/Drone/`, `rclone --exclude /Drone/**`) and removes only verified owned files bottom-up — so offloading the parent **never** deletes child albums.
:::

## How Multi-Export Matching Works

Suppose your album contains multiple exports of the same RAW photo — for instance, a web JPEG, a black-and-white print master, and a Lightroom duplicate copy:

```text
2025-07-14 Coastal Walk/
├── IMG_0042.ARW
└── Exports/
    ├── Web/
    │   └── IMG_0042.jpg         # Exact stem match → label "Web"
    ├── IMG_0042-bw.jpg          # Delimiter-bounded suffix → label "bw"
    ├── IMG_0042 (1).jpg         # Delimiter-bounded suffix → label "1"
    └── Panorama_Sunset.jpg      # No matching RAW → standalone unit badged "Export"
```

Eridani matches exports using a two-pass rule:

1. **Exact stem match** (`IMG_0042.jpg` → `IMG_0042.ARW`).
2. **Delimiter-bounded longest-prefix match** (`-`, `_`, or space, such as `-edit`, `-bw`, `_web`, ` (1)`). This prevents `IMG_1` from accidentally stealing `IMG_10.jpg`.

When multiple exports share the same label (for example two `IMG_0042.jpg` files in different subfolders), Eridani automatically disambiguates their labels using the subfolder path.

In the **Photo Grid**, shots with attached exports display an **`N exp`** pill and can be filtered with the **Exports** chip. In the **Lightbox**, use the version switcher (or press <kbd>O</kbd>) to cycle through Original, Edited, and each Export version, or inspect and reveal individual export files from the **Exports** section of the inspector panel.

## Customizing Folder Rules

Open **Settings → Folder Structure & Subfolder Roles** to edit:

- **Source Subfolders** (comma-separated)
- **Export Subfolders** (comma-separated)
- **Ignored Subfolders** (comma-separated)
- **Exclude Export Subfolders from Cloud Sync** — keeps exports local-only when you want cold storage to hold only RAWs and sidecars. See [Cloud & Cold Storage](/setup/cloud-storage#excluding-exports-from-cloud-sync).
- **Reset Defaults** — restores the built-in lists above at any time.

Validation prevents path traversal and overlapping names between **Source** and **Export** lists. Dot-prefixed folder names are permitted only in **Ignored Subfolders**.
