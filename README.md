# Eridani Photo Manager

An open-source, folder-first **tiered archive & publishing control plane** with a **cross-platform Rust backend** (macOS, Linux, Windows) and a **React darkroom UI**.

No monolithic catalog database and no editor lock-in — your real folders (single-root or multi-root, any layout up to 6 levels deep) are the single source of truth across **Camera Ingest → Local SSD Working Set → Cold Master Archive → Derived Published Galleries**, with pluggable adapters for **RapidRAW**, **Darktable**, **RawTherapee**, **ART**, and custom CLI editors.

---

## Screenshots

### Unified Photo Archive (Local + Cloud)
Browse your `Work`, `Personal`, and `Analog` roots across your local workspace and cloud storage with at-a-glance sync status pills (*Local only*, *Local edits*, *Cloud edits*, *Conflict*, *Synced*, *Cloud only*).

![Photo Archive Overview](docs/screenshots/albums.png)

### Grouped RAW + JPEG + Sidecar Lightbox
`IMG_0001.DNG`, `IMG_0001.JPG`, RapidRAW's `.rrdata` edit sidecar, and `.xmp` ratings/flags/keywords are grouped into one clean logical shot — with one-click **Open in RapidRAW** and OS-adaptive **Reveal in Finder / Explorer / Files**.

![Lightbox and Grouped Sidecars](docs/screenshots/lightbox.png)

### Camera & SD Card Ingest
Detects connected SD cards (`/Volumes` on macOS, `/media` on Linux, drive letters `D:`–`Z:` on Windows), groups shots by capture date, detects already-imported shots across both local and cloud archives, and builds your `Category/YYYY/YYYYMMDD Album` destination automatically.

![Camera Ingest](docs/screenshots/ingest.png)

### Transparent `rsync` Sync, Conflict Resolution & Safe Offload
Preview exact `rsync` dry-run diffs before moving a byte, resolve 3-way conflicts side-by-side (including XMP keyword merges and `.rrdata` edit diffs), push edits to cloud storage, pull archived shoots back locally, and safely **Verify & Offload** local copies only after a zero-diff `rsync --checksum` verification.

![Cloud Sync with Dry-Run Diff](docs/screenshots/sync.png)

### One-Way Publish Gallery
Keep `Work/` private by default and publish `Personal/` and `Analog/` albums (or only picks / 3★+ / 4★+ / 5★) as resized, metadata-preserving web JPEGs to any local/synced folder or remote SSH target (e.g., Immich, PhotoPrism, Nextcloud, Synology Photos, or a shared delivery folder). Edits saved in RapidRAW `.rrdata` sidecars are rendered headlessly via RapidRAW CLI (with automatic fallback preview when running without the CLI) and tracked incrementally by fingerprint so only changed photos re-render and pruned shots are removed cleanly with `rsync --delete`.

![Publish Gallery](docs/screenshots/publish.png)

---

## Core Design Principles

1. **Filesystem as Source of Truth:** Your folders are your albums. All caches (WebP thumbnails and EXIF summaries in `~/.eridani/cache`) are disposable and rebuildable from disk at any time.
2. **One Logical Photo Unit:** RAW files (`.DNG`, `.ARW`, `.CR3`, `.NEF`, `.RAF`, etc.), companion JPEGs, RapidRAW `.rrdata` sidecars, and `.xmp` metadata travel and display together.
3. **Master Archive vs. Gallery Separation:** Keep one canonical master archive (`PhotoArchive/{Work,Personal,Analog}`) outside gallery app indexing so professional shoots and heavy RAWs stay private and duplicate-free, while the **Publish** tab maintains a derived one-way web-JPEG mirror on an independent local or remote target.
4. **Native Performance, Safe by Default:** Built on Rust (`axum`, `tokio`, `rayon`, SIMD `fast_image_resize`, static C `libwebp`, `kamadak-exif`, and `img-parts` EXIF/ICC metadata preservation). Every `rsync` operation supports dry-run inspection, and offloading an album is blocked unless `rsync --checksum` confirms an identical copy exists in cloud storage.

---

## Quick Start

### Prerequisites
- **Rust 1.80+** (`rustup.rs`) and a C compiler (`xcode-select --install` on macOS, `build-essential` on Linux, MSVC Build Tools on Windows) for static `libwebp`
- **Node.js 20+** (only needed to develop/build the React UI — release builds embed the frontend into a single **~12 MB** LTO-stripped binary including `redb`, `notify`, Brotli/Gzip compression, and static `libwebp`)
- `rsync` and `ssh` (built into macOS & Linux; available via WSL/Git Bash/OpenSSH on Windows)
- [RapidRAW](https://www.getrapidraw.com/) installed at `/Applications/RapidRAW.app` (macOS), `C:\Program Files\RapidRAW\RapidRAW.exe` (Windows), or on `PATH` (Linux)
  - *Recommended:* Enable **Create Missing XMP Files** in RapidRAW settings so ratings, pick/reject flags, and keywords stay readable in Eridani.

### Install & Run
```bash
git clone https://github.com/marijnio/eridani-photo-manager.git
cd eridani-photo-manager
npm install
npm run dev
```

Open **http://127.0.0.1:5173** in your browser.

For a standalone single-binary release (embeds the React UI inside `target/release/eridani-server`):
```bash
npm run build
./target/release/eridani-server --open
```
CLI flags: `--host <ADDR>`, `--port <PORT>` (default `3847`), `--open` (auto-launch browser), `--sandbox` (seed and activate the safe local sandbox on startup), `--version`, `--help`.

### Native Desktop App (Tauri v2)
Eridani also includes an optional **Tauri v2** native desktop wrapper (`apps/desktop/src-tauri`) for macOS, Windows, and Linux with an embedded `eridani-server` on an ephemeral localhost port, system tray icon (Open / Rescan / Quit), and native OS folder/file pickers in **Settings**:
```bash
npm run build
npm run desktop:check
# Or with Tauri CLI installed (cargo install tauri-cli --version '^2'):
cd apps/desktop/src-tauri && cargo tauri build
```
*(Linux build deps: `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf`.)*

On first launch, you can either:
- Click **Launch Safe Local Sandbox** to test every feature against an isolated sample local workspace, simulated cloud archive, published gallery target, and mock SD card in `~/.eridani/sandbox` with zero risk to your real files, or
- Open **Settings** to point Eridani at your real local workspace and cloud storage destination.

---

## Key Features & Optimizations

- **Singleflight Cloud Scan Cache:** Coalesces concurrent SSH `rsync --list-only` requests (30s TTL, auto-invalidated on mutations and manual Rescan) and reuses one snapshot in parallel with `rayon` for Publish status — eliminating N+1 SSH round-trips.
- **Fast RAW Previews & Thumbnail Pipeline:** Direct TIFF/DNG IFD/SubIFD seek-based preview extraction (with linear byte-scan fallback), single-pass SIMD `fast_image_resize` for all pixel formats, bounded-concurrency singleflight WebP encoding, and HTTP `ETag` / `304 Not Modified` caching.
- **Durable Embedded Cache (`redb`):** Crash-safe pure-Rust key-value cache in `~/.eridani/cache/eridani-cache.redb` storing EXIF summaries and persistent offline WebP cover thumbnails so offloaded `Cloud only` albums retain covers.
- **Live Filesystem & Device Watching (`notify` + SSE):** Automatically detects `.rrdata`/`.xmp`/photo changes and mounted SD cards over `GET /api/events` (unbuffered outside Brotli/Gzip `CompressionLayer`), with real-time progress and cancellation for `rsync`, ingest, and publish jobs.
- **Keyboard-First Culling & Virtualized Grid:** Rate (`1`–`5`, `0` clear), Pick (`P`), and Reject (`X`) directly in the Lightbox — atomically updating standard `.xmp` sidecars while preserving existing keywords/titles — and scroll 1,000+ shot albums smoothly via `@tanstack/react-virtual`.
- **Parallel Publishing:** `publish_album` renders pure-Rust JPEGs in parallel via `rayon` and pipelines RapidRAW CLI renders with bounded concurrency.

---

## Cloud Storage Setup

Eridani supports three cloud / secondary storage setups out of the box (configurable in **Settings** with customizable display labels):

### Option A: Cloud Sync Folder (iCloud Drive, Dropbox, Google Drive, OneDrive, Nextcloud)
1. In **Settings**, click the **Cloud Sync Folder** quick-setup preset.
2. Point **Synced Folder Path** at a folder inside your cloud drive (e.g. `~/Dropbox/PhotoArchive` or `~/Library/Mobile Documents/com~apple~CloudDocs/PhotoArchive`).
3. Click **Test Cloud Connection**.

### Option B: External Drive or Mounted Network Share (SMB / NFS)
1. In **Settings**, click the **External Drive / Share** preset.
2. Enter your mounted drive or share path (e.g. `/Volumes/PhotoArchive`, `/mnt/PhotoArchive`, or `Z:\PhotoArchive`).
3. Click **Test Cloud Connection**.

### Option C: Remote Server / NAS (SSH + `rsync`)
SSH + `rsync` with key authentication is faster, more reliable over Wi-Fi, and works with any Linux server, private cloud, storage box (e.g. Hetzner Storage Box, rsync.net), or NAS (Synology, TrueNAS, QNAP):

1. Enable **SSH** and **rsync** on your remote host and create your master archive directory:
   ```text
   /path/to/PhotoArchive/
   ├── Work/
   ├── Personal/
   └── Analog/
   ```
2. Configure passwordless SSH key authentication (one time):
   ```bash
   ssh-keygen -t ed25519 -f ~/.ssh/id_ed25519
   ssh-copy-id -i ~/.ssh/id_ed25519.pub <user>@<host>
   ```
   *(If you use a custom SSH port, add `-p <port>` to `ssh-copy-id` and `ssh` below.)*
   Verify non-interactive login (this also trusts the host key in `~/.ssh/known_hosts`, which Eridani's `BatchMode=yes` requires):
   ```bash
   ssh -o BatchMode=yes -i ~/.ssh/id_ed25519 <user>@<host> "echo OK"
   ```
3. In Eridani **Settings**, click **Remote Server / NAS (SSH)**, enter your host/IP, username, key path (`~/.ssh/id_ed25519`), and remote path, then click **Test Cloud Connection**.

<details>
<summary>Synology DSM specific tips</summary>

1. Open **Control Panel → Terminal & SNMP** and enable **SSH service**.
2. Open **Control Panel → File Services → rsync** and enable **rsync service**.
3. Create your master archive shared folder (e.g. `/volume1/PhotoArchive`) separate from `/volume1/photo`.
4. DSM often creates home directories with permissions that are too open for OpenSSH, causing `authorized_keys` to be silently ignored. Fix once:
   ```bash
   ssh <user>@<host> "chmod 755 ~ && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
   ```
5. Optionally set your **Published Gallery** target to `/volume1/photo/Published` in Settings.

</details>

### Option D: Object Storage & Cloud Drives via `rclone` (S3, Backblaze B2, Cloudflare R2, WebDAV, Google Drive, OneDrive)
1. Install [`rclone`](https://rclone.org/) and configure a remote with `rclone config`.
2. In Eridani **Settings**, click the **rclone Remote (S3 / B2 / R2)** preset.
3. Click **Detect Remotes** to pick an existing remote (e.g. `b2:my-bucket/PhotoArchive`), then **Test Cloud Connection**.
4. Works natively on Windows without WSL/Cygwin `rsync`!

### Named Publish Profiles & Direct Immich Publishing
Configure multiple independent export targets under **Settings → Publish Profiles**:
- **Local / Synced Folder** (e.g. Nextcloud, PhotoPrism, Synology Photos, client delivery folder)
- **Remote Server / NAS (SSH)** (with optional dedicated SSH credentials per profile)
- **Immich API** (direct upload, album creation, fingerprint-based replacement of updated edits, filter pruning, and unpublish cleanup via `x-api-key`)

---

## Architecture

```text
eridani-photo-manager/
├── Cargo.toml                  # Rust workspace manifest (LTO release profile)
├── crates/
│   ├── eridani-core/           # Pure domain crate (scanner, singleflight cache, redb, notify, XMP writer, EXIF, IFD seek, SIMD/WebP, ingest, rsync, publish, sandbox)
│   └── eridani-server/         # Thin Axum 0.8 HTTP + SSE server with Brotli/Gzip, ETag/304, CLI flags, and optional `embed-web`
├── packages/shared/            # Shared TypeScript type definitions matching eridani-core serde models
├── apps/web/                   # React + Vite darkroom UI (virtualized grid, Lightbox culling, live job bar, SSE)
├── apps/desktop/src-tauri/     # Optional Tauri v2 native desktop shell (tray icon, native pickers, embedded server)
└── docs/screenshots/           # UI screenshots
```

## Scripts

| Command | Description |
| --- | --- |
| `npm run dev` | Run Rust Axum API (`:3847`) and Vite UI (`:5173`) concurrently |
| `npm run build` | Build React UI and compile LTO-stripped single-binary release (`target/release/eridani-server`) |
| `npm run start` | Run the embedded release binary (`./target/release/eridani-server` on `:3847`) |
| `npm run test` | Run Rust unit & end-to-end Axum integration tests (`cargo test --workspace`) |
| `npm run typecheck` | Typecheck TS workspaces and run `cargo check --workspace` |
| `npm run desktop:check` | Verify the Tauri v2 native desktop wrapper compiles cleanly |

---

## Roadmap

- **Phase 1 (Done):** Unified Local + Cloud album browser, RAW+JPEG+sidecar grouping, RapidRAW/file-manager integration, SD card ingest with duplicate detection, `rsync` dry-run/push/pull/checksum-verified offload, and Safe Local Sandbox.
- **Phase 2 (Done):** One-way **Publish Gallery** — per-album publish rules (`All non-rejected`, `Picks only`, `3★+` / `4★+` / `5★`), `Work/` hidden and private by default, RapidRAW CLI headless rendering with metadata preservation, deterministic fingerprint stale detection, incremental re-publish, and `rsync --delete` pruning/unpublish.
- **Phase 3 (Done):** Cross-platform **Rust backend** (`eridani-core` + Axum `eridani-server`) with `rayon` parallelism, SIMD `fast_image_resize`, static C `libwebp` thumbnails, `img-parts` EXIF/ICC preservation, single-binary embedded web UI, and macOS/Linux/Windows device & launcher support. Legacy Node server removed.
- **Phase 4 (Done):** **Pass A** (singleflight cloud scan cache, TIFF/DNG IFD seek previews, `redb` cache, thumbnail singleflight/`ETag`/`304`, parallel publishing, Brotli/Gzip, LTO binary, CLI flags), **Pass B** (`notify` + SSE live updates, streaming job progress/cancellation, Lightbox `1`–`5`/`P`/`X` `.xmp` culling, virtualized photo grid, offline cloud covers), and **Pass C** (**Tauri v2** native desktop wrapper with tray icon and native OS pickers).
- **Phase 5 (Done):** **Open-Source Core Generalization** — user-configurable `LibraryRoot`s (single-root or multi-root, 1–6 level folder discovery, per-root `publishByDefault`), pluggable `EditorConfig` adapters (**RapidRAW**, **Darktable**, **RawTherapee**, **ART**, **Generic**, **Custom CLI**) with auto-detection (`GET /api/editors/detect`), generalized JSON/INI/Darktable-XMP sidecar conflict diffing, customizable ingest folder templates, and removal of all legacy NAS/Synology aliases.
- **Phase 6 (Done):** **Ecosystem Connectors** — **`rclone` Archive Backend** (`CloudMode::Rclone` for S3/B2/R2/WebDAV/Google Drive/OneDrive and native Windows sync with checksum-verified offload via `rclone check`), **Named Publish Profiles** with independent presets and root filtering, and direct **Immich API** publishing (album sync, incremental asset replacement, filter pruning, and unpublish cleanup).
