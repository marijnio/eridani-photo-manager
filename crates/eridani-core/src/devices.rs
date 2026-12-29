use crate::models::{AppConfig, IngestDevice, IngestDeviceKind};
use sha1::{Digest, Sha1};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[cfg(target_os = "macos")]
const IGNORED_MACOS_VOLUMES: &[&str] = &[
    "Macintosh HD",
    "Macintosh HD - Data",
    "Preboot",
    "Recovery",
    "VM",
    "Update",
    "Time Machine Backups",
    "com.apple.TimeMachine.localsnapshots",
];

fn make_device_id(mount_path: &Path) -> String {
    let abs = std::path::absolute(mount_path).unwrap_or_else(|_| mount_path.to_path_buf());
    let mut hasher = Sha1::new();
    hasher.update(abs.to_string_lossy().as_bytes());
    hex::encode(hasher.finalize())[..12].to_string()
}

fn has_dcim_directory(dir: &Path) -> bool {
    dir.join("DCIM").is_dir()
}

#[cfg(unix)]
pub fn get_disk_stats(path: &Path) -> (Option<u64>, Option<u64>) {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) else {
        return (None, None);
    };
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
    if rc != 0 {
        return (None, None);
    }
    let frsize = if stat.f_frsize > 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    let free = (stat.f_bavail as u64).saturating_mul(frsize);
    let total = (stat.f_blocks as u64).saturating_mul(frsize);
    (Some(free), Some(total))
}

#[cfg(not(unix))]
pub fn get_disk_stats(_path: &Path) -> (Option<u64>, Option<u64>) {
    (None, None)
}

pub fn list_ingest_devices(config: &AppConfig) -> Vec<IngestDevice> {
    let mut devices = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let local_root_abs =
        std::path::absolute(Path::new(&config.local_root)).unwrap_or_else(|_| PathBuf::from(&config.local_root));
    let cloud_local_abs = if config.cloud_local_path.trim().is_empty() {
        None
    } else {
        Some(
            std::path::absolute(Path::new(&config.cloud_local_path))
                .unwrap_or_else(|_| PathBuf::from(&config.cloud_local_path)),
        )
    };

    let mut add_candidate =
        |mount_path: &Path, kind: IngestDeviceKind, override_name: Option<String>| {
            let resolved =
                std::path::absolute(mount_path).unwrap_or_else(|_| mount_path.to_path_buf());
            if seen.contains(&resolved) {
                return;
            }
            if resolved == local_root_abs {
                return;
            }
            if let Some(ref cloud_abs) = cloud_local_abs {
                if &resolved == cloud_abs {
                    return;
                }
            }
            if !resolved.is_dir() {
                return;
            }
            seen.insert(resolved.clone());
            let has_dcim = has_dcim_directory(&resolved);
            let (free_bytes, total_bytes) = get_disk_stats(&resolved);
            let name = override_name.unwrap_or_else(|| {
                resolved
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Device")
                    .to_string()
            });
            let final_kind = if has_dcim && kind == IngestDeviceKind::Folder {
                IngestDeviceKind::SdCard
            } else {
                kind
            };
            devices.push(IngestDevice {
                id: make_device_id(&resolved),
                name,
                mount_path: resolved.to_string_lossy().into_owned(),
                kind: final_kind,
                has_dcim,
                free_bytes,
                total_bytes,
            });
        };

    // 1. Explicitly configured extra device paths (including sandbox SD card)
    for extra in &config.extra_device_paths {
        let is_sandbox = config.sandbox_active && extra.contains("sandbox");
        add_candidate(
            Path::new(extra),
            if is_sandbox {
                IngestDeviceKind::Sandbox
            } else {
                IngestDeviceKind::Folder
            },
            if is_sandbox {
                Some("SD Card — LEICA Q3 (Sandbox)".to_string())
            } else {
                None
            },
        );
    }

    // 2. macOS /Volumes detection
    #[cfg(target_os = "macos")]
    {
        if let Ok(entries) = std::fs::read_dir("/Volumes") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || IGNORED_MACOS_VOLUMES.contains(&name.as_str()) {
                    continue;
                }
                let vol_path = entry.path();
                let dcim = has_dcim_directory(&vol_path);
                add_candidate(
                    &vol_path,
                    if dcim {
                        IngestDeviceKind::SdCard
                    } else {
                        IngestDeviceKind::Camera
                    },
                    Some(name),
                );
            }
        }
    }

    // 3. Linux removable media mounts (/media/<user>/*, /run/media/<user>/*)
    #[cfg(target_os = "linux")]
    {
        let user = std::env::var("USER").unwrap_or_default();
        if !user.is_empty() {
            for base in [format!("/media/{}", user), format!("/run/media/{}", user)] {
                if let Ok(entries) = std::fs::read_dir(&base) {
                    for entry in entries.flatten() {
                        let Ok(ft) = entry.file_type() else {
                            continue;
                        };
                        if !ft.is_dir() {
                            continue;
                        }
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if name.starts_with('.') {
                            continue;
                        }
                        let vol_path = entry.path();
                        let dcim = has_dcim_directory(&vol_path);
                        add_candidate(
                            &vol_path,
                            if dcim {
                                IngestDeviceKind::SdCard
                            } else {
                                IngestDeviceKind::Camera
                            },
                            Some(name),
                        );
                    }
                }
            }
        }
    }

    // 4. Windows removable / secondary drive letters (D:\ .. Z:\ with DCIM)
    #[cfg(target_os = "windows")]
    {
        for letter in b'D'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            let p = Path::new(&root);
            if p.is_dir() && has_dcim_directory(p) {
                add_candidate(
                    p,
                    IngestDeviceKind::SdCard,
                    Some(format!("SD Card ({}:)", letter as char)),
                );
            }
        }
    }

    devices
}
