# RAW Editors & Sidecars

Eridani does not try to replace your RAW developer — it launches your preferred editor directly on the selected photo and watches sidecar files for changes.

## Auto-Detecting Installed Editors

1. Open **Settings → RAW Editor & Sidecars**.
2. Click **Detect Installed**.
3. Pick any detected editor to populate its app path, CLI path (for headless publishing), and sidecar extensions.
4. Click **Save Settings**.

## Supported Editors

::: code-group

```text [RapidRAW]
Sidecar extension:  .rrdata
Headless publish:   Supported when RapidRAW CLI is available
Tips:               Enable XMP sidecars alongside .rrdata so ratings and flags stay readable in Eridani.
```

```text [Darktable]
Sidecar extension:  .xmp
Headless publish:   Supported via darktable-cli
Tips:               Darktable stores both edit history and ratings/keywords in .xmp.
                    Eridani preserves Darktable-specific XMP history during 3-way conflict diffs.
```

```text [RawTherapee]
Sidecar extension:  .pp3
Headless publish:   Supported via rawtherapee-cli
Tips:               Keep ".pp3" in sidecar extensions so edits travel with the RAW during Cloud Sync.
                    Enable XMP output if you want ratings/flags synced between apps.
```

```text [ART]
Sidecar extension:  .arp
Headless publish:   Supported via art-cli
Tips:               Same sidecar-driven workflow as RawTherapee with fast CLI export for Publish Profiles.
```

```text [Generic (Lightroom / Capture One / DxO)]
Sidecar extension:  .xmp, .dop, .cos (customizable)
Headless publish:   No CLI renderer — use the Export Subfolder workflow!
Tips:               Export finished JPEGs into an Exports/ (or Web/) subfolder inside the album,
                    then set your Publish Profile's Source Mode to "Prefer Export Subfolder"
                    or "Export Subfolder Only".
```

:::

## Custom CLI Editor

If you use a niche or scripted editor, select **Custom Editor** in **Settings → RAW Editor & Sidecars** and provide:

- **App Path** — executable launched when you click **Open in Editor**.
- **CLI Path (optional)** — headless renderer used when publishing albums.
- **Sidecar Extensions** — comma-separated extensions (without dots, e.g. `xmp, pp3, dop`) that should group with the RAW photo and trigger *Local edits* / *Stale* detection when modified.

## Why Enable `.xmp` Sidecars?

Eridani reads and writes standard Adobe-compatible `.xmp` sidecar files for:

- Star ratings (`0`–`5`)
- Pick / Reject flags (`P` / `X`)
- Keywords, titles, and captions

Enabling `.xmp` sidecars inside your RAW editor ensures your culls work seamlessly across Eridani, Darktable, Lightroom, Photo Mechanic, and any future tool — with zero database lock-in.

::: tip No headless CLI? Use Export Subfolders
If your editor doesn't expose a command-line renderer, export finished JPEGs into `Exports/` or `Exports/Web/` inside each album. Eridani automatically attaches them to each photo and lets **Publish Profiles** read them directly with zero re-rendering through an editor CLI. See [Publish Profiles & Immich](/setup/publish-profiles#export-source-modes).
:::
