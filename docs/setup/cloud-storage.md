# Cloud & Cold Storage

Eridani supports four storage backends for your cold master archive. Pick whichever fits your hardware and budget — you can switch or adjust settings anytime in **Settings → Cloud Storage Destination**.

![Eridani Settings showing workspace, cloud storage, editor, and publish profile configuration](../screenshots/settings.png)

## Which Option Should I Pick?

| Option | Setup Effort | Best For | OS Support | Checksum Offload Verify |
| --- | --- | --- | --- | --- |
| **A. Cloud Sync Folder** | Easiest | iCloud Drive, Dropbox, Google Drive, OneDrive, Nextcloud desktop client | macOS, Linux, Windows | Local checksum diff |
| **B. External Drive / SMB / NFS** | Easy | USB SSD/HDD, Thunderbolt RAID, mounted home NAS share | macOS, Linux, Windows | Local checksum diff |
| **C. Remote Server / NAS (SSH + `rsync`)** | Moderate | Synology / TrueNAS / QNAP, Linux server, Hetzner Storage Box, rsync.net | macOS, Linux (WSL/OpenSSH on Windows) | `rsync --checksum` |
| **D. `rclone` Remote** | Moderate | Backblaze B2, Cloudflare R2, AWS S3, WebDAV, Google Drive, OneDrive, **Windows native** | macOS, Linux, Windows (native) | `rclone check` |

---

## Option A: Cloud Sync Folder

Best if you already run iCloud Drive, Dropbox, Google Drive, OneDrive, or Nextcloud on your machine.

1. In **Settings → Cloud Storage Destination**, click the **Cloud Sync Folder** quick-setup preset.
2. Enter the path to a folder inside your synced drive, for example:
   - macOS (iCloud): `~/Library/Mobile Documents/com~apple~CloudDocs/PhotoArchive`
   - Dropbox: `~/Dropbox/PhotoArchive`
   - Linux (Nextcloud): `~/Nextcloud/PhotoArchive`
3. Click **Test Cloud Connection**.

::: tip Keep your archive folder mirrored cleanly
Ensure your sync client is actually allowed to upload the folder (and watch out for "files-on-demand" placeholders if you rely on verifying checksums locally).
:::

---

## Option B: External Drive or Mounted Network Share

Best for offline USB drives, RAID enclosures, or mounted SMB/NFS shares.

1. Plug in the drive or mount your share.
2. In **Settings → Cloud Storage Destination**, click the **External Drive / Share** preset.
3. Enter the mount path:
   - macOS: `/Volumes/PhotoArchive`
   - Linux: `/mnt/PhotoArchive`
   - Windows: `Z:\PhotoArchive`
4. Click **Test Cloud Connection**.

---

## Option C: Remote Server or NAS (SSH + `rsync`)

SSH + `rsync` with key authentication is fast, resumable, and reliable over Wi-Fi. It works with Synology, TrueNAS, QNAP, any Linux server, Hetzner Storage Box, or rsync.net.

### 1. Prepare your remote archive directory

Enable **SSH** and **rsync** on the remote host and create your master archive folder mirroring your library roots (or a flat directory in Single-Root mode):

```text
/path/to/PhotoArchive/
├── Library/
└── Private/
```

### 2. Set up passwordless SSH key login (one time)

::: code-group

```bash [Generate & Copy Key]
# 1. Create a dedicated ed25519 key (skip if you already have one)
ssh-keygen -t ed25519 -f ~/.ssh/id_ed25519

# 2. Copy the public key to your server/NAS (add -p <port> for custom ports)
ssh-copy-id -i ~/.ssh/id_ed25519.pub <user>@<host>
```

```bash [Verify Non-Interactive Login]
# Eridani uses BatchMode=yes, so this must print OK without prompting for a password.
# It also records the server host key in ~/.ssh/known_hosts.
ssh -o BatchMode=yes -i ~/.ssh/id_ed25519 <user>@<host> "echo OK"
```

:::

*(If your server uses a custom SSH port, add `-p <port>` to both commands.)*

### 3. Connect in Eridani Settings

1. Click the **Remote Server / NAS (SSH)** preset.
2. Fill in **Host / IP**, **Port** (default `22`), **Username**, **SSH Key Path** (e.g. `~/.ssh/id_ed25519`), and **Remote Archive Path**.
3. Click **Test Cloud Connection**.

::: tip Synology DSM permissions fix
If `ssh-copy-id` succeeded but `BatchMode=yes` still prompts for a password, Synology DSM often leaves home-directory permissions too open for OpenSSH:

1. In **Control Panel → Terminal & SNMP**, enable **SSH service**.
2. In **Control Panel → File Services → rsync**, enable **rsync service**.
3. Create a master archive shared folder (e.g. `/volume1/PhotoArchive`) separate from `/volume1/photo`.
4. Run once over SSH:
   ```bash
   ssh <user>@<host> "chmod 755 ~ && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
   ```
5. Optionally add a separate **Publish Profile** targeting `/volume1/photo/Published`.
:::

---

## Option D: Object Storage & Cloud Drives via `rclone`

Use `rclone` for Backblaze B2, Cloudflare R2, AWS S3, Wasabi, WebDAV, Google Drive, OneDrive, or native Windows syncing without WSL/Cygwin.

1. Install [`rclone`](https://rclone.org/) and run `rclone config` in your terminal to add your remote.
2. In Eridani **Settings → Cloud Storage Destination**, click the **rclone Remote (S3 / B2 / R2)** preset.
3. Click **Detect Remotes** to pick from your configured remotes, and append your bucket/folder path (for example `b2:my-bucket/PhotoArchive`).
4. Click **Test Cloud Connection**.

---

## Excluding Exports from Cloud Sync

By default, **export subfolders** (like `Exports/` or `Web/`) sync to cold storage right alongside your RAW files and sidecars.

If you prefer to store **only RAW masters and sidecars** in cold storage:

1. Open **Settings → Folder Structure & Subfolder Roles**.
2. Enable **Exclude Export Subfolders from Cloud Sync** (`excludeExportsFromCloudSync`).
3. Save settings.

What changes:

- `rsync`, `rclone`, and sync comparisons ignore export subfolders so albums can report **Synced** even if local exports exist.
- **Safety guard:** When you click **Verify & Offload** on an album that still has local files inside an export subfolder, Eridani **refuses to offload** it so unbacked-up exports are never silently deleted. Move or delete those disposable local exports first (or disable the toggle to back them up).
