use crate::models::{AlbumSummary, PublishProfile, PublishTargetKind, PublishTargetTestResult};
use anyhow::{bail, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Instant;
use tokio::process::Command;

pub fn normalize_immich_base_url(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/');
    trimmed
        .strip_suffix("/api")
        .unwrap_or(trimmed)
        .trim_end_matches('/')
        .to_string()
}

pub fn split_curl_status_response(raw: &str) -> (u16, String) {
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if let Some((body, code_str)) = trimmed.rsplit_once('\n') {
        if let Ok(code) = code_str.trim().parse::<u16>() {
            return (code, body.trim().to_string());
        }
    } else if let Ok(code) = trimmed.trim().parse::<u16>() {
        return (code, String::new());
    }
    (0, raw.to_string())
}

pub fn format_immich_album_name(template: &str, album: &AlbumSummary) -> String {
    let tpl = if template.trim().is_empty() {
        "{title}"
    } else {
        template.trim()
    };
    let rendered = tpl
        .replace("{title}", &album.title)
        .replace("{folderName}", &album.folder_name)
        .replace("{datePrefix}", album.date_prefix.as_deref().unwrap_or(""))
        .replace("{year}", album.year.as_deref().unwrap_or(""))
        .replace("{root}", &album.root_label);
    rendered.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn curl_bin() -> String {
    std::env::var("ERIDANI_CURL_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "curl".to_string())
}

async fn run_curl_json(
    method: &str,
    url: &str,
    api_key: &str,
    json_body: Option<&Value>,
    timeout_secs: u64,
) -> Result<(u16, String)> {
    let mut args = vec![
        "-sS".to_string(),
        "-X".to_string(),
        method.to_string(),
        "-H".to_string(),
        format!("x-api-key: {}", api_key),
        "-H".to_string(),
        "Accept: application/json".to_string(),
        "--max-time".to_string(),
        timeout_secs.to_string(),
    ];
    if let Some(body) = json_body {
        args.push("-H".to_string());
        args.push("Content-Type: application/json".to_string());
        args.push("-d".to_string());
        args.push(body.to_string());
    }
    args.push("-w".to_string());
    args.push("\n%{http_code}".to_string());
    args.push(url.to_string());

    let out = Command::new(curl_bin()).args(&args).output().await?;
    if !out.status.success() {
        bail!(
            "curl request failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    Ok(split_curl_status_response(&stdout))
}

pub async fn test_immich_connection(profile: &PublishProfile) -> PublishTargetTestResult {
    let started = Instant::now();
    let checked_at = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();

    if base.is_empty() || key.is_empty() {
        return PublishTargetTestResult {
            profile_id: profile.id.clone(),
            kind: PublishTargetKind::Immich,
            reachable: false,
            message: "Enter both your Immich server URL and API key.".to_string(),
            latency_ms: None,
            checked_at,
        };
    }

    let url = format!("{}/api/users/me", base);
    match run_curl_json("GET", &url, key, None, 10).await {
        Ok((200, body)) => {
            let label = serde_json::from_str::<Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("name")
                        .and_then(|n| n.as_str())
                        .or_else(|| v.get("email").and_then(|e| e.as_str()))
                        .map(|s| s.to_string())
                })
                .unwrap_or_else(|| "authenticated user".to_string());
            PublishTargetTestResult {
                profile_id: profile.id.clone(),
                kind: PublishTargetKind::Immich,
                reachable: true,
                message: format!("Connected to Immich ({}) as {}", base, label),
                latency_ms: Some(started.elapsed().as_millis() as u64),
                checked_at,
            }
        }
        Ok((401, _)) | Ok((403, _)) => PublishTargetTestResult {
            profile_id: profile.id.clone(),
            kind: PublishTargetKind::Immich,
            reachable: false,
            message: "Immich rejected the API key (401/403). Check permissions.".to_string(),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            checked_at,
        },
        Ok((code, body)) => PublishTargetTestResult {
            profile_id: profile.id.clone(),
            kind: PublishTargetKind::Immich,
            reachable: false,
            message: format!("Immich returned HTTP {}: {}", code, body),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            checked_at,
        },
        Err(err) => PublishTargetTestResult {
            profile_id: profile.id.clone(),
            kind: PublishTargetKind::Immich,
            reachable: false,
            message: format!("Could not reach Immich: {}", err),
            latency_ms: Some(started.elapsed().as_millis() as u64),
            checked_at,
        },
    }
}

pub async fn ensure_immich_album(
    profile: &PublishProfile,
    album_name: &str,
    existing_album_id: Option<&str>,
) -> Result<String> {
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();

    if let Some(id) = existing_album_id {
        if !id.trim().is_empty() {
            let check_url = format!("{}/api/albums/{}", base, urlencoding::encode(id));
            if let Ok((200, _)) = run_curl_json("GET", &check_url, key, None, 15).await {
                return Ok(id.to_string());
            }
        }
    }

    let list_url = format!("{}/api/albums", base);
    if let Ok((200, body)) = run_curl_json("GET", &list_url, key, None, 20).await {
        if let Ok(Value::Array(albums)) = serde_json::from_str::<Value>(&body) {
            for a in albums {
                if a.get("albumName").and_then(|v| v.as_str()) == Some(album_name) {
                    if let Some(id) = a.get("id").and_then(|v| v.as_str()) {
                        return Ok(id.to_string());
                    }
                }
            }
        }
    }

    let payload = json!({ "albumName": album_name });
    let (status, body) = run_curl_json("POST", &list_url, key, Some(&payload), 20).await?;
    if !(200..=201).contains(&status) {
        bail!("Immich album creation failed (HTTP {}): {}", status, body);
    }
    let parsed: Value = serde_json::from_str(&body)?;
    let Some(id) = parsed.get("id").and_then(|v| v.as_str()) else {
        bail!("Immich album creation response missing id: {}", body);
    };
    Ok(id.to_string())
}

pub async fn upload_immich_asset(
    profile: &PublishProfile,
    file_path: &Path,
    device_asset_id: &str,
    created_at_iso: &str,
    modified_at_iso: &str,
) -> Result<String> {
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();
    let url = format!("{}/api/assets", base);

    let out = Command::new(curl_bin())
        .args([
            "-sS",
            "-X",
            "POST",
            "-H",
            &format!("x-api-key: {}", key),
            "-H",
            "Accept: application/json",
            "--max-time",
            "120",
            "-F",
            &format!("assetData=@{}", file_path.to_string_lossy()),
            "-F",
            &format!("deviceAssetId={}", device_asset_id),
            "-F",
            "deviceId=eridani-photo-manager",
            "-F",
            &format!("fileCreatedAt={}", created_at_iso),
            "-F",
            &format!("fileModifiedAt={}", modified_at_iso),
            "-w",
            "\n%{http_code}",
            &url,
        ])
        .output()
        .await?;

    if !out.status.success() {
        bail!(
            "Immich upload curl failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let (status, body) = split_curl_status_response(&String::from_utf8_lossy(&out.stdout));
    if !(200..=201).contains(&status) {
        bail!("Immich asset upload failed (HTTP {}): {}", status, body);
    }
    let parsed: Value = serde_json::from_str(&body)?;
    let Some(id) = parsed.get("id").and_then(|v| v.as_str()) else {
        bail!("Immich asset upload response missing id: {}", body);
    };
    Ok(id.to_string())
}

pub async fn add_assets_to_immich_album(
    profile: &PublishProfile,
    album_id: &str,
    asset_ids: &[String],
) -> Result<()> {
    if asset_ids.is_empty() {
        return Ok(());
    }
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();
    let url = format!("{}/api/albums/{}/assets", base, urlencoding::encode(album_id));
    let payload = json!({ "ids": asset_ids });
    let (status, body) = run_curl_json("PUT", &url, key, Some(&payload), 30).await?;
    if !(200..=204).contains(&status) {
        bail!("Failed adding assets to Immich album (HTTP {}): {}", status, body);
    }
    Ok(())
}

pub async fn delete_immich_assets(profile: &PublishProfile, asset_ids: &[String]) -> Result<()> {
    if asset_ids.is_empty() {
        return Ok(());
    }
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();
    let url = format!("{}/api/assets", base);
    let payload = json!({ "ids": asset_ids, "force": true });
    let (status, body) = run_curl_json("DELETE", &url, key, Some(&payload), 30).await?;
    if !(200..=204).contains(&status) && status != 404 {
        bail!("Failed deleting Immich assets (HTTP {}): {}", status, body);
    }
    Ok(())
}

pub async fn delete_immich_album(profile: &PublishProfile, album_id: &str) -> Result<()> {
    if album_id.trim().is_empty() {
        return Ok(());
    }
    let base = normalize_immich_base_url(&profile.immich_url);
    let key = profile.immich_api_key.trim();
    let url = format!("{}/api/albums/{}", base, urlencoding::encode(album_id));
    let (status, body) = run_curl_json("DELETE", &url, key, None, 20).await?;
    if !(200..=204).contains(&status) && status != 404 {
        bail!("Failed deleting Immich album (HTTP {}): {}", status, body);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AlbumSyncStatus;

    #[test]
    fn normalizes_immich_base_urls() {
        assert_eq!(
            normalize_immich_base_url("https://photos.example.com/"),
            "https://photos.example.com"
        );
        assert_eq!(
            normalize_immich_base_url("https://photos.example.com/api/"),
            "https://photos.example.com"
        );
        assert_eq!(
            normalize_immich_base_url("http://127.0.0.1:2283/api"),
            "http://127.0.0.1:2283"
        );
    }

    #[test]
    fn splits_curl_status_code_from_body() {
        let (code, body) = split_curl_status_response("{\"id\":\"abc\"}\n201\n");
        assert_eq!(code, 201);
        assert_eq!(body, "{\"id\":\"abc\"}");

        let (code2, body2) = split_curl_status_response("204");
        assert_eq!(code2, 204);
        assert_eq!(body2, "");
    }

    #[test]
    fn formats_immich_album_name_templates() {
        let summary = AlbumSummary {
            id: "Personal/2026/20260821 Mountain Ridge".into(),
            root_id: "personal".into(),
            root_label: "Personal".into(),
            root_publish_by_default: true,
            parent_segments: vec!["2026".into()],
            year: Some("2026".into()),
            folder_name: "20260821 Mountain Ridge".into(),
            date_prefix: Some("2026-08-21".into()),
            title: "Mountain Ridge".into(),
            sync_status: AlbumSyncStatus::Synced,
            has_local: true,
            has_cloud: true,
            local_photo_count: 1,
            local_file_count: 1,
            local_bytes: 10,
            cloud_file_count: 1,
            cloud_bytes: 10,
            raw_count: 0,
            jpeg_count: 1,
            video_count: 0,
            edited_count: 0,
            export_count: 0,
            export_subfolders: Vec::new(),
            latest_mtime_ms: 0.0,
            cover_thumbnails: Vec::new(),
            cover_photo_id: None,
            has_pending_changes: false,
            sync_breakdown: None,
            local_path: None,
            cloud_path: None,
        };
        assert_eq!(format_immich_album_name("{title}", &summary), "Mountain Ridge");
        assert_eq!(
            format_immich_album_name("{datePrefix} {title}", &summary),
            "2026-08-21 Mountain Ridge"
        );
        assert_eq!(
            format_immich_album_name("{year} - {root} - {title}", &summary),
            "2026 - Personal - Mountain Ridge"
        );
    }
}
