# Troubleshooting & FAQ

Quick fixes for the most common setup and day-to-day questions.

## SSH / NAS Connection Fails

**Symptom:** Clicking **Test Cloud Connection** fails with `Permission denied`, `Host key verification failed`, or times out.

**How to fix:**
1. Eridani runs SSH with `BatchMode=yes`, which **cannot** prompt for passwords or confirm new host keys. Test the exact non-interactive command in your terminal:
   ```bash
   ssh -o BatchMode=yes -i ~/.ssh/id_ed25519 <user>@<host> "echo OK"
   ```
   *(Add `-p <port>` if using a non-default SSH port.)*
2. If you see a host-key prompt, accept it interactively once (`ssh <user>@<host>`) so it is stored in `~/.ssh/known_hosts`.
3. **Synology DSM:** DSM frequently sets home-directory permissions too open, causing OpenSSH to ignore `~/.ssh/authorized_keys`. Fix once:
   ```bash
   ssh <user>@<host> "chmod 755 ~ && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
   ```
4. Verify **rsync** is enabled on the remote host (on Synology: **Control Panel → File Services → rsync**).

## `rclone` Is Not Detected or Fails

- Confirm `rclone` is on your `PATH` by running `rclone version`, or specify the full executable path in **Settings → Cloud Storage Destination**.
- Run `rclone config` to create a remote first, then click **Detect Remotes** in Settings.
- Include both the remote name and bucket/folder path, e.g. `b2:my-bucket/PhotoArchive` (note the colon `:` after the remote name).
- On **Windows**, prefer **`rclone`** over SSH/`rsync` so you do not need WSL or Cygwin.

## A Subfolder Became Its Own Album (or Is Missing)

Check **Settings → Folder Structure & Subfolder Roles**:

- **Unexpected child album (e.g. `Shoot/Drone/`):** Unrecognized subfolders containing media intentionally become separate child albums so they stay isolated during sync and offload. If a folder actually holds RAWs or exports for the parent shoot, add its name to **Source Subfolders** or **Export Subfolders** and click **Rescan**.
- **Missing folder:** Confirm it is not listed under **Ignored Subfolders** (defaults: `CaptureOne`, `.dtrash`, `Lightroom`, `Proxies`, `Cache`, `Trash`, `Rejects`) and that the album sits within **6 folders deep** of a configured Library Root.

## Verify & Offload Refuses to Run

There are two intentional safety guards:

1. **Checksum mismatch:** `rsync --checksum` or `rclone check` found a difference between local and archive files. Open **Cloud Sync → Preview Diff**, push/resolve differences first, and retry offload.
2. **Unbacked-up local exports:** If **Exclude Export Subfolders from Cloud Sync** is enabled and local files remain inside an export subfolder (such as `Exports/`), Eridani blocks offload to avoid deleting unbacked-up files. Either disable the toggle and push to archive them, or delete/move the disposable local exports first.

## Publish Uses a Preview Instead of My RAW Edits

- Check that your editor's CLI binary is detected in **Settings → RAW Editor & Sidecars** (e.g. `darktable-cli`, `rawtherapee-cli`, `art-cli`, or RapidRAW CLI).
- If your editor does not have a headless CLI (such as Lightroom, Capture One, or DxO), export finished JPEGs into an `Exports/` subfolder and set your Publish Profile's **Source Mode** to **Prefer Export Subfolder** or **Export Subfolder Only**.

## Can I Safely Reset the Cache or Search Index?

Yes. Your photos, ratings, flags, keywords, and edits live on disk — never exclusively in Eridani's cache.

- To rebuild thumbnails, EXIF summaries, or the search index: stop `eridani-server`, delete `~/.eridani/archives/<archive-id>/cache/`, and restart Eridani.
- Do **not** delete `<archive>/.eridani/archive.json`, `~/.eridani/config.json`, or an archive's `local-overrides.json`, `publish-state.json`, or `sync-state.redb` unless you intentionally want to reset configuration and sync/publish baselines.
