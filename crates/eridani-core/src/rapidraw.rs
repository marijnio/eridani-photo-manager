use crate::models::{AppConfig, RapidRawCliInfo};
use anyhow::{bail, Result};
use std::path::Path;
use std::time::Duration;
use tokio::process::Command;

pub fn resolve_rapidraw_cli_path(config: &AppConfig) -> String {
    let configured = config.rapid_raw_app_path.trim();
    if configured.is_empty() {
        if cfg!(target_os = "macos") {
            return "/Applications/RapidRAW.app/Contents/MacOS/RapidRAW".to_string();
        } else if cfg!(target_os = "windows") {
            return r"C:\Program Files\RapidRAW\RapidRAW.exe".to_string();
        } else {
            return "RapidRAW".to_string();
        }
    }
    if configured.to_ascii_lowercase().ends_with(".app") {
        return Path::new(configured)
            .join("Contents")
            .join("MacOS")
            .join("RapidRAW")
            .to_string_lossy()
            .into_owned();
    }
    configured.to_string()
}

pub fn check_rapidraw_cli(config: &AppConfig) -> RapidRawCliInfo {
    let binary_path = resolve_rapidraw_cli_path(config);
    let p = Path::new(&binary_path);
    let available = if p.is_file() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            p.metadata()
                .map(|m| (m.permissions().mode() & 0o111) != 0)
                .unwrap_or(false)
        }
        #[cfg(not(unix))]
        {
            true
        }
    } else {
        false
    };
    RapidRawCliInfo {
        available,
        binary_path,
    }
}

pub async fn render_with_rapidraw_cli(
    binary_path: &str,
    source_file: &Path,
    output_file: &Path,
    quality: u8,
) -> Result<()> {
    let out = tokio::time::timeout(
        Duration::from_secs(120),
        Command::new(binary_path)
            .args([
                "export",
                &source_file.to_string_lossy(),
                "--output",
                &output_file.to_string_lossy(),
                "--format",
                "jpg",
                "--quality",
                &quality.to_string(),
                "--color-space",
                "srgb",
                "--keep-metadata",
                "--on-conflict",
                "overwrite",
            ])
            .output(),
    )
    .await??;
    if !out.status.success() {
        bail!(
            "RapidRAW CLI exited with {}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

pub async fn open_in_rapidraw(config: &AppConfig, target_path: &Path) -> Result<(bool, String)> {
    if !target_path.exists() {
        bail!("Target does not exist: {}", target_path.display());
    }

    #[cfg(target_os = "macos")]
    {
        let app_path = if config.rapid_raw_app_path.trim().is_empty() {
            "/Applications/RapidRAW.app".to_string()
        } else {
            config.rapid_raw_app_path.clone()
        };
        let out = tokio::time::timeout(
            Duration::from_secs(5),
            Command::new("open")
                .args(["-a", &app_path])
                .arg(target_path)
                .output(),
        )
        .await;
        return match out {
            Ok(Ok(o)) if o.status.success() => Ok((
                true,
                format!("Opened in RapidRAW: {}", target_path.display()),
            )),
            Ok(Ok(o)) => Ok((
                false,
                format!(
                    "Could not launch RapidRAW ({}): {}",
                    app_path,
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
            )),
            Ok(Err(err)) => Ok((
                false,
                format!("Could not launch RapidRAW ({}): {}", app_path, err),
            )),
            Err(_) => Ok((false, "Timed out launching RapidRAW.".to_string())),
        };
    }

    #[cfg(not(target_os = "macos"))]
    {
        let cli = check_rapidraw_cli(config);
        if cli.available {
            match Command::new(&cli.binary_path).arg(target_path).spawn() {
                Ok(_) => Ok((
                    true,
                    format!("Opened in RapidRAW: {}", target_path.display()),
                )),
                Err(err) => Ok((
                    false,
                    format!("Could not launch RapidRAW ({}): {}", cli.binary_path, err),
                )),
            }
        } else {
            Ok((
                false,
                format!(
                    "RapidRAW not found at {}. File path: {}",
                    cli.binary_path,
                    target_path.display()
                ),
            ))
        }
    }
}

pub async fn reveal_in_file_manager(target_path: &Path) -> Result<(bool, String)> {
    if !target_path.exists() {
        bail!("Target does not exist: {}", target_path.display());
    }

    #[cfg(target_os = "macos")]
    {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            Command::new("open").arg("-R").arg(target_path).output(),
        )
        .await;
        return Ok((
            true,
            format!("Revealed in Finder: {}", target_path.display()),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        let select_arg = format!("/select,{}", target_path.display());
        let _ = Command::new("explorer").arg(select_arg).spawn();
        return Ok((
            true,
            format!("Revealed in Explorer: {}", target_path.display()),
        ));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Ok((true, format!("Path on disk: {}", target_path.display())))
    }
}
