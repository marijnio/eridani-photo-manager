---
layout: home

hero:
  name: Eridani
  text: Your folders are the archive.
  tagline: A folder-first multi-archive manager, RAW culling desk, cloud sync engine, and publishing control plane — no lock-in, no monolithic catalog.
  image:
    src: /logo.svg
    alt: Eridani Photo Manager aperture emblem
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
  - title: Multi-Target Publishing
    details: Keep one canonical master archive and publish resized, metadata-preserving JPEGs to local folders, SSH servers, or directly to the Immich API.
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
      <div class="pipeline-desc">Copy RAW + JPEG pairs from SD cards using customizable date templates, optional Raw/ subfolders, and archive-wide duplicate detection.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 2</span>
      <div class="pipeline-title">Local SSD Working Set</div>
      <div class="pipeline-desc">Browse fast, cull with keyboard shortcuts, inspect multi-exports, compare frames side-by-side, and edit in your preferred RAW editor.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 3</span>
      <div class="pipeline-title">Cold Master Archive</div>
      <div class="pipeline-desc">Sync to a cloud folder, external drive, NAS (SSH + rsync), or object storage (rclone). Safely offload local copies once checksum-verified.</div>
    </div>
    <div class="pipeline-step">
      <span class="pipeline-num">Stage 4</span>
      <div class="pipeline-title">Published Galleries</div>
      <div class="pipeline-desc">Maintain independent one-way web JPEG mirrors for folders, SSH targets, or Immich with fingerprint-based incremental updates.</div>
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
| Set up web galleries, client folders, or direct Immich publishing | [Publish Profiles & Immich](/setup/publish-profiles) |
| Fix an SSH error, offload refusal, or missing album | [Troubleshooting & FAQ](/reference/troubleshooting) |

</div>
