# CLI Flags, Config & Cache

## `eridani-server` CLI Flags

Run `./target/release/eridani-server --help` to see all supported flags:

| Flag | Default | Description |
| --- | --- | --- |
| `--host <ADDR>` | `$HOST` or `127.0.0.1` | Bind address for the HTTP + SSE server |
| `--port <PORT>` | `$PORT` or `3847` | Port to listen on |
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

## Files Inside `~/.eridani/`

All Eridani metadata and caches live under `~/.eridani/` (or `$ERIDANI_HOME`). Your photos themselves stay untouched inside your configured library folders.

```text
~/.eridani/
├── config.json               # Keep: roots, folder rules, cloud target, editor & publish profiles
├── publish-state.json        # Keep: per-profile deterministic publish fingerprints
├── sync-state.redb           # Keep: last-synced baselines for 3-way conflict detection
├── sandbox/                  # Disposable: sample files created by Safe Local Sandbox
└── cache/                    # Disposable: safe to delete anytime; rebuilds from disk
    ├── eridani-cache.redb    # EXIF summaries, offline covers/proxies & search index
    ├── thumbs/               # Cached WebP thumbnails
    ├── publish-staging/      # Temporary rendered JPEGs during publishing
    └── compare-staging/      # Temporary remote sidecars during 3-way conflict diffs
```

### What to Back Up vs. What You Can Delete

- **Worth backing up:** `config.json`, `publish-state.json`, and `sync-state.redb` (losing `publish-state.json` or `sync-state.redb` never loses photos — it simply causes the next publish or conflict check to re-baseline).
- **Safe to delete anytime:** Everything inside `cache/` and `sandbox/`. Eridani rebuilds thumbnails, EXIF summaries, and search indexes automatically on next scan.
