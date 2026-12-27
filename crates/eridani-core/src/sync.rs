use crate::config::{parse_and_validate_album_id, resolve_album_path};
use crate::events::{global_event_hub, ServerEvent};
use crate::models::{
    AppConfig, NasConnectionStatus, NasMode, SyncAction, SyncDiffItem, SyncDiffResult,
    SyncDirection, SyncJobAction, SyncJobResult, SyncJobStatus,
};
use crate::scanner::{
    build_nas_remote_spec, build_ssh_rsh_arg, group_files_into_photo_units,
    invalidate_nas_scan_cache, is_ignored_filename, is_raw_subfolder, scan_directory_files,
};
use crate::thumbnails::warm_album_offline_covers;
use anyhow::Result;
use chrono::Utc;
use regex::Regex;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use uuid::Uuid;
use walkdir::WalkDir;

const COMMON_EXCLUDES: &[&str] = &[
    "--exclude=.DS_Store",
    "--exclude=@eaDir",
    "--exclude=._*",
    "--exclude=Thumbs.db",
];

fn jobs_store() -> &'static Mutex<Vec<SyncJobResult>> {
    static STORE: OnceLock<Mutex<Vec<SyncJobResult>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Vec::new()))
}

fn record_job(job: &SyncJobResult) {
    if let Ok(mut list) = jobs_store().lock() {
        list.insert(0, job.clone());
        list.truncate(50);
    }
}

pub fn list_recent_sync_jobs() -> Vec<SyncJobResult> {
    jobs_store()
        .lock()
        .map(|l| l.clone())
        .unwrap_or_default()
}

pub fn shell_single_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

pub async fn test_nas_connection(config: &AppConfig) -> NasConnectionStatus {
    let started = Instant::now();
    let checked_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);

    let rsync_ver = match tokio::time::timeout(
        Duration::from_secs(4),
        Command::new("rsync").arg("--version").output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .map(|s| s.trim().to_string()),
        _ => {
            return NasConnectionStatus {
                mode: config.nas_mode,
                reachable: false,
                message: "rsync binary was not found on PATH.".to_string(),
                latency_ms: None,
                rsync_version: None,
                checked_at,
            };
        }
    };

    if config.nas_mode == NasMode::Local {
        if config.nas_local_path.trim().is_empty() {
            return NasConnectionStatus {
                mode: NasMode::Local,
                reachable: false,
                message: "NAS local / mounted path is not set.".to_string(),
                latency_ms: None,
                rsync_version: rsync_ver,
                checked_at,
            };
        }
        let p = Path::new(&config.nas_local_path);
        if !p.exists() {
            return NasConnectionStatus {
                mode: NasMode::Local,
                reachable: false,
                message: format!("Path does not exist or is unmounted: {}", config.nas_local_path),
                latency_ms: None,
                rsync_version: rsync_ver,
                checked_at,
            };
        }
        if !p.is_dir() {
            return NasConnectionStatus {
                mode: NasMode::Local,
                reachable: false,
                message: format!("Path is not a directory: {}", config.nas_local_path),
                latency_ms: None,
                rsync_version: rsync_ver,
                checked_at,
            };
        }
        return NasConnectionStatus {
            mode: NasMode::Local,
            reachable: true,
            message: format!("Connected to local NAS path ({})", config.nas_local_path),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            checked_at,
        };
    }

    if config.nas_ssh_host.trim().is_empty() || config.nas_remote_path.trim().is_empty() {
        return NasConnectionStatus {
            mode: NasMode::Ssh,
            reachable: false,
            message: "Enter your Synology NAS hostname/IP and remote archive path.".to_string(),
            latency_ms: None,
            rsync_version: rsync_ver,
            checked_at,
        };
    }

    let mut args = vec![
        "-p".to_string(),
        config.nas_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.nas_ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(config.nas_ssh_key_path.clone());
    }
    let target = if config.nas_ssh_user.trim().is_empty() {
        config.nas_ssh_host.clone()
    } else {
        format!("{}@{}", config.nas_ssh_user, config.nas_ssh_host)
    };
    let remote_cmd = format!(
        "test -d {} && which rsync",
        shell_single_quote(&config.nas_remote_path)
    );
    args.push(target.clone());
    args.push(remote_cmd);

    match tokio::time::timeout(
        Duration::from_secs(8),
        Command::new("ssh").args(&args).output(),
    )
    .await
    {
        Ok(Ok(out)) if out.status.success() => NasConnectionStatus {
            mode: NasMode::Ssh,
            reachable: true,
            message: format!(
                "Connected to {}:{} over SSH + rsync",
                target, config.nas_remote_path
            ),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            checked_at,
        },
        Ok(Ok(out)) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            NasConnectionStatus {
                mode: NasMode::Ssh,
                reachable: false,
                message: format!("SSH connection failed: {}", err),
                latency_ms: Some(started.elapsed().as_millis() as u64),
                rsync_version: rsync_ver,
                checked_at,
            }
        }
        Ok(Err(err)) => NasConnectionStatus {
            mode: NasMode::Ssh,
            reachable: false,
            message: format!("SSH connection failed: {}", err),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            checked_at,
        },
        Err(_) => NasConnectionStatus {
            mode: NasMode::Ssh,
            reachable: false,
            message: "SSH connection timed out.".to_string(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            rsync_version: rsync_ver,
            checked_at,
        },
    }
}

pub fn parse_rsync_itemized_output(stdout: &str, direction: SyncDirection) -> Vec<SyncDiffItem> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^([<>ch.*][fdLDS][.+a-zA-Z?]{7,9})\s+(.+)$").unwrap());
    let mut items = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("*deleting ") {
            let rel = rest.trim();
            if !rel.is_empty() && !rel.ends_with('/') {
                items.push(SyncDiffItem {
                    relative_path: rel.to_string(),
                    action: SyncAction::Delete,
                    itemize_code: "*deleting".to_string(),
                    size_bytes: None,
                });
            }
            continue;
        }
        let Some(cap) = re.captures(line) else {
            continue;
        };
        let code = &cap[1];
        let rel_path = cap[2].trim();
        if code.as_bytes().get(1) != Some(&b'f') {
            continue;
        }
        if rel_path.starts_with('.') || rel_path.contains("/.") {
            continue;
        }
        let is_new = code.contains("+++++++");
        let action = match direction {
            SyncDirection::Pull => SyncAction::Download,
            SyncDirection::Push => {
                if is_new {
                    SyncAction::Upload
                } else {
                    SyncAction::Update
                }
            }
        };
        items.push(SyncDiffItem {
            relative_path: rel_path.to_string(),
            action,
            itemize_code: code.to_string(),
            size_bytes: None,
        });
    }

    items
}

fn build_rsync_endpoints(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> Result<(String, String, Vec<String>)> {
    let parsed = parse_and_validate_album_id(album_id)?;
    let local_album_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
    let local_str = format!("{}/", local_album_dir.to_string_lossy().trim_end_matches('/'));

    if config.nas_mode == NasMode::Local {
        let nas_album_dir =
            resolve_album_path(Path::new(&config.nas_local_path), &parsed.normalized_id)?;
        let nas_str = format!("{}/", nas_album_dir.to_string_lossy().trim_end_matches('/'));
        return Ok(match direction {
            SyncDirection::Push => (local_str, nas_str, Vec::new()),
            SyncDirection::Pull => (nas_str, local_str, Vec::new()),
        });
    }

    let remote_spec = build_nas_remote_spec(config, &parsed.normalized_id, true);
    let extra = vec!["-z".to_string(), "-e".to_string(), build_ssh_rsh_arg(config)];
    Ok(match direction {
        SyncDirection::Push => (local_str, remote_spec, extra),
        SyncDirection::Pull => (remote_spec, local_str, extra),
    })
}

pub async fn ensure_ssh_dir(config: &AppConfig, remote_dir: &str) -> Result<()> {
    let mut args = vec![
        "-p".to_string(),
        config.nas_ssh_port.to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=6".to_string(),
    ];
    if !config.nas_ssh_key_path.trim().is_empty() {
        args.push("-i".to_string());
        args.push(config.nas_ssh_key_path.clone());
    }
    let target = if config.nas_ssh_user.trim().is_empty() {
        config.nas_ssh_host.clone()
    } else {
        format!("{}@{}", config.nas_ssh_user, config.nas_ssh_host)
    };
    args.push(target);
    args.push(format!("mkdir -p {}", shell_single_quote(remote_dir)));

    let out = tokio::time::timeout(
        Duration::from_secs(10),
        Command::new("ssh").args(&args).output(),
    )
    .await??;
    if !out.status.success() {
        anyhow::bail!(
            "Failed to create remote directory: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

async fn ensure_destination_directory(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> Result<()> {
    let parsed = parse_and_validate_album_id(album_id)?;
    if direction == SyncDirection::Pull {
        let local_dir = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?;
        std::fs::create_dir_all(local_dir)?;
        return Ok(());
    }
    if config.nas_mode == NasMode::Local {
        let nas_dir =
            resolve_album_path(Path::new(&config.nas_local_path), &parsed.normalized_id)?;
        std::fs::create_dir_all(nas_dir)?;
        return Ok(());
    }
    let remote_dir = format!(
        "{}/{}",
        config.nas_remote_path.trim_end_matches('/'),
        parsed.normalized_id
    );
    ensure_ssh_dir(config, &remote_dir).await
}

pub async fn preview_album_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
    use_checksum: bool,
) -> Result<SyncDiffResult> {
    let parsed = parse_and_validate_album_id(album_id)?;
    let (src, dst, extra_args) = build_rsync_endpoints(config, &parsed.normalized_id, direction)?;

    let mut args = vec!["-a".to_string(), "-i".to_string(), "--dry-run".to_string()];
    if use_checksum {
        args.push("--checksum".to_string());
    }
    for ex in COMMON_EXCLUDES {
        args.push((*ex).to_string());
    }
    args.extend(extra_args);
    args.push(src);
    args.push(dst);

    let command_preview = format!("rsync {}", args.join(" "));
    let out = tokio::time::timeout(
        Duration::from_secs(30),
        Command::new("rsync").args(&args).output(),
    )
    .await??;

    if !out.status.success() {
        if config.nas_mode == NasMode::Local {
            let local_src_dir = match direction {
                SyncDirection::Push => {
                    resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)?
                }
                SyncDirection::Pull => {
                    resolve_album_path(Path::new(&config.nas_local_path), &parsed.normalized_id)?
                }
            };
            let mut items = Vec::new();
            if let Ok(entries) = std::fs::read_dir(local_src_dir) {
                for e in entries.flatten() {
                    let Ok(ft) = e.file_type() else {
                        continue;
                    };
                    let name = e.file_name().to_string_lossy().into_owned();
                    if is_ignored_filename(&name) {
                        continue;
                    }
                    let (action, code) = match direction {
                        SyncDirection::Push => (SyncAction::Upload, ">f+++++++++"),
                        SyncDirection::Pull => (SyncAction::Download, "<f+++++++++"),
                    };
                    if ft.is_file() {
                        items.push(SyncDiffItem {
                            relative_path: name,
                            action,
                            itemize_code: code.to_string(),
                            size_bytes: None,
                        });
                    } else if ft.is_dir() && is_raw_subfolder(&name) {
                        if let Ok(raw_entries) = std::fs::read_dir(e.path()) {
                            for re in raw_entries.flatten() {
                                if !re.file_type().map(|t| t.is_file()).unwrap_or(false) {
                                    continue;
                                }
                                let rname = re.file_name().to_string_lossy().into_owned();
                                if is_ignored_filename(&rname) {
                                    continue;
                                }
                                items.push(SyncDiffItem {
                                    relative_path: format!("{}/{}", name, rname),
                                    action,
                                    itemize_code: code.to_string(),
                                    size_bytes: None,
                                });
                            }
                        }
                    }
                }
            }
            items.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
            let raw_output = items
                .iter()
                .map(|i| format!("{} {}", i.itemize_code, i.relative_path))
                .collect::<Vec<_>>()
                .join("\n");
            let total_changes = items.len();
            return Ok(SyncDiffResult {
                album_id: parsed.normalized_id,
                direction,
                command_preview,
                items,
                total_changes,
                raw_output,
            });
        }
        anyhow::bail!(
            "rsync dry-run failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }

    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let items = parse_rsync_itemized_output(&stdout, direction);
    let total_changes = items.len();
    Ok(SyncDiffResult {
        album_id: parsed.normalized_id,
        direction,
        command_preview,
        items,
        total_changes,
        raw_output: stdout.trim().to_string(),
    })
}

async fn rsync_supports_progress2() -> bool {
    static SUPPORTS: OnceLock<bool> = OnceLock::new();
    if let Some(&v) = SUPPORTS.get() {
        return v;
    }
    let detected = match tokio::time::timeout(
        Duration::from_secs(3),
        Command::new("rsync").arg("--version").output(),
    )
    .await
    {
        Ok(Ok(out)) => {
            let text = String::from_utf8_lossy(&out.stdout);
            if text.to_ascii_lowercase().contains("openrsync") {
                false
            } else {
                static VER_RE: OnceLock<Regex> = OnceLock::new();
                let re = VER_RE.get_or_init(|| Regex::new(r"version\s+(\d+)\.(\d+)").unwrap());
                if let Some(cap) = re.captures(&text) {
                    let maj: u32 = cap[1].parse().unwrap_or(0);
                    let min: u32 = cap[2].parse().unwrap_or(0);
                    maj > 3 || (maj == 3 && min >= 1)
                } else {
                    false
                }
            }
        }
        _ => false,
    };
    let _ = SUPPORTS.set(detected);
    detected
}

fn parse_progress2_percent(line: &str) -> Option<u8> {
    static PCT_RE: OnceLock<Regex> = OnceLock::new();
    let re = PCT_RE.get_or_init(|| Regex::new(r"\b(\d{1,3})%").unwrap());
    let cap = re.captures_iter(line).last()?;
    let val: u8 = cap[1].parse().ok()?;
    Some(val.min(100))
}

pub async fn run_album_sync(
    config: &AppConfig,
    album_id: &str,
    direction: SyncDirection,
) -> SyncJobResult {
    let normalized = parse_and_validate_album_id(album_id)
        .map(|p| p.normalized_id)
        .unwrap_or_else(|_| album_id.to_string());
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let hub = global_event_hub();
    let cancel_flag = hub.register_job(&job_id);
    let kind_str = match direction {
        SyncDirection::Push => "sync_push",
        SyncDirection::Pull => "sync_pull",
    };

    let mut job = SyncJobResult {
        job_id: job_id.clone(),
        album_id: normalized.clone(),
        action: match direction {
            SyncDirection::Push => SyncJobAction::Push,
            SyncDirection::Pull => SyncJobAction::Pull,
        },
        status: SyncJobStatus::Running,
        started_at,
        finished_at: None,
        transferred_count: 0,
        bytes_transferred: 0,
        message: match direction {
            SyncDirection::Push => "Syncing album to NAS...".to_string(),
            SyncDirection::Pull => "Pulling album to Mac...".to_string(),
        },
        output: String::new(),
    };

    hub.publish(ServerEvent::JobProgress {
        job_id: job_id.clone(),
        kind: kind_str.to_string(),
        album_id: Some(normalized.clone()),
        status: "running".to_string(),
        percent: 0,
        current_file: None,
        completed: 0,
        total: 0,
        message: job.message.clone(),
    });

    let result: Result<(usize, String)> = async {
        ensure_destination_directory(config, &normalized, direction).await?;
        let (src, dst, extra_args) = build_rsync_endpoints(config, &normalized, direction)?;
        let use_progress2 = rsync_supports_progress2().await;
        let mut args = vec!["-a".to_string(), "-i".to_string()];
        if use_progress2 {
            args.push("--info=progress2".to_string());
        }
        for ex in COMMON_EXCLUDES {
            args.push((*ex).to_string());
        }
        args.extend(extra_args);
        args.push(src);
        args.push(dst);

        let mut child = Command::new("rsync")
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;

        let stdout_handle = child.stdout.take().map(BufReader::new);
        let stderr_handle = child.stderr.take().map(BufReader::new);

        let stderr_task = tokio::spawn(async move {
            let mut buf = String::new();
            if let Some(mut reader) = stderr_handle {
                let mut line = String::new();
                while let Ok(n) = reader.read_line(&mut line).await {
                    if n == 0 {
                        break;
                    }
                    buf.push_str(&line);
                    line.clear();
                }
            }
            buf
        });

        let mut stdout_lines = Vec::new();
        let mut itemized_count = 0usize;
        let mut last_percent = 0u8;
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut poll = tokio::time::interval(Duration::from_millis(200));

        let cancelled = if let Some(mut reader) = stdout_handle {
            let mut line = String::new();
            let mut was_cancelled = false;
            let deadline = Instant::now() + Duration::from_secs(600);
            loop {
                if cancel_flag.load(Ordering::SeqCst) {
                    was_cancelled = true;
                    let _ = child.kill().await;
                    break;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill().await;
                    anyhow::bail!("rsync timed out after 600s");
                }
                tokio::select! {
                    read_res = reader.read_line(&mut line) => {
                        match read_res {
                            Ok(0) => break,
                            Ok(_) => {
                                let trimmed = line.trim().to_string();
                                if !trimmed.is_empty() {
                                    if let Some(pct) = parse_progress2_percent(&trimmed) {
                                        last_percent = pct;
                                    } else {
                                        if let Some(first_tok) = trimmed.split_whitespace().next() {
                                            if (7..=12).contains(&first_tok.len())
                                                && (first_tok.starts_with('<')
                                                    || first_tok.starts_with('>')
                                                    || first_tok.starts_with('c'))
                                            {
                                                itemized_count += 1;
                                            }
                                        }
                                        stdout_lines.push(trimmed.clone());
                                    }
                                    if last_emit.elapsed() >= Duration::from_millis(120) {
                                        last_emit = Instant::now();
                                        let current = trimmed.split_whitespace().last().map(|s| s.to_string());
                                        hub.publish(ServerEvent::JobProgress {
                                            job_id: job_id.clone(),
                                            kind: kind_str.to_string(),
                                            album_id: Some(normalized.clone()),
                                            status: "running".to_string(),
                                            percent: last_percent,
                                            current_file: current,
                                            completed: itemized_count,
                                            total: 0,
                                            message: format!("Synced {} item(s)...", itemized_count),
                                        });
                                    }
                                }
                                line.clear();
                            }
                            Err(_) => break,
                        }
                    }
                    _ = poll.tick() => {}
                }
            }
            was_cancelled
        } else {
            false
        };

        let status = child.wait().await?;
        let stderr = stderr_task.await.unwrap_or_default();

        if cancelled {
            anyhow::bail!("Cancelled by user");
        }
        if !status.success() {
            anyhow::bail!("rsync failed: {}", stderr.trim());
        }

        let stdout = stdout_lines.join("\n");
        let items = parse_rsync_itemized_output(&stdout, direction);
        let combined = [stdout.trim(), stderr.trim()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Ok((items.len(), combined))
    }
    .await;

    hub.unregister_job(&job_id);
    invalidate_nas_scan_cache();

    job.finished_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    match result {
        Ok((count, output)) => {
            job.status = SyncJobStatus::Completed;
            job.transferred_count = count;
            job.output = output;
            job.message = if count == 0 {
                "Already up to date.".to_string()
            } else {
                let s = if count == 1 { "" } else { "s" };
                match direction {
                    SyncDirection::Push => format!("Synced {} file{} to NAS.", count, s),
                    SyncDirection::Pull => format!("Pulled {} file{} to Mac.", count, s),
                }
            };
        }
        Err(err) => {
            job.status = SyncJobStatus::Failed;
            job.message = err.to_string();
            job.output = job.message.clone();
        }
    }
    hub.publish(ServerEvent::JobFinished {
        job_id: job.job_id.clone(),
        kind: kind_str.to_string(),
        album_id: Some(normalized),
        status: match job.status {
            SyncJobStatus::Completed => "completed",
            SyncJobStatus::Failed => "failed",
            SyncJobStatus::Running => "running",
        }
        .to_string(),
        message: job.message.clone(),
    });
    record_job(&job);
    job
}

pub async fn offload_album_from_mac(config: &AppConfig, album_id: &str) -> SyncJobResult {
    let parsed_opt = parse_and_validate_album_id(album_id).ok();
    let normalized = parsed_opt
        .as_ref()
        .map(|p| p.normalized_id.clone())
        .unwrap_or_else(|| album_id.to_string());
    let job_id = Uuid::new_v4().to_string()[..8].to_string();
    let started_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut job = SyncJobResult {
        job_id,
        album_id: normalized.clone(),
        action: SyncJobAction::Offload,
        status: SyncJobStatus::Running,
        started_at,
        finished_at: None,
        transferred_count: 0,
        bytes_transferred: 0,
        message: "Verifying checksums against NAS before offloading...".to_string(),
        output: String::new(),
    };

    let result: Result<(usize, u64, String, Option<String>)> = async {
        let local_dir = resolve_album_path(Path::new(&config.local_root), &normalized)?;
        if !local_dir.exists() {
            anyhow::bail!("Local album directory does not exist: {}", local_dir.display());
        }

        let verify = preview_album_sync(config, &normalized, SyncDirection::Push, true).await?;
        if verify.total_changes > 0 {
            return Ok((0, 0, verify.raw_output, Some(format!(
                "Cannot offload: {} file(s) are not yet synced identically to the NAS. Push to NAS first.",
                verify.total_changes
            ))));
        }

        // Persist up to 3 WebP cover thumbnails in redb before removing the local copy
        if let Some(ref parsed) = parsed_opt {
            let local_dir_for_covers = local_dir.clone();
            let norm_id = parsed.normalized_id.clone();
            let cat = parsed.category;
            let year = parsed.year.clone();
            let folder = parsed.folder_name.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let scanned = scan_directory_files(&local_dir_for_covers, &norm_id, cat, &year, &folder);
                let units = group_files_into_photo_units(&norm_id, &scanned.files, &[], false);
                let preview_names: Vec<String> = units
                    .iter()
                    .filter_map(|u| {
                        u.jpeg_file
                            .as_ref()
                            .or(u.other_image_file.as_ref())
                            .or(u.raw_file.as_ref())
                            .map(|f| f.name.clone())
                    })
                    .take(3)
                    .collect();
                warm_album_offline_covers(&norm_id, &local_dir_for_covers, &preview_names);
            })
            .await;
        }

        let mut reclaimed_bytes = 0u64;
        let mut removed_files = 0usize;
        for entry in WalkDir::new(&local_dir).into_iter().flatten() {
            if entry.file_type().is_file() {
                if let Ok(m) = entry.metadata() {
                    reclaimed_bytes += m.len();
                    removed_files += 1;
                }
            }
        }

        std::fs::remove_dir_all(&local_dir)?;
        if let Some(year_dir) = local_dir.parent() {
            if let Ok(mut rd) = std::fs::read_dir(year_dir) {
                if rd.next().is_none() {
                    let _ = std::fs::remove_dir(year_dir);
                }
            }
        }

        Ok((
            removed_files,
            reclaimed_bytes,
            format!("Removed local copy: {}", local_dir.display()),
            None,
        ))
    }
    .await;

    invalidate_nas_scan_cache();
    job.finished_at = Some(Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    match result {
        Ok((_, _, raw, Some(refusal))) => {
            job.status = SyncJobStatus::Failed;
            job.message = refusal;
            job.output = raw;
        }
        Ok((removed, reclaimed, output, None)) => {
            job.status = SyncJobStatus::Completed;
            job.transferred_count = removed;
            job.bytes_transferred = reclaimed;
            job.message = format!(
                "Verified on NAS and offloaded {} local file(s) from Mac.",
                removed
            );
            job.output = output;
        }
        Err(err) => {
            job.status = SyncJobStatus::Failed;
            job.message = err.to_string();
            job.output = job.message.clone();
        }
    }
    record_job(&job);
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_rsync_itemized_output() {
        let out = [
            ">f+++++++++ L1004213.DNG",
            ">f+++++++ Raw/R0001323.DNG",
            ">f.st...... L1004210.DNG.rrdata",
            ".d..t...... ./",
        ]
        .join("\n");
        let items = parse_rsync_itemized_output(&out, SyncDirection::Push);
        assert_eq!(
            items,
            vec![
                SyncDiffItem {
                    relative_path: "L1004213.DNG".to_string(),
                    action: SyncAction::Upload,
                    itemize_code: ">f+++++++++".to_string(),
                    size_bytes: None,
                },
                SyncDiffItem {
                    relative_path: "Raw/R0001323.DNG".to_string(),
                    action: SyncAction::Upload,
                    itemize_code: ">f+++++++".to_string(),
                    size_bytes: None,
                },
                SyncDiffItem {
                    relative_path: "L1004210.DNG.rrdata".to_string(),
                    action: SyncAction::Update,
                    itemize_code: ">f.st......".to_string(),
                    size_bytes: None,
                },
            ]
        );
    }
}
