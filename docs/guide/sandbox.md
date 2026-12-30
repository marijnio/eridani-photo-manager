# Safe Local Sandbox

If you want to understand how Eridani works before pointing it at years of real photography, start with the **Safe Local Sandbox**. It seeds a realistic, completely isolated playground inside `~/.eridani/sandbox` with zero risk to your personal folders.

## What the Sandbox Creates

When activated, Eridani creates four self-contained folders inside `~/.eridani/sandbox`:

- **Local Workspace** — sample albums across configured library roots with RAW/JPEG pairs, edits, and sidecars.
- **Simulated Cloud Archive** — a local directory acting as your cold storage target so you can test sync diffs, conflicts, and checksum-verified offloading offline.
- **Published Gallery Target** — a safe destination directory for testing web JPEG publishing and stale-edit detection.
- **Mock SD Card** — sample camera files so you can test **Camera Ingest** and duplicate detection without plugging in hardware.

While active, Eridani displays a **Sandbox Mode** badge next to the page title and **Sandbox Cloud Ready** in the bottom-left sidebar pill.

## Starting the Sandbox

You can launch it either from the UI or from the terminal:

- **From the UI:** In the startup **Archive Launcher** (or anytime in **Settings → Safe Local Sandbox**), click **Launch Safe Local Sandbox**.
- **From the CLI:**
  ```bash
  ./target/release/eridani-server --sandbox --open
  ```

::: tip Completely isolated from real archives
The sandbox uses its own archive ID (`sandbox`) with state and caches stored strictly under `~/.eridani/archives/sandbox/`. Launching or resetting the sandbox never touches your recent archive list, sync baselines, or publish state.
:::

## A 5-Minute Guided Tour

Try these five actions in order to see the entire Eridani workflow:

1. **Browse Albums:** Stay on **Albums**, switch between **Grid** and **Folders** view, and filter by Archive Root or Year in the sidebar.
2. **Cull in Lightbox:** Open an album and click a photo. Press <kbd>1</kbd>–<kbd>5</kbd> to rate, <kbd>P</kbd> to pick, <kbd>X</kbd> to reject, <kbd>Z</kbd> for the 100% loupe, and <kbd>C</kbd> to compare two frames side-by-side. Notice ratings write straight to `.xmp` sidecars.
3. **Preview Cloud Sync & Offload:** Open **Cloud Sync**, inspect a dry-run diff before transferring, push a changed album, then test **Verify & Offload** on a synced album. Reopen that album afterward — its cover and offline proxy remain visible!
4. **Test Publishing:** Open **Publish**, pick a selection filter (e.g., *Picks only* or *3★+*), and publish an album. Change a photo's rating afterward to see automatic stale-edit detection light up.
5. **Run a Mock Ingest:** Open **Ingest**, pick the sample SD card, try changing the folder template (for example `{year}/{month}/{date} {title}`), toggle **Place RAW files in a subfolder**, and import.

## Switching to Your Real Library

When you are ready to work with real photos:

1. Open the **Archive Switcher** dropdown in the top-left sidebar (or click **Settings → Switch Archive…**) to open the **Archive Launcher**.
2. Pick your real photo folder (or click **Browse…** to select/create one). Eridani suggests Single-Root or Multi-Root automatically and initializes `<archive>/.eridani/archive.json`.
3. Configure your real **Cloud Storage Destination** and **RAW Editor** in **Settings**.
4. Click **Save Settings**.

::: tip Safe cleanup
After switching to your real archive, you can safely delete `~/.eridani/sandbox` and `~/.eridani/archives/sandbox` anytime to free up the sample files.
:::
