# Sync, Conflicts & Safe Offload

Eridani never runs silent background deletions. Every transfer can be previewed as a dry-run diff, conflicts show a clear 3-way sidecar comparison, and local SSD offloading requires checksum verification first.

## Understanding Sync Status Pills

| Pill | Meaning |
| --- | --- |
| **Local only** | Exists only on your local SSD. Push it to your archive for backup. |
| **Local edits** | Local files or sidecars are newer/changed compared to the archive. |
| **Cloud edits** | Archive copy has newer changes from another machine. Pull to update locally. |
| **Conflict** | Both local and archive changed since the last synced baseline. |
| **Synced** | Local and archive copies match. Eligible for safe offload. |
| **Cloud only** | Safely offloaded to cold storage; offline cover/proxies remain browsable locally. |

## Previewing Diffs & Pushing Changes

On the **Cloud Sync** tab, click **Preview Diff** before transferring to inspect the exact `rsync` or `rclone` file operations.

![Eridani Cloud Sync view with dry-run diff preview](../screenshots/sync.png)

When both sides modified a shot, open **Resolve Conflicts** to inspect a 3-way diff across:

- `.xmp` ratings, flags, and **keyword merges**
- JSON, INI (`.pp3` / `.arp`), and Darktable XMP edit sidecars

Choose local, cloud, or merged sidecar state per item before syncing.

## Verify & Offload (and Safety Guards)

When an album is **Synced**, click **Verify & Offload** to free up local SSD space. Eridani enforces four safety checks in order:

1. **Checksum verification:** Runs `rsync --checksum` or `rclone check` to confirm zero differences between local and cold storage.
2. **Offline proxy warming:** Ensures the album's WebP cover thumbnail and photo-level offline proxies (with preserved EXIF/XMP) are saved in `~/.eridani/archives/<archive-id>/cache/eridani-cache.redb`.
3. **Export exclusion guard:** If **Exclude Export Subfolders from Cloud Sync** is enabled and local files remain inside an export subfolder, offload is **refused** so unbacked-up exports are never deleted.
4. **Child-album protection:** Eridani deletes only the album's verified owned files and prunes empty owned subdirectories bottom-up with `remove_dir` (never `remove_dir_all`). Separate child albums inside the same folder remain completely untouched.

To bring an offloaded shoot back to your SSD later, open **Cloud Sync** and click **Pull Back Locally**.

## Storage & Batch Disk Reclamation

Open the **Storage** tab to monitor:

- Local SSD footprint per library root
- Cold master archive totals
- Local cache size (`~/.eridani/archives/<archive-id>/cache`)

Filter safely reclaimable **Synced** albums by size or age and run checksum-verified batch offloads in one click while keeping offline previews intact.

![Eridani Storage & Reclamation dashboard](../screenshots/storage.png)
