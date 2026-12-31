---
layout: home

hero:
  name: Eridani
  text: SD card to cold storage, without the catalog.
  tagline: Fast, lightweight tooling for ingest, RAW culling, checksum-verified sync, and publishing — built around your existing folders with no lock-in.
  image:
    light: /logo-light.svg
    dark: /logo.svg
    alt: Eridani Photo Manager celestial viewfinder emblem
  actions:
    - theme: brand
      text: Get Started
      link: /guide/getting-started
    - theme: alt
      text: Try the Safe Sandbox
      link: /guide/sandbox
    - theme: alt
      text: View on GitHub
      link: https://github.com/marijnio/eridani-photo-manager

features:
  - title: Multi-Archive & Portable Config
    details: Switch between multiple archives from the startup Launcher or sidebar. Portable settings live in <archive>/.eridani/archive.json so they travel across devices, while secrets and caches stay local.
  - title: Flexible Folder Structures
    details: Keep your existing 1–6 level folder layout above each album. Role-based subfolder rules classify Raw, Exports, and Ignored folders inside albums cleanly.
  - title: Checksum-Verified Offload
    details: Preview dry-run diffs before moving a byte, resolve 3-way sidecar conflicts, and reclaim local SSD space only after rsync --checksum or rclone check passes.
  - title: Bring Your Own RAW Editor
    details: Plug in RapidRAW, Darktable, RawTherapee, ART, or any custom CLI editor — with two-way .xmp ratings, pick/reject flags, and keywords.
  - title: Multi-Target Publishing & Privacy
    details: Keep one canonical master archive and publish resized JPEGs with optional GPS or EXIF stripping (keeping ICC profiles) to local folders, SSH servers, or the Immich API — plus one-off Quick Export.
  - title: Portable Cross-Album Collections
    details: Curate portfolios and client sets across albums inside <archive>/.eridani/collections.json with automatic rename, move, and delete tracking — zero duplicate files.
---

<div class="pipeline-section">
  <h2 class="pipeline-heading">How Eridani Fits Together</h2>
  <p class="pipeline-sub">
    Every workflow moves photos cleanly along one predictable pipeline — your real files stay readable in any file manager at every stage.
  </p>

  <div class="pipeline-grid">
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 1</span>
      <div class="pipeline-title">Camera Ingest</div>
      <div class="pipeline-desc">Copy RAW, JPEG, and camera video files from SD cards with multi-date splitting, SHA-256 verification, optional Raw/ subfolders, and archive-wide duplicate detection.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 2</span>
      <div class="pipeline-title">Local SSD Working Set</div>
      <div class="pipeline-desc">Cull with keyboard shortcuts, color labels, filmstrip, live RGB histogram, full-res 1:1 loupe, side-by-side compare, and safe non-destructive trash.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 3</span>
      <div class="pipeline-title">Cold Master Archive</div>
      <div class="pipeline-desc">Sync to a cloud folder, external drive, NAS (SSH + rsync), or object storage (rclone). Safely offload local copies once checksum-verified.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 4</span>
      <div class="pipeline-title">Collections &amp; Delivery</div>
      <div class="pipeline-desc">Curate cross-album collections, run Quick Export with GPS/EXIF privacy presets, or publish incremental mirrors to folders, SSH targets, or Immich.</div>
    </div>
  </div>

  <div class="home-showcase">
    <img src="./screenshots/albums.png" alt="Eridani Photo Archive Overview showing unified local and cloud albums" />
  </div>
</div>

<div class="pipeline-section">
  <h2 class="pipeline-heading">Which Setup Guide Do I Need?</h2>
  <p class="pipeline-sub">Jump directly to the guide that matches your current step.</p>

| Goal | Start Here |
| --- | --- |
| Explore Eridani safely with sample photos before touching your real library | [Try the Safe Local Sandbox](/guide/sandbox) |
| Understand how existing nested folders, `Raw/`, and `Exports/` behave | [Folder Layouts & Multi-Exports](/setup/folder-structure) |
| Decide between Sync Folder, External Drive, SSH/NAS, or `rclone` | [Cloud & Cold Storage](/setup/cloud-storage) |
| Connect RapidRAW, Darktable, RawTherapee, ART, or Lightroom/Capture One | [RAW Editors & Sidecars](/setup/raw-editors) |
| Curate cross-album portfolios or export resized JPEGs with GPS stripping | [Collections & Quick Export](/workflows/collections-and-export) |
| Set up web galleries, client folders, or direct Immich publishing | [Publish Profiles & Immich](/setup/publish-profiles) |
| Fix an SSH error, offload refusal, or missing album | [Troubleshooting & FAQ](/reference/troubleshooting) |

</div>
