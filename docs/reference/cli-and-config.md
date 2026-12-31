# CLI Flags, Config & Cache

## `eridani-server` CLI Flags

Run `./target/release/eridani-server --help` to see all supported flags:

| Flag | Default | Description |
| --- | --- | --- |
| `--host <ADDR>` | `$HOST` or `127.0.0.1` | Bind address for the HTTP + SSE server |
| `--port <PORT>` | `$PORT` or `3847` | Port to listen on |
| `--archive <PATH>` | — | Open a specific photo archive folder directly on startup |
| `--open` | Off | Automatically launch Eridani in your default browser |
| `--sandbox` | Off | Initialize and activate the Safe Local Sandbox on startup |
| `-V`, `--version` | — | Print server version |
| `-h`, `--help` | — | Print usage information |

## Environment Variables

| Variable | Description |
| --- | --- |
| `HOST` | Overrides default bind address when `--host` is not passed |
| `PORT` | Overrides default port when `--port` is not passed |
| `ERIDANI_HOME` | Moves Eridani's config, state, and cache directory (default: `~/.eridani`) |

## Two-Layer Multi-Archive Configuration

Eridani separates **portable archive settings** (saved inside each archive folder so they travel across devices via external drives, NAS/SMB shares, Syncthing, iCloud, Dropbox, etc.) from **machine-local state & secrets** (kept strictly on this device under `~/.eridani/`).

### 1. Inside Each Archive Folder (`<archive>/.eridani/`)

```text
<archive-folder>/
├── .eridani/
│   ├── archive.json          # Portable: archiveId (UUID), name, roots, folderRules,
│   │                         #           ingest templates, non-secret cloud & publish defs
│   ├── album-covers.json     # Portable: custom cover photo ID per album
│   ├── collections.json      # Portable: cross-album portfolio & client collections
│   └── trash/<batch>/        # Safe non-destructive trash for deleted photo units
└── <your photo folders & sidecars>
```

Secrets (such as Immich API keys) and machine-specific paths (`cloudLocalPath`, `cloudSshKeyPath`, `cloudRcloneBin`, editor app paths, and publish profile local paths) are **never** written into `<archive>/.eridani/archive.json`.

### 2. Inside `~/.eridani/` (or `$ERIDANI_HOME`)

```text
~/.eridani/
├── config.json               # Machine-global (v2): editor, extraDevicePaths,
│                             #   autoOpenLastArchive, activeArchivePath, recentArchives[]
├── sandbox/                  # Disposable: sample files created by Safe Local Sandbox
└── archives/
    └── <archive-id>/         # Isolated per archive UUID (never collides across archives)
        ├── local-overrides.json  # Keep (0600): device paths, SSH key path & API keys
        ├── publish-state.json    # Keep: per-profile deterministic publish fingerprints
        ├── sync-state.redb       # Keep: last-synced baselines for 3-way conflict detection
        └── cache/                # Disposable: safe to delete anytime; rebuilds from disk
            ├── eridani-cache.redb    # EXIF summaries, offline covers/proxies & search index
            ├── thumbs/               # Cached WebP thumbnails
            ├── publish-staging/      # Temporary rendered JPEGs during publishing
            └── compare-staging/      # Temporary remote sidecars during 3-way conflict diffs
```

### What to Back Up vs. What You Can Delete

- **Worth backing up:** `<archive>/.eridani/archive.json`, `~/.eridani/config.json`, and each archive's `local-overrides.json`, `publish-state.json`, and `sync-state.redb` (losing `publish-state.json` or `sync-state.redb` never loses photos — it simply causes the next publish or conflict check to re-baseline).
- **Safe to delete anytime:** Everything inside `cache/` and `sandbox/`. Eridani rebuilds thumbnails, EXIF summaries, and search indexes automatically on next scan.
