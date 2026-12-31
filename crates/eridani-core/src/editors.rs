use crate::models::{
    DetectedEditor, EditorCliInfo, EditorConfig, EditorKind, FileEntryMeta, PhotoUnit,
};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;

pub const BUILTIN_EDIT_SIDECAR_EXTS: &[&str] = &["rrdata", "pp3", "arp", "dop", "cos"];

fn find_on_path(binary_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(target_os = "windows")]
        {
            if !binary_name.to_ascii_lowercase().ends_with(".exe") {
                let exe = dir.join(format!("{}.exe", binary_name));
                if exe.is_file() {
                    return Some(exe);
                }
            }
        }
    }
    None
}

pub fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn resolve_command_exists(bin: &str) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let p = Path::new(trimmed);
    if trimmed.contains('/') || trimmed.contains('\\') {
        if is_executable_file(p) {
            Some(p.to_path_buf())
        } else {
            None
        }
    } else {
        find_on_path(trimmed)
    }
}

pub fn detect_installed_editors() -> Vec<DetectedEditor> {
    let mut found = Vec::new();

    // RapidRAW
    {
        let (app_candidates, cli_names): (&[&str], &[&str]) = if cfg!(target_os = "macos") {
            (&["/Applications/RapidRAW.app"], &["RapidRAW", "rapidraw"])
        } else if cfg!(target_os = "windows") {
            (
                &[r"C:\Program Files\RapidRAW\RapidRAW.exe"],
                &["RapidRAW.exe", "rapidraw.exe"],
            )
        } else {
            (&[], &["RapidRAW", "rapidraw"])
        };
        let app_path = app_candidates
            .iter()
            .map(Path::new)
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                cli_names
                    .iter()
                    .find_map(|n| find_on_path(n))
                    .map(|p| p.to_string_lossy().into_owned())
            });
        if let Some(app) = app_path {
            let cli_candidate = if app.to_ascii_lowercase().ends_with(".app") {
                Some(
                    Path::new(&app)
                        .join("Contents/MacOS/RapidRAW")
                        .to_string_lossy()
                        .into_owned(),
                )
            } else {
                Some(app.clone())
            };
            let cli_available = cli_candidate
                .as_deref()
                .and_then(resolve_command_exists)
                .is_some();
            found.push(DetectedEditor {
                kind: EditorKind::RapidRaw,
                name: "RapidRAW".to_string(),
                app_path: app,
                cli_path: cli_candidate,
                cli_available,
            });
        }
    }

    // Darktable
    {
        let (app_candidates, cli_candidates, cli_names): (&[&str], &[&str], &[&str]) =
            if cfg!(target_os = "macos") {
                (
                    &["/Applications/darktable.app"],
                    &["/Applications/darktable.app/Contents/MacOS/darktable-cli"],
                    &["darktable-cli"],
                )
            } else if cfg!(target_os = "windows") {
                (
                    &[r"C:\Program Files\darktable\bin\darktable.exe"],
                    &[r"C:\Program Files\darktable\bin\darktable-cli.exe"],
                    &["darktable-cli.exe"],
                )
            } else {
                (&[], &[], &["darktable-cli"])
            };
        let app_path = app_candidates
            .iter()
            .map(Path::new)
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| find_on_path("darktable").map(|p| p.to_string_lossy().into_owned()));
        let cli_path = cli_candidates
            .iter()
            .map(Path::new)
            .find(|p| is_executable_file(p))
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                cli_names
                    .iter()
                    .find_map(|n| find_on_path(n))
                    .map(|p| p.to_string_lossy().into_owned())
            });
        if app_path.is_some() || cli_path.is_some() {
            found.push(DetectedEditor {
                kind: EditorKind::Darktable,
                name: "Darktable".to_string(),
                app_path: app_path.unwrap_or_default(),
                cli_available: cli_path.is_some(),
                cli_path,
            });
        }
    }

    // RawTherapee
    {
        let (app_candidates, cli_candidates, cli_names): (&[&str], &[&str], &[&str]) =
            if cfg!(target_os = "macos") {
                (
                    &["/Applications/RawTherapee.app"],
                    &["/Applications/RawTherapee.app/Contents/MacOS/rawtherapee-cli"],
                    &["rawtherapee-cli"],
                )
            } else if cfg!(target_os = "windows") {
                (
                    &[r"C:\Program Files\RawTherapee\rawtherapee.exe"],
                    &[r"C:\Program Files\RawTherapee\rawtherapee-cli.exe"],
                    &["rawtherapee-cli.exe"],
                )
            } else {
                (&[], &[], &["rawtherapee-cli"])
            };
        let app_path = app_candidates
            .iter()
            .map(Path::new)
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| find_on_path("rawtherapee").map(|p| p.to_string_lossy().into_owned()));
        let cli_path = cli_candidates
            .iter()
            .map(Path::new)
            .find(|p| is_executable_file(p))
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                cli_names
                    .iter()
                    .find_map(|n| find_on_path(n))
                    .map(|p| p.to_string_lossy().into_owned())
            });
        if app_path.is_some() || cli_path.is_some() {
            found.push(DetectedEditor {
                kind: EditorKind::RawTherapee,
                name: "RawTherapee".to_string(),
                app_path: app_path.unwrap_or_default(),
                cli_available: cli_path.is_some(),
                cli_path,
            });
        }
    }

    // ART
    {
        let (app_candidates, cli_candidates, cli_names): (&[&str], &[&str], &[&str]) =
            if cfg!(target_os = "macos") {
                (
                    &["/Applications/ART.app"],
                    &["/Applications/ART.app/Contents/MacOS/ART-cli"],
                    &["ART-cli"],
                )
            } else if cfg!(target_os = "windows") {
                (
                    &[r"C:\Program Files\ART\ART.exe"],
                    &[r"C:\Program Files\ART\ART-cli.exe"],
                    &["ART-cli.exe"],
                )
            } else {
                (&[], &[], &["ART-cli"])
            };
        let app_path = app_candidates
            .iter()
            .map(Path::new)
            .find(|p| p.exists())
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| find_on_path("ART").map(|p| p.to_string_lossy().into_owned()));
        let cli_path = cli_candidates
            .iter()
            .map(Path::new)
            .find(|p| is_executable_file(p))
            .map(|p| p.to_string_lossy().into_owned())
            .or_else(|| {
                cli_names
                    .iter()
                    .find_map(|n| find_on_path(n))
                    .map(|p| p.to_string_lossy().into_owned())
            });
        if app_path.is_some() || cli_path.is_some() {
            found.push(DetectedEditor {
                kind: EditorKind::Art,
                name: "ART".to_string(),
                app_path: app_path.unwrap_or_default(),
                cli_available: cli_path.is_some(),
                cli_path,
            });
        }
    }

    found
}

pub fn default_sidecar_extensions(kind: EditorKind) -> Vec<String> {
    match kind {
        EditorKind::RapidRaw => vec!["rrdata".to_string()],
        EditorKind::Darktable => vec!["xmp".to_string()],
        EditorKind::RawTherapee => vec!["pp3".to_string()],
        EditorKind::Art => vec!["arp".to_string()],
        EditorKind::Generic => vec!["xmp".to_string(), "dop".to_string(), "cos".to_string()],
        EditorKind::Custom => Vec::new(),
    }
}

pub fn default_editor_config() -> EditorConfig {
    if let Some(first) = detect_installed_editors().into_iter().next() {
        return EditorConfig {
            sidecar_extensions: default_sidecar_extensions(first.kind),
            kind: first.kind,
            name: first.name,
            app_path: first.app_path,
            cli_path: first.cli_path,
            export_command_template: None,
            sidecar_sync_mode: crate::models::SidecarSyncMode::StandardXmp,
        };
    }
    EditorConfig {
        kind: EditorKind::Generic,
        name: "System Editor".to_string(),
        app_path: String::new(),
        cli_path: None,
        sidecar_extensions: default_sidecar_extensions(EditorKind::Generic),
        export_command_template: None,
        sidecar_sync_mode: crate::models::SidecarSyncMode::StandardXmp,
    }
}

pub fn editor_label(kind: EditorKind) -> &'static str {
    match kind {
        EditorKind::RapidRaw => "RapidRAW",
        EditorKind::Darktable => "Darktable",
        EditorKind::RawTherapee => "RawTherapee",
        EditorKind::Art => "ART",
        EditorKind::Generic => "External Editor",
        EditorKind::Custom => "Custom Editor",
    }
}

pub fn normalize_ext(ext: &str) -> String {
    ext.trim().trim_start_matches('.').to_ascii_lowercase()
}

pub fn detect_sidecar_editor_by_ext(filename: &str, custom_exts: &[String]) -> Option<EditorKind> {
    let lower = filename.to_ascii_lowercase();
    let ext = Path::new(&lower).extension()?.to_str()?;
    match ext {
        "rrdata" => Some(EditorKind::RapidRaw),
        "pp3" => Some(EditorKind::RawTherapee),
        "arp" => Some(EditorKind::Art),
        "dop" | "cos" => Some(EditorKind::Generic),
        other => {
            if custom_exts.iter().any(|c| normalize_ext(c) == other) {
                Some(EditorKind::Custom)
            } else {
                None
            }
        }
    }
}

pub fn is_edit_sidecar_filename(filename: &str, custom_exts: &[String]) -> bool {
    detect_sidecar_editor_by_ext(filename, custom_exts).is_some()
}

pub fn xmp_has_darktable_edits(xml: &str) -> bool {
    if !xml.contains("darktable:history") {
        return false;
    }
    if xml.contains("<darktable:history>") && xml.contains("<rdf:li") {
        return true;
    }
    // Also detect non-zero darktable:history_end attribute.
    if let Some(idx) = xml.find("darktable:history_end=\"") {
        let rest = &xml[idx + "darktable:history_end=\"".len()..];
        if let Some(end) = rest.find('"') {
            if let Ok(n) = rest[..end].trim().parse::<u32>() {
                return n > 0;
            }
        }
    }
    false
}

pub fn resolve_edit_source_from_parts<'a>(
    raw_file: Option<&'a FileEntryMeta>,
    jpeg_file: Option<&'a FileEntryMeta>,
    other_image_file: Option<&'a FileEntryMeta>,
    edit_sidecar_file: Option<&'a FileEntryMeta>,
) -> Option<&'a FileEntryMeta> {
    if let (Some(sc), Some(jpg)) = (edit_sidecar_file, jpeg_file) {
        let sc_lower = sc.name.replace('\\', "/").to_ascii_lowercase();
        let jpg_lower = jpg.name.replace('\\', "/").to_ascii_lowercase();
        let sc_base = sc_lower.rsplit('/').next().unwrap_or(&sc_lower);
        let jpg_base = jpg_lower.rsplit('/').next().unwrap_or(&jpg_lower);
        let prefix = format!("{}.", jpg_base);
        if sc_base.starts_with(&prefix) {
            return Some(jpg);
        }
        let prefix_full = format!("{}.", jpg_lower);
        if sc_lower.starts_with(&prefix_full) {
            return Some(jpg);
        }
    }
    raw_file.or(jpeg_file).or(other_image_file)
}

pub fn resolve_edit_source(photo: &PhotoUnit) -> Option<&FileEntryMeta> {
    resolve_edit_source_from_parts(
        photo.raw_file.as_ref(),
        photo.jpeg_file.as_ref(),
        photo.other_image_file.as_ref(),
        photo.edit_sidecar_file.as_ref(),
    )
}

pub fn resolve_editor_cli_path(editor: &EditorConfig) -> Option<String> {
    if editor.kind == EditorKind::Generic {
        return None;
    }
    if let Some(ref custom_cli) = editor.cli_path {
        if !custom_cli.trim().is_empty() {
            return Some(custom_cli.trim().to_string());
        }
    }
    let app = editor.app_path.trim();
    match editor.kind {
        EditorKind::RapidRaw => {
            if app.to_ascii_lowercase().ends_with(".app") {
                return Some(
                    Path::new(app)
                        .join("Contents/MacOS/RapidRAW")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if !app.is_empty() {
                return Some(app.to_string());
            }
            Some("RapidRAW".to_string())
        }
        EditorKind::Darktable => {
            if app.to_ascii_lowercase().ends_with(".app") {
                return Some(
                    Path::new(app)
                        .join("Contents/MacOS/darktable-cli")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if let Some(p) = Path::new(app).parent() {
                if !app.is_empty() {
                    let cand = if cfg!(target_os = "windows") {
                        p.join("darktable-cli.exe")
                    } else {
                        p.join("darktable-cli")
                    };
                    if cand.exists() {
                        return Some(cand.to_string_lossy().into_owned());
                    }
                }
            }
            Some("darktable-cli".to_string())
        }
        EditorKind::RawTherapee => {
            if app.to_ascii_lowercase().ends_with(".app") {
                return Some(
                    Path::new(app)
                        .join("Contents/MacOS/rawtherapee-cli")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if let Some(p) = Path::new(app).parent() {
                if !app.is_empty() {
                    let cand = if cfg!(target_os = "windows") {
                        p.join("rawtherapee-cli.exe")
                    } else {
                        p.join("rawtherapee-cli")
                    };
                    if cand.exists() {
                        return Some(cand.to_string_lossy().into_owned());
                    }
                }
            }
            Some("rawtherapee-cli".to_string())
        }
        EditorKind::Art => {
            if app.to_ascii_lowercase().ends_with(".app") {
                return Some(
                    Path::new(app)
                        .join("Contents/MacOS/ART-cli")
                        .to_string_lossy()
                        .into_owned(),
                );
            }
            if let Some(p) = Path::new(app).parent() {
                if !app.is_empty() {
                    let cand = if cfg!(target_os = "windows") {
                        p.join("ART-cli.exe")
                    } else {
                        p.join("ART-cli")
                    };
                    if cand.exists() {
                        return Some(cand.to_string_lossy().into_owned());
                    }
                }
            }
            Some("ART-cli".to_string())
        }
        EditorKind::Custom => {
            let tpl = editor.export_command_template.as_deref().unwrap_or("").trim();
            if tpl.is_empty() {
                None
            } else {
                parse_command_tokens(tpl).into_iter().next()
            }
        }
        EditorKind::Generic => None,
    }
}

pub fn check_editor_cli(editor: &EditorConfig) -> EditorCliInfo {
    let supports_headless_render = match editor.kind {
        EditorKind::Generic => false,
        EditorKind::Custom => editor
            .export_command_template
            .as_deref()
            .map(|s| !s.trim().is_empty())
            .unwrap_or(false),
        _ => true,
    };
    if !supports_headless_render {
        return EditorCliInfo {
            available: false,
            editor_kind: editor.kind,
            editor_name: editor.name.clone(),
            binary_path: String::new(),
            supports_headless_render: false,
        };
    }

    let binary_path = resolve_editor_cli_path(editor).unwrap_or_default();
    let available = resolve_command_exists(&binary_path).is_some();
    EditorCliInfo {
        available,
        editor_kind: editor.kind,
        editor_name: editor.name.clone(),
        binary_path,
        supports_headless_render: true,
    }
}

/// Splits a command template string into argv tokens respecting single and double quotes.
pub fn parse_command_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    current.push(c);
                }
            }
            None => match c {
                '\'' | '"' => quote = Some(c),
                c if c.is_whitespace() => {
                    if !current.is_empty() {
                        tokens.push(std::mem::take(&mut current));
                    }
                }
                '\\' => {
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                _ => current.push(c),
            },
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub async fn render_with_editor_cli(
    editor: &EditorConfig,
    source_file: &Path,
    sidecar_file: Option<&Path>,
    output_file: &Path,
    quality: u8,
) -> Result<()> {
    render_with_editor_cli_sized(editor, source_file, sidecar_file, output_file, quality, None)
        .await
}

pub async fn render_with_editor_cli_sized(
    editor: &EditorConfig,
    source_file: &Path,
    sidecar_file: Option<&Path>,
    output_file: &Path,
    quality: u8,
    max_edge: Option<u32>,
) -> Result<()> {
    let cli_info = check_editor_cli(editor);
    if !cli_info.supports_headless_render {
        bail!(
            "Configured editor \"{}\" does not support headless CLI rendering",
            editor.name
        );
    }
    if !cli_info.available {
        bail!(
            "{} CLI is not available at {}",
            editor.name,
            cli_info.binary_path
        );
    }

    let src = source_file.to_string_lossy().into_owned();
    let out_path = output_file.to_string_lossy().into_owned();
    let q_str = quality.to_string();
    let max_edge_str = max_edge.map(|e| e.to_string()).unwrap_or_default();

    let (program, args): (String, Vec<String>) = match editor.kind {
        EditorKind::RapidRaw => (
            cli_info.binary_path,
            vec![
                "export".to_string(),
                src,
                "--output".to_string(),
                out_path,
                "--format".to_string(),
                "jpg".to_string(),
                "--quality".to_string(),
                q_str,
                "--color-space".to_string(),
                "srgb".to_string(),
                "--keep-metadata".to_string(),
                "--on-conflict".to_string(),
                "overwrite".to_string(),
            ],
        ),
        EditorKind::Darktable => {
            let mut a = vec![src];
            if let Some(sc) = sidecar_file {
                if sc
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|e| e.eq_ignore_ascii_case("xmp"))
                    .unwrap_or(false)
                {
                    a.push(sc.to_string_lossy().into_owned());
                }
            }
            a.push(out_path);
            if let Some(edge) = max_edge {
                let edge_str = edge.to_string();
                a.push("--width".to_string());
                a.push(edge_str.clone());
                a.push("--height".to_string());
                a.push(edge_str);
            }
            a.push("--core".to_string());
            a.push("--conf".to_string());
            a.push(format!("plugins/imageio/format/jpeg/quality={}", q_str));
            (cli_info.binary_path, a)
        }
        EditorKind::RawTherapee | EditorKind::Art => {
            let mut a = vec![
                "-o".to_string(),
                out_path,
                format!("-j{}", q_str),
                "-Y".to_string(),
            ];
            if let Some(sc) = sidecar_file {
                let default_adjacent = PathBuf::from(format!("{}.{}", source_file.display(), match editor.kind {
                    EditorKind::Art => "arp",
                    _ => "pp3",
                }));
                if sc != default_adjacent {
                    a.push("-p".to_string());
                    a.push(sc.to_string_lossy().into_owned());
                }
            }
            a.push("-c".to_string());
            a.push(src);
            (cli_info.binary_path, a)
        }
        EditorKind::Custom => {
            let tpl = editor
                .export_command_template
                .as_deref()
                .unwrap_or("")
                .trim();
            let raw_tokens = parse_command_tokens(tpl);
            if raw_tokens.is_empty() {
                bail!("Custom export command template is empty");
            }
            let sc_str = sidecar_file
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default();
            let resolved: Vec<String> = raw_tokens
                .into_iter()
                .map(|tok| {
                    tok.replace("{source}", &src)
                        .replace("{sidecar}", &sc_str)
                        .replace("{output}", &out_path)
                        .replace("{quality}", &q_str)
                        .replace("{max_edge}", &max_edge_str)
                })
                .collect();
            (resolved[0].clone(), resolved[1..].to_vec())
        }
        EditorKind::Generic => bail!("Generic editor does not support headless rendering"),
    };

    let output = tokio::time::timeout(
        Duration::from_secs(120),
        Command::new(&program).args(&args).output(),
    )
    .await??;

    if !output.status.success() {
        bail!(
            "{} CLI exited with {}: {}",
            editor.name,
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

pub async fn open_in_editor(editor: &EditorConfig, target_path: &Path) -> Result<(bool, String)> {
    if !target_path.exists() {
        bail!("Target does not exist: {}", target_path.display());
    }

    let app_path = editor.app_path.trim();

    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("open");
        if !app_path.is_empty() {
            cmd.args(["-a", app_path]);
        }
        cmd.arg(target_path);
        let out = tokio::time::timeout(Duration::from_secs(5), cmd.output()).await;
        return match out {
            Ok(Ok(o)) if o.status.success() => Ok((
                true,
                format!("Opened in {}: {}", editor.name, target_path.display()),
            )),
            Ok(Ok(o)) => Ok((
                false,
                format!(
                    "Could not launch {} ({}): {}",
                    editor.name,
                    app_path,
                    String::from_utf8_lossy(&o.stderr).trim()
                ),
            )),
            Ok(Err(err)) => Ok((
                false,
                format!("Could not launch {} ({}): {}", editor.name, app_path, err),
            )),
            Err(_) => Ok((false, format!("Timed out launching {}.", editor.name))),
        };
    }

    #[cfg(not(target_os = "macos"))]
    {
        let launch_bin = if !app_path.is_empty() {
            Some(app_path.to_string())
        } else {
            resolve_editor_cli_path(editor)
        };
        if let Some(bin) = launch_bin {
            match Command::new(&bin).arg(target_path).spawn() {
                Ok(_) => Ok((
                    true,
                    format!("Opened in {}: {}", editor.name, target_path.display()),
                )),
                Err(err) => Ok((
                    false,
                    format!("Could not launch {} ({}): {}", editor.name, bin, err),
                )),
            }
        } else {
            #[cfg(target_os = "windows")]
            {
                let _ = Command::new("cmd")
                    .args(["/C", "start", ""])
                    .arg(target_path)
                    .spawn();
                return Ok((
                    true,
                    format!("Opened with system default: {}", target_path.display()),
                ));
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = Command::new("xdg-open").arg(target_path).spawn();
                return Ok((
                    true,
                    format!("Opened with system default: {}", target_path.display()),
                ));
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_builtin_and_custom_sidecars() {
        assert_eq!(
            detect_sidecar_editor_by_ext("IMG_001.DNG.rrdata", &[]),
            Some(EditorKind::RapidRaw)
        );
        assert_eq!(
            detect_sidecar_editor_by_ext("IMG_001.ARW.pp3", &[]),
            Some(EditorKind::RawTherapee)
        );
        assert_eq!(
            detect_sidecar_editor_by_ext("IMG_001.RAF.arp", &[]),
            Some(EditorKind::Art)
        );
        assert_eq!(
            detect_sidecar_editor_by_ext("IMG_001.CR3.dop", &[]),
            Some(EditorKind::Generic)
        );
        assert_eq!(
            detect_sidecar_editor_by_ext("IMG_001.NEF.myedit", &[".MYEDIT".to_string()]),
            Some(EditorKind::Custom)
        );
        assert_eq!(detect_sidecar_editor_by_ext("IMG_001.DNG.xmp", &[]), None);
    }

    #[test]
    fn detects_darktable_history_in_xmp() {
        let with_edits = r#"<x:xmpmeta><rdf:RDF><rdf:Description darktable:history_end="2"><darktable:history><rdf:Seq><rdf:li darktable:operation="exposure"/></rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        assert!(xmp_has_darktable_edits(with_edits));
        let empty = r#"<x:xmpmeta><rdf:RDF><rdf:Description xmp:Rating="4"/></rdf:RDF></x:xmpmeta>"#;
        assert!(!xmp_has_darktable_edits(empty));
    }

    #[test]
    fn parses_command_template_tokens() {
        let tokens = parse_command_tokens(
            r#"/usr/local/bin/my-cli --in "{source}" --sidecar '{sidecar}' --out "{output}" -q {quality}"#,
        );
        assert_eq!(
            tokens,
            vec![
                "/usr/local/bin/my-cli",
                "--in",
                "{source}",
                "--sidecar",
                "{sidecar}",
                "--out",
                "{output}",
                "-q",
                "{quality}"
            ]
        );
    }
}
