# Collections & Quick Export

Curate cross-album portfolios without duplicating files on disk, and render one-off resized JPEG deliverables with full control over privacy metadata.

## Portable Cross-Album Collections

Collections let you group favorite shots from any number of albums — portfolios, exhibition prints, annual recaps, or client selects — into one browsable view.

![Eridani Portable Cross-Album Collections](../screenshots/collections.png)

### How Collections Stay Portable

Every collection is stored in a single human-readable JSON file inside your archive folder:

```text
<archive-folder>/.eridani/collections.json
```

Because it sits next to `archive.json` and `album-covers.json`, your collections automatically travel with your archive across machines and external drives without touching or duplicating any RAW/JPEG files.

### Creating & Curating Collections

- **Create a collection:** Open **Collections** in the sidebar and click **New Collection**, entering a name and optional description.
- **Add from an album:** Select one or more shots in the **Photo Grid** and click **+ Collection…** in the batch bar to add them to an existing collection or create a new one inline.
- **Add from the Lightbox:** While culling, pick a collection in the **Add to collection…** dropdown inside the right-hand inspector.
- **Inspect & edit in place:** Opening a collection lets you edit its name/description, jump directly to any photo's source album via its album pill, or open the full **Lightbox** (1:1 HD loupe, live histogram, side-by-side Compare, and `.xmp` rating/metadata editing).

### Automatic Referential Integrity

Eridani keeps collection references in sync as you reorganize your library:

- **Renaming an album** automatically rewrites matching `albumId` references in `.eridani/collections.json`.
- **Moving photos** between albums updates their references to the destination album (deduplicating automatically).
- **Deleting photos** to trash prunes their references from collections.
- If a file was moved or deleted externally outside Eridani, the collection displays a warning banner with a one-click **Prune Missing** button.

---

## Quick Export Selected

When you need resized JPEGs right away — for a client preview, blog post, or social share — without setting up a persistent Publish Profile, use **Quick Export**.

![Eridani Quick Export Modal](../screenshots/quick-export.png)

### Launching Quick Export

- **From an album:** Select local photos in the **Photo Grid** and click **Export…** in the batch bar.
- **From a collection:** Click **Export All…** in the collection header, or select specific shots and click **Export Selected…**.

### Presets & Options

Start with a one-click preset or fine-tune every setting:

| Preset | Max Long Edge | JPEG Quality | Metadata Policy |
| --- | --- | --- | --- |
| **Web** | `2048` px | `85` | Strip GPS |
| **Social** | `1600` px | `82` | Strip GPS |
| **Client Hi-Res** | `4000` px | `92` | Strip GPS |
| **Full Original** | Full size (`0`) | `95` | Keep all EXIF + ICC |

- **Destination:** Choose **Album Export Subfolder** (e.g. `Exports/Web`, `Exports/Client`, `Exports/Print`, `Exports/Social`) when exporting from a single album, or **Custom Folder** with the built-in folder browser for any destination on disk.
- **Metadata & Privacy:**
  - *Keep all EXIF + ICC* — preserves camera metadata, XMP, GPS, and ICC color profiles.
  - *Strip GPS location (keep camera EXIF + ICC)* — removes EXIF `GPSInfo` IFD and XMP `exif:GPS*` tags while keeping camera/lens metadata and color profiles intact.
  - *Strip all EXIF/XMP (keep ICC color profile)* — removes all `APP1` metadata segments while preserving `APP2` ICC color accuracy.
- **Filename Prefix:** Optional prefix prepended to each exported JPEG (for example `client_`).
- **Source & Rendering:** Toggle **Prefer existing edited export file if available** and, when an editor CLI is configured, **Render edits with &lt;Editor&gt; CLI**.

Exports run in parallel (pure-Rust `rayon` resizing + bounded Editor CLI rendering) with live progress in the bottom job bar, preserving original capture timestamps on the exported files.
