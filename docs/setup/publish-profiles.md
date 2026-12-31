# Publish Profiles & Immich

Eridani keeps your **Master Archive** separate from gallery apps. Instead of exposing terabytes of RAWs and private shoots to a gallery indexer, you configure one or more named **Publish Profiles** under **Settings → Publish Profiles** to maintain clean, one-way web JPEG mirrors.

![Eridani Publish Gallery view showing per-album status and selection rules](../screenshots/publish.png)

## Profile Settings

Each Publish Profile is completely independent and controls:

- **Target Type:** Local / Synced Folder, Remote Server / NAS (SSH), or Immich API.
- **Resize & Quality:** Maximum long edge in pixels (default `2560` px) and JPEG quality (default `85`).
- **Metadata & Privacy:** Choose *Keep all EXIF + ICC* (default), *Strip GPS location (keep camera EXIF + ICC)*, or *Strip all EXIF/XMP (keep ICC color profile)*.
- **Included Library Roots:** Leave empty to use each root's `publishByDefault` setting (private roots default to `false`), or pick specific roots explicitly.
- **Default Selection Mode:** Choose *All non-rejected*, *Picks only*, or minimum star rating (`3★+`, `4★+`, `5★`). Individual albums can override this rule on the **Publish** page.

## Metadata & Privacy

Each Publish Profile enforces its own metadata policy when encoding web JPEGs:

| Policy | Behavior |
| --- | --- |
| **Keep all EXIF + ICC** *(default)* | Preserves all `APP1` (EXIF/XMP, including GPS) and `APP2` (ICC color profile) segments. |
| **Strip GPS location** | Removes the EXIF `GPSInfo` IFD (`0x8825`) and zeroes its data buffers, plus removes XMP `exif:GPS*` attributes/elements, while preserving camera/lens EXIF, ratings, and ICC profiles. |
| **Strip all EXIF/XMP** | Drops all `APP1` metadata segments while keeping `APP2` ICC color profiles for accurate web color. |

Changing a profile's metadata policy automatically updates its deterministic photo fingerprints so affected albums show as **Stale** and re-render on the next publish run. The **Publish** tab also displays a **`GPS stripped`** or **`EXIF stripped`** badge next to the active profile selector.

## Export Source Modes

Each profile decides where to read the pixels it publishes:

| Mode | Behavior |
| --- | --- |
| **Auto (Editor CLI / Preview)** *(default)* | Uses your configured RAW editor CLI when a photo has edit sidecars, otherwise falls back to the companion JPEG or embedded RAW preview. Keeps legacy publish fingerprints intact so existing published albums do not flip to *Stale* on upgrade. |
| **Prefer Export Subfolder** | If a photo has a matching file inside an export subfolder (e.g. `Exports/Web/`), Eridani resizes and publishes that export directly — skipping the editor CLI. Falls back to **Auto** for shots without an export. |
| **Export Subfolder Only** | Publishes **only** photos that have a matching file in an export subfolder (great for finished Lightroom/Capture One selects). |

When using **Prefer Export Subfolder** or **Export Subfolder Only**, you can also set **Preferred Export Subfolder (optional)** — for example `Web` or `Exports/Web` — to target a specific export set when a photo has multiple versions.

## Supported Targets

### Local / Synced Folder

Exports one-way resized JPEGs into any local or cloud-synced directory (for example a Nextcloud share, PhotoPrism import folder, Synology Photos directory, or client delivery folder).

1. Click **Add Profile → Local Folder**.
2. Set **Destination Folder Path**.
3. Click **Test Connection**, then **Save Settings**.

### Remote Server / NAS (SSH)

Syncs published JPEGs straight to a remote server or NAS over SSH/rsync (for example `/volume1/photo/Published` on a Synology NAS).

1. Click **Add Profile → Remote SSH**.
2. Enter **Remote Path** and optional per-profile SSH overrides (**Host**, **Port**, **User**, **Key Path** — leave blank to reuse your main Cloud Storage SSH settings).
3. Click **Test Connection**, then **Save Settings**.

### Immich API

Publishes directly to an [Immich](https://immich.app/) server over HTTP with automatic album creation, incremental updates for modified edits, filter pruning, and remote cleanup when unpublishing.

1. In Immich, open **Account Settings → API Keys** and create a new API key.
2. In Eridani **Settings → Publish Profiles**, click **Add Profile → Immich**.
3. Enter your **Immich Server URL** (e.g. `https://photos.example.com`) and **API Key** (`x-api-key`).
4. Set **Album Name Template** (for example `{title}` or `{datePrefix} {title}`).
5. Click **Test Connection**, then **Save Settings**.

## Incremental Stale Detection & Pruning

Eridani records a deterministic fingerprint for every published photo in `~/.eridani/archives/<archive-id>/publish-state.json`. Portable profile definitions (target kind, resize edge, JPEG quality, filters, remote URLs/hosts) are saved in `<archive>/.eridani/archive.json`, while API keys, SSH key paths, and local publish folder paths stay machine-local in `~/.eridani/archives/<archive-id>/local-overrides.json`. On the **Publish** tab:

- Changing a photo's rating, edit sidecar, or matched export marks only that album as **Stale**.
- Re-publishing re-renders **only changed photos** in parallel and skips unchanged ones.
- Rejecting or removing a photo automatically prunes its derived JPEG (or Immich asset) on the next publish run.
