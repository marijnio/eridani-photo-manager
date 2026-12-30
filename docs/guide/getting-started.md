# Installation & First Launch

Eridani runs as a lightweight cross-platform Rust server (`eridani-server`) with an embedded React darkroom UI, or as an optional native **Tauri v2** desktop app on macOS, Linux, and Windows.

## Prerequisites

Choose your operating system below to install the required build tools.

::: code-group

```bash [macOS]
# C compiler & CLI tools (needed for static libwebp)
xcode-select --install

# Rust 1.80+
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Node.js 20+ (only needed to build/develop the React UI)
brew install node

# Optional: rclone if backing up to S3 / B2 / R2 / Google Drive / OneDrive
brew install rclone
```

```bash [Linux (Ubuntu / Debian)]
# C compiler & build tools (needed for static libwebp)
sudo apt-get update
sudo apt-get install -y build-essential curl git rsync openssh-client

# Rust 1.80+
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Node.js 20+ (only needed to build/develop the React UI)
curl -fsSL https://deb.nodesource.com/setup_22.x | sudo -E bash -
sudo apt-get install -y nodejs

# Optional: rclone for S3 / B2 / R2 / WebDAV / Cloud Drives
sudo apt-get install -y rclone
```

```powershell [Windows]
# Install MSVC Build Tools (C++ desktop workload) for static libwebp:
# https://visualstudio.microsoft.com/visual-cpp-build-tools/

# Rust 1.80+ (via rustup-init.exe from https://rustup.rs)
winget install Rustlang.Rustup

# Node.js 20+
winget install OpenJS.NodeJS.LTS

# Recommended on Windows: rclone works natively without WSL or Cygwin
winget install Rclone.Rclone
```

:::

::: tip Optional RAW editor
Install **RapidRAW**, **Darktable**, **RawTherapee**, **ART**, or keep using Lightroom / Capture One / DxO. Eridani auto-detects installed editors via **Settings → RAW Editor & Sidecars → Detect Installed**. See [RAW Editors & Sidecars](/setup/raw-editors) for details.
:::

## Choose How to Run Eridani

Clone the repository first:

```bash
git clone https://github.com/marijnio/eridani-photo-manager.git
cd eridani-photo-manager
npm install
```

### Option 1: Standalone Single Binary (Recommended for Daily Use)

Build the React UI and bundle it into a single ~12 MB LTO-stripped Rust binary (`target/release/eridani-server`):

```bash
npm run build
./target/release/eridani-server --open
```

By default, the server listens on `http://127.0.0.1:3847` and `--open` launches it automatically in your default browser. See [CLI Flags, Config & Cache](/reference/cli-and-config) for `--host`, `--port`, `--archive`, and `--sandbox`.

### Option 2: Development Mode

Run the Rust Axum API (`:3847`) and Vite UI (`:5173`) concurrently with live reload:

```bash
npm run dev
```

Open **http://127.0.0.1:5173** in your browser.

### Option 3: Native Desktop App (Tauri v2)

Eridani includes an optional Tauri v2 desktop wrapper (`apps/desktop/src-tauri`) with an embedded `eridani-server`, system tray icon (**Open / Rescan / Quit**), and native OS folder/file pickers in **Settings** and the **Archive Launcher**.

```bash
# On Linux, install WebKit/GTK build dependencies first:
# sudo apt-get install -y libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev patchelf

npm run build
npm run desktop:check

# Build an installable bundle (requires cargo install tauri-cli --version '^2'):
cd apps/desktop/src-tauri && cargo tauri build
```

## Choosing & Switching Archives

On startup, Eridani opens the **Archive Launcher** so you can manage more than one archive without overwriting global settings:

- **Open an existing archive:** Pick any folder containing `.eridani/archive.json` (via the native OS picker in Tauri, the built-in Folder Browser in Web mode, or a direct path) and Eridani loads its portable settings automatically — even on a new device.
- **Initialize a new folder:** Pick any photo folder without `.eridani/archive.json`; Eridani inspects top-level subfolders to suggest **Single-Root** or **Multi-Root** mode and saves portable settings cleanly inside `<archive>/.eridani/archive.json`.
- **Switch anytime:** Use the **Archive Switcher** dropdown directly below the Eridani logo in the sidebar (or **Settings → Switch Archive…**) to jump between pinned/recent archives or open a new folder.
- **Optional auto-open:** Check **Automatically open my last archive on startup** in the Archive Launcher (or **Settings → Local Workspace**) to skip the launcher when your last folder is mounted. You can also bypass the launcher for a single session with `--archive <PATH>`.

## Five-Step First-Launch Checklist

Follow this order the first time you open Eridani to keep setup calm and predictable:

1. **Test in Sandbox first** — Click **Launch Safe Local Sandbox** in the Archive Launcher (or start with `--sandbox`) so you can click around sample albums without touching real photos or other archives. See [Safe Local Sandbox](/guide/sandbox).
2. **Pick or initialize your Archive Folder** — Use the **Archive Launcher** (or **Settings → Switch Archive…**) to open your photo folder, choose Multi-Root or Single-Root, and verify your subfolder rules match how you organize `Raw/` and `Exports/`. See [Folder Layouts & Multi-Exports](/setup/folder-structure).
3. **Connect Cloud / Cold Storage** — Choose Sync Folder, External Drive, SSH + `rsync`, or `rclone`, then click **Test Cloud Connection**. See [Cloud & Cold Storage](/setup/cloud-storage).
4. **Detect your RAW Editor** — Click **Detect Installed** in **Settings → RAW Editor & Sidecars** and enable `.xmp` sidecar files in your editor. See [RAW Editors & Sidecars](/setup/raw-editors).
5. **Add a Publish Profile (Optional)** — Configure a local folder, remote SSH gallery, or Immich API target under **Settings → Publish Profiles**. See [Publish Profiles & Immich](/setup/publish-profiles).
