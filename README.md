# Eridani Photo Manager

A lightweight, folder-first local photo manager with a **cross-platform Rust backend** (macOS, Linux, Windows) and a **React darkroom UI**, designed around **RapidRAW** and a **Synology NAS**.

No monolithic Lightroom catalog database — your real folders (`Work / Personal / Analog → YYYY → YYYYMMDD Album`) are the single source of truth.

---

## Screenshots

### Unified Photo Archive (Mac + Synology NAS)
Browse your `Work`, `Personal`, and `Analog` roots across your local workspace and Synology NAS with at-a-glance sync status pills (*Local only*, *Edits pending*, *Synced*, *NAS only*).

![Photo Archive Overview](docs/screenshots/albums.png)

### Grouped RAW + JPEG + Sidecar Lightbox
`IMG_0001.DNG`, `IMG_0001.JPG`, RapidRAW's `.rrdata` edit sidecar, and `.xmp` ratings/flags/keywords are grouped into one clean logical shot — with one-click **Open in RapidRAW** and **Reveal in Finder / Explorer**.

![Lightbox and Grouped Sidecars](docs/screenshots/lightbox.png)

### Camera & SD Card Ingest
Detects connected SD cards (`/Volumes` on macOS, `/media` on Linux, drive letters `D:`–`Z:` on Windows), groups shots by capture date, detects already-imported shots across both local and NAS archives, and builds your `Category/YYYY/YYYYMMDD Album` destination automatically.

![Camera Ingest](docs/screenshots/ingest.png)

### Transparent `rsync` Sync & Safe Offload
Preview exact `rsync` dry-run diffs before moving a byte, push new shoots or `.rrdata` edits to your Synology NAS over SSH, pull archived shoots back locally, and safely **Verify & Offload** local copies only after a zero-diff `rsync --checksum` verification.

![Synology NAS Sync with Dry-Run Diff](docs/screenshots/sync.png)

### One-Way Publish to Synology Photos
Keep `Work/` private by default and publish `Personal/` and `Analog/` albums (or only picks / 3★+ / 4★+ / 5★) as resized, metadata-preserving web JPEGs to `/volume1/photo/Published`. Edits saved in RapidRAW `.rrdata` sidecars are rendered headlessly via RapidRAW CLI (with automatic fallback preview when running without the CLI) and tracked incrementally by fingerprint so only changed photos re-render and pruned shots are removed cleanly with `rsync --delete`.

![Publish to Synology Photos](docs/screenshots/publish.png)

---

## Core Design Principles

1. **Filesystem as Source of Truth:** Your folders are your albums. All caches (WebP thumbnails and EXIF summaries in `~/.eridani/cache`) are disposable and rebuildable from disk at any time.
2. **One Logical Photo Unit:** RAW files (`.DNG`, `.ARW`, `.CR3`, `.NEF`, `.RAF`, etc.), companion JPEGs, RapidRAW `.rrdata` sidecars, and `.xmp` metadata travel and display together.
3. **Master Archive vs. Gallery Separation:** Keep one canonical master archive (`PhotoArchive/{Work,Personal,Analog}`) outside Synology Photos indexing so professional shoots and heavy RAWs stay private and duplicate-free, while the **Publish** tab maintains a derived one-way web-JPEG mirror in `/volume1/photo/Published`.
4. **Native Performance, Safe by Default:** Built on Rust (`axum`, `tokio`, `rayon`, SIMD `fast_image_resize`, static C `libwebp`, `kamadak-exif`, and `img-parts` EXIF/ICC metadata preservation). Every `rsync` operation supports dry-run inspection, and offloading an album is blocked unless `rsync --checksum` confirms an identical copy exists on the NAS.

---

## Quick Start

### Prerequisites
- **Rust 1.80+** (`rustup.rs`) and a C compiler (`xcode-select --install` on macOS, `build-essential` on Linux, MSVC Build Tools on Windows) for static `libwebp`
- **Node.js 20+** (only needed to develop/build the React UI — release builds embed the frontend into a single **~14 MB** binary)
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
npm run start
```
Then open **http://127.0.0.1:3847**.

On first launch, you can either:
- Click **Launch Safe Local Sandbox** to test every feature against an isolated mock archive, mock NAS, mock Synology Photos target, and mock Leica SD card in `~/.eridani/sandbox` with zero risk to your real files, or
- Open **Settings** to point Eridani at your real local archive and Synology NAS.

---

## Synology NAS Setup (SSH + `rsync`)

SSH + `rsync` with key authentication is faster, more reliable over Wi-Fi, and cleaner than mounted SMB shares:

1. In Synology DSM, open **Control Panel → Terminal & SNMP** and enable **SSH service**.
2. Open **Control Panel → File Services → rsync** and enable **rsync service**.
3. Create your master archive shared folder (separate from `/volume1/photo`), e.g.:
   ```text
   /volume1/PhotoArchive/
   ├── Work/
   ├── Personal/
   └── Analog/
   ```
4. Configure passwordless SSH key authentication (one time):
   ```bash
   ssh-keygen -t ed25519 -f ~/.ssh/id_ed25519
   ssh-copy-id -i ~/.ssh/id_ed25519.pub <nas-user>@<nas-ip>
   ```
   *(If you use a custom SSH port in DSM, add `-p <port>` to `ssh-copy-id` and `ssh` below.)*

   Synology DSM often creates home directories with permissions that are too open for OpenSSH, causing `authorized_keys` to be silently ignored (`Permission denied (publickey,password)`). Fix the permissions on the NAS once and verify non-interactive login:
   ```bash
   ssh <nas-user>@<nas-ip> "chmod 755 ~ && chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
   ssh -o BatchMode=yes -i ~/.ssh/id_ed25519 <nas-user>@<nas-ip> "echo OK"
   ```
   *(This also trusts the NAS host key in `~/.ssh/known_hosts`, which Eridani's non-interactive `BatchMode=yes` connection requires. If you added a passphrase to your key, load it with `ssh-add --apple-use-keychain ~/.ssh/id_ed25519`.)*
5. In Eridani **Settings**, select **SSH + rsync**, enter your Synology host/IP, username, key path (`~/.ssh/id_ed25519`), and remote path (`/volume1/PhotoArchive`), then click **Test NAS Connection**.

*(Prefer SMB or a local external drive? Switch NAS mode to **Local / Mounted Share** in Settings and enter `/Volumes/PhotoArchive`.)*

---

## Architecture

```text
eridani-photo-manager/
├── Cargo.toml                  # Rust workspace manifest
├── crates/
│   ├── eridani-core/           # Pure domain crate (scanner, XMP, EXIF, DNG preview, SIMD/WebP, ingest, rsync, publish, sandbox)
│   └── eridani-server/         # Thin Axum 0.8 HTTP server with optional `embed-web` single-binary assets
├── packages/shared/            # Shared TypeScript type definitions matching eridani-core serde models
├── apps/web/                   # React + Vite + Vanilla CSS darkroom web UI
└── docs/screenshots/           # UI screenshots
```

## Scripts

| Command | Description |
| --- | --- |
| `npm run dev` | Run Rust Axum API (`:3847`) and Vite UI (`:5173`) concurrently |
| `npm run build` | Build React UI and compile single-binary release (`cargo build --release -p eridani-server --features embed-web`) |
| `npm run start` | Run the embedded release binary (`./target/release/eridani-server` on `:3847`) |
| `npm run test` | Run Rust unit & end-to-end Axum integration tests (`cargo test --workspace`) |
| `npm run typecheck` | Typecheck TS workspaces and run `cargo check --workspace` |

---

## Roadmap

- **Phase 1 (Done):** Unified Local + NAS album browser, RAW+JPEG+sidecar grouping, RapidRAW/Finder integration, SD card ingest with duplicate detection, `rsync` dry-run/push/pull/checksum-verified offload, and Safe Local Sandbox.
- **Phase 2 (Done):** One-way **Publish to Synology Photos** — per-album publish rules (`All non-rejected`, `Picks only`, `3★+` / `4★+` / `5★`), `Work/` hidden and private by default, RapidRAW CLI headless rendering with metadata preservation, deterministic fingerprint stale detection, incremental re-publish, and `rsync --delete` pruning/unpublish.
- **Phase 3 (Done):** Cross-platform **Rust backend** (`eridani-core` + Axum `eridani-server`) with `rayon` parallelism, SIMD `fast_image_resize`, static C `libwebp` thumbnails, `img-parts` EXIF/ICC preservation, single-binary embedded web UI, and macOS/Linux/Windows device & launcher support. Legacy Node server removed.
- **Next (Optional):** Wrap `eridani-core` + `apps/web` in a **Tauri v2** native desktop shell for macOS, Windows, and Linux.
