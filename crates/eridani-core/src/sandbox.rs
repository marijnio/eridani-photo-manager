use crate::config::{
    get_publish_staging_dir, get_publish_state_path, get_sandbox_root, load_config, save_config,
};
use crate::exif::reset_exif_memory_cache;
use crate::models::{
    AppConfig, AppConfigPatch, NasMode, PublishRulePatch, PublishSelectionMode, SandboxStatus,
};
use crate::publish::{clear_recent_publish_jobs, publish_album, update_album_publish_rule};
use anyhow::Result;
use chrono::DateTime;
use image::codecs::jpeg::JpegEncoder;
use image::RgbImage;
use std::path::Path;

#[derive(Clone, Copy)]
enum SceneMode {
    Alpine,
    Architectural,
    Analog,
    Coastal,
}

#[derive(Clone, Copy)]
struct SceneSpec {
    sky_top: [f32; 3],
    sky_mid: [f32; 3],
    sky_low: [f32; 3],
    sun_color: [f32; 3],
    sun_x: f32,
    sun_y: f32,
    ridge1: [u8; 3],
    ridge2: [u8; 3],
    ridge3: [u8; 3],
    mode: SceneMode,
    seed: i32,
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn render_sample_jpeg(spec: SceneSpec) -> Result<Vec<u8>> {
    let w = 1200u32;
    let h = 800u32;
    let wf = w as f32;
    let hf = h as f32;
    let s = (spec.seed % 5) as f32;
    let mut img = RgbImage::new(w, h);

    for y in 0..h {
        let yf = y as f32;
        let t = yf / hf;
        let sky = if t < 0.52 {
            lerp3(spec.sky_top, spec.sky_mid, t / 0.52)
        } else {
            lerp3(spec.sky_mid, spec.sky_low, (t - 0.52) / 0.48)
        };

        for x in 0..w {
            let xf = x as f32;
            let dx = xf - (spec.sun_x * wf / 100.0);
            let dy = yf - (spec.sun_y * hf / 100.0);
            let dist = (dx * dx + dy * dy).sqrt() / (0.42 * wf);
            let glow = (1.0 - dist).max(0.0).powf(2.2) * 0.72;

            let mut col = [
                (sky[0] + (spec.sun_color[0] - sky[0]) * glow).clamp(0.0, 255.0) as u8,
                (sky[1] + (spec.sun_color[1] - sky[1]) * glow).clamp(0.0, 255.0) as u8,
                (sky[2] + (spec.sun_color[2] - sky[2]) * glow).clamp(0.0, 255.0) as u8,
            ];

            match spec.mode {
                SceneMode::Architectural => {
                    let x1 = 160.0 + s * 35.0;
                    let x2 = 520.0 + ((spec.seed % 4) as f32) * 45.0;
                    if xf >= x1 && xf <= x1 + 240.0 && yf >= 120.0 {
                        col = spec.ridge1;
                    } else if xf > x1 + 240.0 && xf <= x1 + 262.0 && yf >= 120.0 {
                        col = [
                            spec.sun_color[0].clamp(0.0, 255.0) as u8,
                            spec.sun_color[1].clamp(0.0, 255.0) as u8,
                            spec.sun_color[2].clamp(0.0, 255.0) as u8,
                        ];
                    } else if xf >= x2 && xf <= x2 + 380.0 && yf >= 220.0 {
                        let in_win1 =
                            xf >= x2 + 52.0 && xf <= x2 + 162.0 && (280.0..=470.0).contains(&yf);
                        let in_win2 =
                            xf >= x2 + 195.0 && xf <= x2 + 305.0 && (280.0..=470.0).contains(&yf);
                        if !in_win1 && !in_win2 {
                            col = spec.ridge2;
                        }
                    }
                    if yf >= 650.0 {
                        col = spec.ridge3;
                    }
                }
                SceneMode::Analog => {
                    let shift = ((spec.seed % 4) as f32) * 30.0;
                    let b1_x = 120.0 + shift;
                    let b2_x = 310.0 + shift;
                    let b3_x = 545.0 + shift;
                    if yf >= 240.0 && xf >= b1_x && xf <= b1_x + 170.0 {
                        col = spec.ridge1;
                    }
                    if (165.0..240.0).contains(&yf)
                        && (xf - (b1_x + 85.0)).abs() <= (yf - 165.0) * (85.0 / 75.0)
                    {
                        col = spec.ridge1;
                    }
                    if yf >= 200.0 && xf >= b2_x && xf <= b2_x + 210.0 {
                        col = spec.ridge2;
                    }
                    if (125.0..200.0).contains(&yf)
                        && (xf - (b2_x + 105.0)).abs() <= (yf - 125.0) * (105.0 / 75.0)
                    {
                        col = spec.ridge2;
                    }
                    if yf >= 265.0 && xf >= b3_x && xf <= b3_x + 180.0 {
                        col = spec.ridge1;
                    }
                    if yf >= 545.0 {
                        col = spec.ridge3;
                    }
                }
                SceneMode::Alpine | SceneMode::Coastal => {
                    let off = s * 0.25;
                    let xn = xf / wf;
                    let r1 = 0.56
                        - 0.16 * (xn * 4.8 + off).sin().abs()
                        - 0.08 * (xn * 11.2 - off).cos().abs();
                    let r2 = 0.67
                        - 0.12 * (xn * 5.6 - off * 1.4).sin().abs()
                        - 0.05 * (xn * 13.0 + off).cos();
                    let r3 = 0.85 + 0.025 * (xn * 7.5 + off).sin();
                    if t >= r1 {
                        col = spec.ridge1;
                    }
                    if t >= r2 {
                        col = spec.ridge2;
                    }
                    if t >= r3 {
                        col = spec.ridge3;
                    }
                }
            }
            img.put_pixel(x, y, image::Rgb(col));
        }
    }

    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, 86).encode(
        img.as_raw(),
        w,
        h,
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(out)
}

fn wrap_jpeg_as_synthetic_dng(jpeg: &[u8]) -> Vec<u8> {
    let mut header = vec![0u8; 64];
    header[0] = b'I';
    header[1] = b'I';
    header[2..4].copy_from_slice(&42u16.to_le_bytes());
    header[4..8].copy_from_slice(&8u32.to_le_bytes());
    let marker = b"ERIDANI_SANDBOX_DNG_PREVIEW";
    header[16..16 + marker.len()].copy_from_slice(marker);
    header.extend_from_slice(jpeg);
    header
}

fn make_xmp(rating: i32, pick: &str, keywords: &[&str], label: Option<&str>) -> String {
    let eff_rating = if pick == "reject" { -1 } else { rating };
    let pick_attr = match pick {
        "pick" => r#" digiKam:PickLabel="3""#,
        "reject" => r#" digiKam:PickLabel="1""#,
        _ => "",
    };
    let label_attr = label
        .map(|l| format!(r#" xmp:Label="{}""#, l))
        .unwrap_or_default();
    let kws = keywords
        .iter()
        .map(|k| format!("        <rdf:li>{}</rdf:li>", k))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
  <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
    <rdf:Description rdf:about=""
      xmlns:xmp="http://ns.adobe.com/xap/1.0/"
      xmlns:dc="http://purl.org/dc/elements/1.1/"
      xmlns:digiKam="http://www.digikam.org/ns/1.0/"
      xmp:Rating="{}"{}{}>
      <dc:subject>
        <rdf:Bag>
{}
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
"#,
        eff_rating, label_attr, pick_attr, kws
    )
}

fn make_rrdata(exposure: f64, contrast: i32, temp: i32) -> String {
    serde_json::to_string_pretty(&serde_json::json!({
        "version": 1,
        "editor": "RapidRAW",
        "adjustments": {
            "exposure": exposure,
            "contrast": contrast,
            "temperature": temp,
            "highlights": -18,
            "shadows": 24
        },
        "updatedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    }))
    .unwrap_or_default()
}

fn write_with_time(path: &Path, data: &[u8], iso_date: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, data)?;
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso_date) {
        let secs = dt.timestamp().max(0) as u64;
        let sys_time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        if let Ok(fh) = std::fs::OpenOptions::new().write(true).open(path) {
            let _ = fh.set_modified(sys_time);
        }
    }
    Ok(())
}

pub fn get_sandbox_status() -> SandboxStatus {
    let config = load_config();
    let sandbox_root = get_sandbox_root();
    SandboxStatus {
        active: config.sandbox_active,
        exists: sandbox_root.exists(),
        sandbox_root: sandbox_root.to_string_lossy().into_owned(),
    }
}

pub async fn initialize_sandbox() -> Result<(AppConfig, SandboxStatus)> {
    let sandbox_root = get_sandbox_root();
    let local_root = sandbox_root.join("local");
    let nas_root = sandbox_root.join("nas");
    let sd_root = sandbox_root.join("sdcard");
    let photos_root = sandbox_root.join("synology-photos").join("Published");

    let _ = std::fs::remove_dir_all(&sandbox_root);
    std::fs::create_dir_all(&local_root)?;
    std::fs::create_dir_all(&nas_root)?;
    std::fs::create_dir_all(sd_root.join("DCIM").join("100LEICA"))?;
    std::fs::create_dir_all(&photos_root)?;

    // 1. Personal/2026/20260821 Tschengla — OUT OF SYNC
    let alpine = [
        SceneSpec { sky_top: [22., 32., 50.], sky_mid: [55., 76., 103.], sky_low: [201., 136., 91.], sun_color: [246., 192., 124.], sun_x: 72., sun_y: 42., ridge1: [40, 54, 73], ridge2: [27, 36, 48], ridge3: [16, 21, 28], mode: SceneMode::Alpine, seed: 1 },
        SceneSpec { sky_top: [29., 41., 59.], sky_mid: [79., 100., 122.], sky_low: [223., 178., 140.], sun_color: [255., 211., 153.], sun_x: 30., sun_y: 38., ridge1: [53, 69, 88], ridge2: [34, 45, 58], ridge3: [20, 26, 33], mode: SceneMode::Alpine, seed: 2 },
        SceneSpec { sky_top: [16., 24., 36.], sky_mid: [36., 55., 79.], sky_low: [121., 141., 163.], sun_color: [199., 217., 236.], sun_x: 55., sun_y: 30., ridge1: [36, 49, 64], ridge2: [24, 33, 44], ridge3: [13, 18, 24], mode: SceneMode::Alpine, seed: 3 },
        SceneSpec { sky_top: [36., 27., 37.], sky_mid: [104., 68., 78.], sky_low: [223., 153., 101.], sun_color: [255., 190., 125.], sun_x: 65., sun_y: 48., ridge1: [56, 42, 53], ridge2: [35, 27, 35], ridge3: [19, 15, 20], mode: SceneMode::Alpine, seed: 4 },
    ];
    let tschengla = "Personal/2026/20260821 Tschengla";
    for (i, spec) in alpine.iter().enumerate() {
        let stem = format!("L1004{}", 210 + i);
        let jpg = render_sample_jpeg(*spec)?;
        let dng = wrap_jpeg_as_synthetic_dng(&jpg);
        let ts = format!("2026-08-21T17:{:02}:00.000Z", 12 + i * 7);
        write_with_time(&local_root.join(tschengla).join(format!("{}.DNG", stem)), &dng, &ts)?;
        write_with_time(&local_root.join(tschengla).join(format!("{}.JPG", stem)), &jpg, &ts)?;
        if i < 3 {
            write_with_time(&nas_root.join(tschengla).join(format!("{}.DNG", stem)), &dng, &ts)?;
            write_with_time(&nas_root.join(tschengla).join(format!("{}.JPG", stem)), &jpg, &ts)?;
        }
        if i == 0 || i == 1 {
            write_with_time(
                &local_root.join(tschengla).join(format!("{}.DNG.rrdata", stem)),
                make_rrdata(0.35 + (i as f64) * 0.15, 14, 5600).as_bytes(),
                "2026-08-22T09:15:00.000Z",
            )?;
            write_with_time(
                &local_root.join(tschengla).join(format!("{}.DNG.xmp", stem)),
                make_xmp(5 - i as i32, "pick", &["Alps", "Tschengla", "Vorarlberg"], Some("Yellow")).as_bytes(),
                "2026-08-22T09:15:00.000Z",
            )?;
        }
        if i == 0 {
            write_with_time(&sd_root.join("DCIM/100LEICA").join(format!("{}.DNG", stem)), &dng, &ts)?;
            write_with_time(&sd_root.join("DCIM/100LEICA").join(format!("{}.JPG", stem)), &jpg, &ts)?;
        }
    }

    // 2. Work/2026/20260904 Studio Noord — LOCAL ONLY (DNG-only preview included)
    let work = [
        SceneSpec { sky_top: [29., 30., 33.], sky_mid: [46., 49., 54.], sky_low: [74., 77., 84.], sun_color: [231., 198., 151.], sun_x: 25., sun_y: 20., ridge1: [21, 22, 24], ridge2: [35, 38, 43], ridge3: [14, 15, 17], mode: SceneMode::Architectural, seed: 11 },
        SceneSpec { sky_top: [36., 34., 32.], sky_mid: [61., 57., 53.], sky_low: [102., 94., 85.], sun_color: [243., 210., 162.], sun_x: 70., sun_y: 25., ridge1: [25, 24, 22], ridge2: [44, 41, 38], ridge3: [16, 15, 14], mode: SceneMode::Architectural, seed: 12 },
        SceneSpec { sky_top: [22., 27., 32.], sky_mid: [41., 52., 62.], sky_low: [73., 90., 105.], sun_color: [205., 224., 238.], sun_x: 40., sun_y: 18., ridge1: [17, 22, 26], ridge2: [31, 40, 48], ridge3: [11, 14, 17], mode: SceneMode::Architectural, seed: 13 },
    ];
    let work_rel = "Work/2026/20260904 Studio Noord";
    for (i, spec) in work.iter().enumerate() {
        let stem = format!("DSC09{}", 100 + i);
        let jpg = render_sample_jpeg(*spec)?;
        let dng = wrap_jpeg_as_synthetic_dng(&jpg);
        let ts = format!("2026-09-04T11:{:02}:00.000Z", 20 + i * 9);
        write_with_time(&local_root.join(work_rel).join(format!("{}.DNG", stem)), &dng, &ts)?;
        if i != 1 {
            write_with_time(&local_root.join(work_rel).join(format!("{}.JPG", stem)), &jpg, &ts)?;
        }
        write_with_time(
            &local_root.join(work_rel).join(format!("{}.DNG.xmp", stem)),
            make_xmp(if i == 2 { 0 } else { 4 }, if i == 2 { "reject" } else { "pick" }, &["Client", "Architecture", "Amsterdam"], None).as_bytes(),
            &ts,
        )?;
    }

    // 3. Analog/2026/20260712 Portra 400 Amsterdam — SYNCED & PUBLISHED
    let analog = [
        SceneSpec { sky_top: [62., 78., 92.], sky_mid: [185., 156., 122.], sky_low: [229., 190., 147.], sun_color: [255., 224., 176.], sun_x: 68., sun_y: 36., ridge1: [77, 58, 51], ridge2: [51, 39, 34], ridge3: [30, 25, 23], mode: SceneMode::Analog, seed: 21 },
        SceneSpec { sky_top: [76., 87., 92.], sky_mid: [196., 166., 130.], sky_low: [232., 196., 153.], sun_color: [255., 223., 176.], sun_x: 32., sun_y: 40., ridge1: [89, 66, 56], ridge2: [58, 44, 38], ridge3: [33, 28, 26], mode: SceneMode::Analog, seed: 22 },
        SceneSpec { sky_top: [53., 64., 75.], sky_mid: [154., 132., 112.], sky_low: [215., 176., 138.], sun_color: [255., 212., 160.], sun_x: 52., sun_y: 32., ridge1: [65, 50, 44], ridge2: [41, 32, 29], ridge3: [23, 19, 18], mode: SceneMode::Analog, seed: 23 },
    ];
    let analog_rel = "Analog/2026/20260712 Portra 400 Amsterdam";
    for (i, spec) in analog.iter().enumerate() {
        let stem = format!("ROLL042_0{}", i + 1);
        let jpg = render_sample_jpeg(*spec)?;
        let ts = format!("2026-07-12T18:{:02}:00.000Z", 10 + i * 5);
        write_with_time(&local_root.join(analog_rel).join(format!("{}.JPG", stem)), &jpg, &ts)?;
        write_with_time(&nas_root.join(analog_rel).join(format!("{}.JPG", stem)), &jpg, &ts)?;
    }

    // 4. Personal/2025/20251018 Texel Dunes — NAS ONLY
    let coastal = [
        SceneSpec { sky_top: [22., 37., 52.], sky_mid: [58., 93., 115.], sky_low: [194., 159., 126.], sun_color: [245., 210., 164.], sun_x: 48., sun_y: 46., ridge1: [73, 78, 76], ridge2: [46, 54, 54], ridge3: [25, 32, 34], mode: SceneMode::Coastal, seed: 31 },
        SceneSpec { sky_top: [27., 44., 59.], sky_mid: [72., 108., 130.], sky_low: [211., 174., 138.], sun_color: [255., 221., 178.], sun_x: 60., sun_y: 42., ridge1: [83, 87, 84], ridge2: [51, 59, 59], ridge3: [29, 36, 38], mode: SceneMode::Coastal, seed: 32 },
    ];
    let nas_only = "Personal/2025/20251018 Texel Dunes";
    for (i, spec) in coastal.iter().enumerate() {
        let stem = format!("L1002{}", 800 + i);
        let jpg = render_sample_jpeg(*spec)?;
        let dng = wrap_jpeg_as_synthetic_dng(&jpg);
        let ts = format!("2025-10-18T07:{:02}:00.000Z", 42 + i * 6);
        write_with_time(&nas_root.join(nas_only).join(format!("{}.DNG", stem)), &dng, &ts)?;
        write_with_time(&nas_root.join(nas_only).join(format!("{}.JPG", stem)), &jpg, &ts)?;
    }

    // 5. SD Card — 4 brand new shots across two dates
    let sd_shots = [
        ("L1005101", "2026-12-24T15:30:00.000Z", SceneSpec { sky_top: [20., 30., 46.], sky_mid: [45., 71., 102.], sky_low: [217., 150., 96.], sun_color: [255., 209., 148.], sun_x: 50., sun_y: 44., ridge1: [35, 50, 69], ridge2: [23, 33, 46], ridge3: [13, 19, 26], mode: SceneMode::Alpine, seed: 41 }),
        ("L1005102", "2026-12-24T15:36:00.000Z", SceneSpec { sky_top: [26., 35., 52.], sky_mid: [58., 84., 115.], sky_low: [229., 164., 109.], sun_color: [255., 217., 163.], sun_x: 38., sun_y: 42., ridge1: [42, 58, 77], ridge2: [27, 38, 51], ridge3: [15, 22, 30], mode: SceneMode::Alpine, seed: 42 }),
        ("L1005103", "2026-12-24T15:48:00.000Z", SceneSpec { sky_top: [19., 28., 41.], sky_mid: [49., 68., 92.], sky_low: [194., 131., 90.], sun_color: [245., 190., 133.], sun_x: 66., sun_y: 45., ridge1: [34, 47, 63], ridge2: [22, 31, 42], ridge3: [12, 17, 24], mode: SceneMode::Alpine, seed: 43 }),
        ("L1005201", "2026-12-26T10:15:00.000Z", SceneSpec { sky_top: [33., 34., 36.], sky_mid: [60., 62., 66.], sky_low: [105., 108., 114.], sun_color: [240., 207., 159.], sun_x: 28., sun_y: 24., ridge1: [23, 24, 26], ridge2: [39, 41, 45], ridge3: [16, 17, 19], mode: SceneMode::Architectural, seed: 44 }),
    ];
    for (stem, date, spec) in sd_shots {
        let jpg = render_sample_jpeg(spec)?;
        let dng = wrap_jpeg_as_synthetic_dng(&jpg);
        write_with_time(&sd_root.join("DCIM/100LEICA").join(format!("{}.DNG", stem)), &dng, date)?;
        write_with_time(&sd_root.join("DCIM/100LEICA").join(format!("{}.JPG", stem)), &jpg, date)?;
    }

    let _ = std::fs::remove_file(get_publish_state_path());
    let _ = std::fs::remove_dir_all(get_publish_staging_dir());
    clear_recent_publish_jobs();
    reset_exif_memory_cache();

    let updated = save_config(AppConfigPatch {
        local_root: Some(local_root.to_string_lossy().into_owned()),
        nas_mode: Some(NasMode::Local),
        nas_local_path: Some(nas_root.to_string_lossy().into_owned()),
        synology_photos_local_path: Some(photos_root.to_string_lossy().into_owned()),
        extra_device_paths: Some(vec![sd_root.to_string_lossy().into_owned()]),
        sandbox_active: Some(true),
        ..Default::default()
    })?;

    update_album_publish_rule(
        &updated,
        analog_rel,
        PublishRulePatch {
            enabled: Some(true),
            selection_mode: Some(PublishSelectionMode::AllNonRejected),
            min_rating: None,
        },
    )
    .await?;
    publish_album(&updated, analog_rel).await;

    update_album_publish_rule(
        &updated,
        tschengla,
        PublishRulePatch {
            enabled: Some(true),
            selection_mode: Some(PublishSelectionMode::AllNonRejected),
            min_rating: None,
        },
    )
    .await?;

    let status = SandboxStatus {
        active: true,
        sandbox_root: sandbox_root.to_string_lossy().into_owned(),
        exists: true,
    };
    Ok((updated, status))
}
