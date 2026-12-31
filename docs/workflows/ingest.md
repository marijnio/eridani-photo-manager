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

## Archive-Wide Duplicate Detection

Before copying, Eridani builds a signature index across **both your Local Workspace and Cloud Archive** keyed by lowercased filename and file size (ignoring files inside export subfolders). Files already imported appear marked as duplicates and are skipped automatically — even if their original album has already been offloaded to cold storage.
