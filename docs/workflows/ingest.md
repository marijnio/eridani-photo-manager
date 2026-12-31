# Camera & SD Card Ingest

The **Ingest** view detects connected cameras and SD cards, scans both photos and camera video folders, groups shots by capture date, skips files already present in your local or cloud archive, verifies copies with SHA-256 checksums, and routes imports cleanly using your folder template.

![Eridani Camera Ingest view showing detected card, date grouping, and destination preview](../screenshots/ingest.png)

## Detecting Cards, Videos & Custom Folders

Eridani automatically monitors standard mount points:

- **macOS:** `/Volumes`
- **Linux:** `/media`
- **Windows:** Drive letters `D:`–`Z:`

When a card contains a `DCIM` directory, Eridani also scans standard camera video directories automatically (deduplicated by path):

- `PRIVATE/M4ROOT/CLIP`
- `PRIVATE/AVCHD/BDMV/STREAM`
- `MP_ROOT`
- `PRIVATE/SONY`
- `CANONMSC`
- `MISC`

If you keep card backups in a non-standard location (for example a staging folder on your Desktop or a network drop box), add it under **Settings → Custom Ingest Folders**.

## Multi-Date Splitting & Safe Verification

- **Split imports by capture date** *(on by default)*: When a card spans multiple shoot days, Eridani previews one templated destination album per date group and imports them sequentially in a single run. Uncheck to consolidate all selected shots into one destination album.
- **Select All New:** Quickly select only unimported photos across every date group while leaving detected duplicates unchecked.
- **Verify SHA-256 checksums after copy** *(on by default, remembered in `localStorage`)*: Re-hashes destination files after copying, removes any mismatched copy immediately, and reports the verified file count in the completion banner.

## Customizing the Folder Template

In **Settings → Local Workspace → Ingest Folder Template**, define where imported shoots land inside the selected library root. Available tokens:

| Token | Example Value |
| --- | --- |
| `{year}` | `2025` |
| `{month}` | `07` |
| `{day}` | `14` |
| `{date}` | `2025-07-14` |
| `{dateCompact}` | `20250714` |
| `{title}` | `Coastal Walk` |

Built-in presets include:

- `{year}/{dateCompact} {title}` *(default)*
- `{year}/{date} {title}`
- `{year}/{month}/{date} {title}`
- `{year}/{month}/{day}`
- `{dateCompact} {title}`
- `{year}/{title}`

## Placing RAW Files in a Subfolder

If you like separating RAW negatives from camera JPEGs inside each album:

- **Default for every ingest:** Set a subfolder name (such as `Raw`) in **Settings → Local Workspace**.
- **Per-ingest override:** Toggle **Place RAW files in a subfolder** directly in the **Ingest** view and type the folder name (the **Local Destination** preview updates live).

RAW files are routed into `<album>/<rawSubfolder>/` while companion JPEGs stay at `<album>/`. Because `Raw` is in the default **Source Subfolders** list, Eridani still groups every RAW + JPEG pair cleanly into one logical photo unit.

## Archive-Wide Duplicate Detection & Checksum Manifests

Before copying, Eridani builds a signature index across **both your Local Workspace and Cloud Archive** keyed by lowercased filename and file size (ignoring files inside export subfolders), supplemented by persistent **SHA-256 ingest manifests** under `<archive>/.eridani/manifests/` and content-hash records in `redb`. Even after renaming files on ingest or offloading albums to cold storage, already-imported shots are detected and skipped automatically.

## Format Filters, Pre-Import Quick Preview & Safe Eject

- **Format Quick-Filters:** Filter detected card contents by **All**, **RAW**, **JPEG**, or **Video**, then click **Select Visible New** to select only unimported items in the active filter.
- **Pre-Import Quick-Preview Modal:** Click the eye icon on any candidate card (or press <kbd>Space</kbd>) to inspect a larger preview before copying. Use <kbd>←</kbd>/<kbd>→</kbd> to step, <kbd>P</kbd> to include, <kbd>X</kbd> to skip, and <kbd>Esc</kbd> to close.
- **Safe Card Eject:** After ingest completes (or from the header when a removable card is selected), click **Eject Card** to cleanly unmount/eject the volume (`diskutil eject` on macOS, `udisksctl`/`umount` on Linux, Shell `Eject` on Windows). Non-removable folders and the Sandbox are protected from ejecting.

## Filename Renaming, 2nd Backup & Metadata Presets

Expand **Rename, 2nd Backup & Metadata** in the **Ingest** view (and configure defaults in **Settings**) to customize:

- **Filename Renaming Templates:** Rename imported units atomically (keeping paired RAW/JPEG/sidecars aligned with collision-free suffixes). Supported tokens: `{year}`, `{month}`, `{day}`, `{date}`, `{dateCompact}`, `{time}`, `{camera}`, `{lens}`, `{orig}`, `{jobCode}`, `{seq}`, `{seq:N}`.
- **Single-Read Dual-Copy 2nd Backup:** Pick an optional secondary backup folder to mirror ingested files in the same read pass with fault isolation (a backup failure records a warning without aborting your primary ingest) and independent SHA-256 verification.
- **Metadata & Rights Presets:** Manage reusable presets in **Settings** and apply Creator, Copyright (supporting the `{year}` capture-year macro), Usage Terms, Caption, and Keywords non-destructively into `.xmp` sidecars during ingest.
- **Auto-Push to Cloud:** Optionally trigger a background cloud sync push immediately after ingest completes when a cloud remote is configured.
