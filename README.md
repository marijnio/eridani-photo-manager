# Eridani Photo Manager

An open-source, folder-first **tiered archive & publishing control plane** with a **cross-platform Rust backend** (macOS, Linux, Windows) and a **React darkroom UI**.

No monolithic catalog database and no editor lock-in — manage **multiple independent photo archives** where each folder carries its own lightweight portable config (`<archive>/.eridani/archive.json`) across devices, while your real folders (single-root or multi-root, any layout up to 6 levels deep) stay the single source of truth across **Camera Ingest → Local SSD Working Set → Cold Master Archive → Derived Published Galleries**, with pluggable adapters for **RapidRAW**, **Darktable**, **RawTherapee**, **ART**, and custom CLI editors.

**[📖 Read the User Manual](https://marijnio.github.io/eridani-photo-manager/)** — Step-by-step setup guides for multi-archive management, folder structures, multi-exports, cloud storage (Sync Folder / Drive / SSH+NAS / `rclone`), RAW editors, Publish Profiles (including Immich), and troubleshooting.

---

## Screenshots

### Unified Photo Archive (Local + Cloud)
Browse your configurable library roots (single-root or multi-root) across your local workspace and cold archive with at-a-glance sync status pills (*Local only*, *Local edits*, *Cloud edits*, *Conflict*, *Synced*, *Cloud only*) and persistent offline cover thumbnails even after offloading.

![Photo Archive Overview](docs/screenshots/albums.png)

### Grouped RAW + JPEG + Sidecar Lightbox
RAW files (`.DNG`, `.ARW`, `.CR3`, `.NEF`, `.RAF`, etc.), companion JPEGs, editor sidecars (`.rrdata`, `.pp3`, `.arp`), and `.xmp` ratings/flags/keywords are grouped into one clean logical shot — with keyboard-first `.xmp` culling (`1`–`5`, `P`, `X`), inline keyword editing, 100% loupe zoom/pan (`Z`), one-click launch in your configured RAW editor, and OS-adaptive **Reveal in Finder / Explorer / Files**.

![Lightbox and Grouped Sidecars](docs/screenshots/lightbox.png)

### Side-by-Side Lightbox Compare & Loupe
Compare two shots side-by-side (`C`, `S` to swap) with synchronized zoom and pan to pick the sharpest frame and cull faster across bursts.

![Side-by-Side Lightbox Compare](docs/screenshots/compare.png)

### Cross-Album Faceted Search (`⌘K`)
Search instantaneously across filenames, albums, keywords, titles, captions, cameras, ratings, pick flags, and media types — including offloaded *Cloud only* shoots backed by cached offline proxies and metadata in the rebuildable `redb` index.

![Cross-Album Faceted Search](docs/screenshots/search.png)

### Camera & SD Card Ingest
Detects connected SD cards (`/Volumes` on macOS, `/media` on Linux, drive letters `D:`–`Z:` on Windows), groups shots by capture date, detects already-imported shots across both local and cloud archives, and builds destinations using your customizable folder template.

![Camera Ingest](docs/screenshots/ingest.png)

### Transparent `rsync` & `rclone` Sync, Conflict Resolution & Safe Offload
Preview exact dry-run diffs before moving a byte, resolve 3-way conflicts side-by-side (including `.xmp` keyword merges and JSON/INI/Darktable-XMP sidecar diffs), push edits to cold storage, pull archived shoots back locally, and safely **Verify & Offload** local copies only after a zero-diff `rsync --checksum` or `rclone check` verification.

![Cloud Sync with Dry-Run Diff](docs/screenshots/sync.png)

### Storage & Safe Disk Reclamation
Monitor local SSD footprint, cold-storage archive totals, and local cache size across each library root. Filter safely reclaimable *Synced* albums by size or age and run checksum-verified batch offload while preserving offline cover thumbnails and photo proxies.

![Storage and Safe Disk Reclamation](docs/screenshots/storage.png)

### Named Publish Profiles & Direct Immich Publishing
Keep private roots excluded by default (`publishByDefault: false`) and publish selected albums (all non-rejected, picks only, or `3★+` / `4★+` / `5★`) as resized, metadata-preserving web JPEGs to multiple independent targets — local/synced folders, remote SSH servers, or directly to the **Immich API**. Edits are rendered headlessly via your editor CLI (with automatic preview fallback) and tracked incrementally by fingerprint so only changed photos re-render and pruned shots are cleaned up automatically.

![Publish Gallery](docs/screenshots/publish.png)

### Flexible Configuration: Roots, Editors, `rclone` & Publish Profiles
Configure single-root or multi-root libraries, auto-detect installed RAW editors, connect `rsync`/SSH or `rclone` remotes, and manage named publish profiles (Local Folder, SSH, or Immich API) with live target connection testing. Scope badges clearly separate **Saved in Archive** settings (portable inside `<archive>/.eridani/archive.json`) from **This Device Only** overrides and secrets.

![Settings and Publish Profiles](docs/screenshots/settings.png)

---

## Core Design Principles

1. **Filesystem as Source of Truth:** Your folders are your albums. All per-archive caches (WebP thumbnails and EXIF summaries in `~/.eridani/archives/<archive-id>/cache/`) are disposable and rebuildable from disk at any time.
2. **Multi-Archive & Portable Across Devices:** Switch between multiple independent archives from the startup **Archive Launcher** or sidebar **Archive Switcher**. Portable archive settings (`roots`, `folderRules`, ingest templates, and non-secret cloud/publish definitions) live in `<archive>/.eridani/archive.json`, while API keys, local paths, sync baselines, and caches stay isolated per archive in `~/.eridani/archives/<archive-id>/`.
3. **One Logical Photo Unit:** RAW files (`.DNG`, `.ARW`, `.CR3`, `.NEF`, `.RAF`, etc.), companion JPEGs, editor sidecars (`.rrdata`, `.pp3`, `.arp`), and `.xmp` metadata travel and display together.
4. **Master Archive vs. Gallery Separation:** Keep one canonical master archive outside gallery app indexing so private shoots and heavy RAWs stay safe and duplicate-free, while independent named **Publish Profiles** maintain derived one-way mirrors on local folders, SSH targets, or Immich.
5. **Native Performance, Safe by Default:** Built on Rust (`axum`, `tokio`, `rayon`, SIMD `fast_image_resize`, static C `libwebp`, `kamadak-exif`, and `img-parts` EXIF/ICC metadata preservation). Every `rsync` and `rclone` operation supports dry-run inspection, and offloading an album is blocked unless `rsync --checksum` or `rclone check` confirms an identical copy exists in your archive.

---

## Quick Start

### Prerequisites
- **Rust 1.80+** (`rustup.rs`) and a C compiler (`xcode-select --install` on macOS, `build-essential` on Linux, MSVC Build Tools on Windows) for static `libwebp`
- **Node.js 20+** (only needed to develop/build the React UI — release builds embed the frontend into a single **~12 MB** LTO-stripped binary including `redb`, `notify`, Brotli/Gzip compression, and static `libwebp`)
- `rsync` and `ssh` (built into macOS & Linux; available via WSL/Git Bash/OpenSSH on Windows) **or** [`rclone`](https://rclone.org/) (works natively on Windows without WSL/Cygwin)
- *(Optional)* A pluggable RAW editor — **RapidRAW**, **Darktable**, **RawTherapee**, **ART**, **Generic**, or any **Custom CLI** editor (auto-detected via **Settings → Detect Editors**)
  - *Recommended:* Enable XMP sidecar creation in your editor so ratings, pick/reject flags, and keywords stay readable and editable in Eridani.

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
CLI flags: `--host <ADDR>`, `--port <PORT>` (default `3847`), `--archive <PATH>` (open a specific archive folder directly on startup), `--open` (auto-launch browser), `--sandbox` (seed and activate the safe local sandbox on startup), `--version`, `--help`.

### Native Desktop App (Tauri v2)
Eridani also includes an optional **Tauri v2** native desktop wrapper (`apps/desktop/src-tauri`) for macOS, Windows, and Linux with an embedded `eridani-server` on an ephemeral localhost port, system tray icon (Open / Rescan / Quit), and native OS folder/file pickers in **Settings** and the **Archive Launcher**:
```bash
npm run build
npm run desktop:check
# Or with Tauri CLI installed (cargo install tauri-cli --version '^2'):
cd apps/desktop/src-tauri && cargo tauri build
```
*(Linux build deps: `libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf`.)*

On startup, the **Archive Launcher** lets you:
- Open or initialize any photo archive folder (saving portable settings in `<archive>/.eridani/archive.json` so you can manage the same archive across multiple devices),
- Switch between pinned/recent archives (or enable **Automatically open my last archive on startup**), or
- Click **Launch Safe Local Sandbox** to test every feature against an isolated sample archive inside `~/.eridani/sandbox` with zero risk to your real files or other archives.

---

## Key Features & Optimizations

- **Multi-Archive Management & Portable Settings:** Manage multiple independent photo archives from the startup **Archive Launcher** or sidebar **Archive Switcher** (with `--archive <PATH>` CLI support). Portable archive definitions travel in `<archive>/.eridani/archive.json` while API keys, local paths, sync baselines, and caches stay isolated per archive in `~/.eridani/archives/<archive-id>/`.
- **Singleflight Cloud Scan Cache:** Coalesces concurrent SSH `rsync --list-only` and `rclone lsjson` requests (30s TTL, auto-invalidated on mutations and manual Rescan) and reuses one snapshot in parallel with `rayon` for Publish status — eliminating N+1 round-trips.
- **Fast RAW Previews & Thumbnail Pipeline:** Direct TIFF/DNG IFD/SubIFD seek-based preview extraction (with linear byte-scan fallback), single-pass SIMD `fast_image_resize` for all pixel formats, bounded-concurrency singleflight WebP encoding, and HTTP `ETag` / `304 Not Modified` caching.
- **Durable Embedded Cache (`redb`):** Crash-safe pure-Rust key-value cache in `~/.eridani/archives/<archive-id>/cache/eridani-cache.redb` storing EXIF summaries, persistent offline WebP cover thumbnails, photo-level offline proxies (with preserved EXIF/XMP metadata), and a rebuildable cross-album search index.
- **Cross-Album Search & Disk Reclamation:** Instant faceted search (`⌘K` / **Search** tab) across filenames, keywords, titles, captions, cameras, ratings, flags, and media types; plus a **Storage** dashboard showing per-root disk usage, reclaimable synced albums, and checksum-verified batch offload.
- **Live Filesystem & Device Watching (`notify` + SSE):** Automatically detects sidecar/photo changes and mounted SD cards over `GET /api/events` (unbuffered outside Brotli/Gzip `CompressionLayer`), with real-time progress and cancellation for sync, ingest, and publish jobs.
- **Keyboard-First Culling, Compare, Loupe & Batch Editing:** Rate (`1`–`5`, `0` clear), Pick (`P`), Reject (`X`), toggle 100% loupe zoom & pan (`Z` / wheel / drag / `R`), compare shots side-by-side (`C`, `S` to swap, synced zoom/pan), play companion/standalone videos via HTTP `Range` streaming, edit inline keywords, and batch-update metadata across multi-selected shots in the virtualized grid.
- **Parallel Publishing:** `publish_album` renders pure-Rust JPEGs in parallel via `rayon` and pipelines editor CLI renders with bounded concurrency.

---

## Cloud Storage Setup

Eridani supports four cloud / secondary storage setups out of the box (configurable in **Settings** with customizable display labels):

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

1. Enable **SSH** and **rsync** on your remote host and create your master archive directory matching your configured library roots (or a single flat folder for single-root mode):
   ```text
   /path/to/PhotoArchive/
   ├── Personal/
   ├── Client Work/
   └── Film/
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
5. Optionally add a **Publish Profile** targeting `/volume1/photo/Published` in Settings.

</details>

### Option D: Object Storage & Cloud Drives via `rclone` (S3, Backblaze B2, Cloudflare R2, WebDAV, Google Drive, OneDrive)
1. Install [`rclone`](https://rclone.org/) and configure a remote with `rclone config`.
2. In Eridani **Settings**, click the **rclone Remote (S3 / B2 / R2)** preset.
3. Click **Detect Remotes** to pick an existing remote (e.g. `b2:my-bucket/PhotoArchive`), then **Test Cloud Connection**.
4. Works natively on Windows without WSL/Cygwin `rsync`!

---

## Publish Profiles & Immich

Configure multiple independent export targets under **Settings → Publish Profiles**, each with its own resize edge, JPEG quality, default rating/pick filter, and root inclusion list:

- **Local / Synced Folder:** Export one-way web JPEGs to any local or cloud-synced directory (e.g. Nextcloud, PhotoPrism, Synology Photos, or a client delivery folder).
- **Remote Server / NAS (SSH):** Sync published JPEGs directly over SSH with optional per-profile SSH host, user, port, and key path overrides.
- **Immich API:** Publish directly to your Immich server using an API key (`x-api-key`) and album naming template (e.g. `{datePrefix} {title}`). Supports connection testing, automatic album creation, fingerprint-based replacement of updated edits, filter pruning, and remote cleanup on unpublish.

---

## Architecture

```text
eridani-photo-manager/
├── Cargo.toml                  # Rust workspace manifest (LTO release profile)
├── crates/
│   ├── eridani-core/           # Pure domain crate (scanner, editors, rclone, immich, sync_compare, storage, search, singleflight cache, redb, notify, XMP writer, EXIF, IFD seek, SIMD/WebP, ingest, rsync, publish, sandbox)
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
| `npm run docs:dev` | Run the VitePress User Manual locally on `:5174` with live reload |
| `npm run docs:build` | Build the static User Manual (`docs/.vitepress/dist/`) for GitHub Pages |

---

## Roadmap

- **Phase 1 (Done):** Unified Local + Cloud album browser, RAW+JPEG+sidecar grouping, editor/file-manager integration, SD card ingest with duplicate detection, `rsync` dry-run/push/pull/checksum-verified offload, and Safe Local Sandbox.
- **Phase 2 (Done):** One-way **Publish Gallery** — per-album publish rules (`All non-rejected`, `Picks only`, `3★+` / `4★+` / `5★`), private roots excluded by default, headless RAW rendering with metadata preservation, deterministic fingerprint stale detection, incremental re-publish, and `rsync --delete` pruning/unpublish.
- **Phase 3 (Done):** Cross-platform **Rust backend** (`eridani-core` + Axum `eridani-server`) with `rayon` parallelism, SIMD `fast_image_resize`, static C `libwebp` thumbnails, `img-parts` EXIF/ICC preservation, single-binary embedded web UI, and macOS/Linux/Windows device & launcher support. Legacy Node server removed.
- **Phase 4 (Done):** **Pass A** (singleflight cloud scan cache, TIFF/DNG IFD seek previews, `redb` cache, thumbnail singleflight/`ETag`/`304`, parallel publishing, Brotli/Gzip, LTO binary, CLI flags), **Pass B** (`notify` + SSE live updates, streaming job progress/cancellation, Lightbox `1`–`5`/`P`/`X` `.xmp` culling, virtualized photo grid, offline cloud covers), and **Pass C** (**Tauri v2** native desktop wrapper with tray icon and native OS pickers).
- **Phase 5 (Done):** **Open-Source Core Generalization** — user-configurable `LibraryRoot`s (single-root or multi-root, 1–6 level folder discovery, per-root `publishByDefault`), pluggable `EditorConfig` adapters (**RapidRAW**, **Darktable**, **RawTherapee**, **ART**, **Generic**, **Custom CLI**) with auto-detection (`GET /api/editors/detect`), generalized JSON/INI/Darktable-XMP sidecar conflict diffing, customizable ingest folder templates, and removal of all legacy NAS/Synology aliases.
- **Phase 6 (Done):** **Ecosystem Connectors** — **`rclone` Archive Backend** (`CloudMode::Rclone` for S3/B2/R2/WebDAV/Google Drive/OneDrive and native Windows sync with checksum-verified offload via `rclone check`), **Named Publish Profiles** with independent presets and root filtering, and direct **Immich API** publishing (album sync, incremental asset replacement, filter pruning, and unpublish cleanup).
- **Phase 7 (Done):** **Tiered Archive UX & Power-User Tools** — offline photo-level WebP proxies & preserved EXIF/XMP metadata in `redb`, disk reclamation dashboard (**Storage** tab + batch checksum-verified offload), rebuildable cross-album search index (**Search** tab, `⌘K`), Lightbox side-by-side compare (`C`) & 100% loupe zoom/pan (`Z`), batch metadata/keyword editing, and video companion/standalone playback with HTTP `Range` streaming.
- **Phase 8 (Done):** **Multi-Archive & Portable Per-Archive Configuration** — startup **Archive Launcher** (with pinned/recent archives, native/web folder browser, auto-detected root suggestions, and optional auto-open), sidebar **Archive Switcher**, `--archive <PATH>` CLI flag, portable `<archive>/.eridani/archive.json` for cross-device workflows, isolated per-archive secrets/state/caches under `~/.eridani/archives/<archive-id>/`, and automatic v1 → v2 config migration.
