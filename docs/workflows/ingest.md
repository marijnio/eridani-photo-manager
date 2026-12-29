# Camera & SD Card Ingest

The **Ingest** view detects connected cameras and SD cards, groups shots by capture date, skips files already present in your local or cloud archive, and copies new files directly into your configured folder template.

![Eridani Camera Ingest view showing detected card, date grouping, and destination preview](../screenshots/ingest.png)

## Detecting Cards & Custom Folders

Eridani automatically monitors standard mount points:

- **macOS:** `/Volumes`
- **Linux:** `/media`
- **Windows:** Drive letters `D:`–`Z:`

If you keep card backups in a non-standard location (for example a staging folder on your Desktop or a network drop box), add it under **Settings → Custom Ingest Folders**.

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
