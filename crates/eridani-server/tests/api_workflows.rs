use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use tower::ServiceExt;

async fn send_json(
    app: &axum::Router,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let req_body = if let Some(val) = body {
        builder = builder.header("content-type", "application/json");
        Body::from(val.to_string())
    } else {
        Body::empty()
    };
    let req = builder.body(req_body).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    let parsed: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

async fn send_raw(app: &axum::Router, uri: &str) -> (StatusCode, Option<String>, Vec<u8>) {
    let req = Request::builder()
        .method(Method::GET)
        .uri(uri)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let ct = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let bytes = res.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, ct, bytes)
}

#[tokio::test]
async fn end_to_end_phase1_and_phase2_workflows() {
    let tmp = tempfile::TempDir::new().unwrap();
    let prev = std::env::var("ERIDANI_HOME").ok();
    std::env::set_var("ERIDANI_HOME", tmp.path());

    let app = eridani_server::build_router();

    // 0. Health check
    let (status, health) = send_json(&app, Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["runtime"], "rust");

    // 1. Initialize sandbox
    let (status, init) = send_json(&app, Method::POST, "/api/sandbox/init", None).await;
    assert_eq!(status, StatusCode::OK);
    // Isolate test from any RapidRAW.app installed on the host so synthetic sandbox DNGs use the embedded preview renderer.
    let (cfg_status, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({ "rapidRawAppPath": "/nonexistent/RapidRAW" })),
    )
    .await;
    assert_eq!(cfg_status, StatusCode::OK);
    let cfg = init["config"].clone();
    let local_root = cfg["localRoot"].as_str().unwrap().to_string();
    let pub_root = cfg["synologyPhotosLocalPath"].as_str().unwrap().to_string();

    // 2. Verify all 4 album sync states
    let (status, albums_resp) = send_json(&app, Method::GET, "/api/albums", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(albums_resp["nasReachable"], true);
    let albums = albums_resp["albums"].as_array().unwrap();
    assert_eq!(albums.len(), 4);

    let by_id: HashMap<&str, &Value> = albums
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a))
        .collect();
    assert_eq!(
        by_id["Personal/2026/20260821 Tschengla"]["syncStatus"],
        "out_of_sync"
    );
    assert_eq!(
        by_id["Work/2026/20260904 Studio Noord"]["syncStatus"],
        "local_only"
    );
    assert_eq!(
        by_id["Analog/2026/20260712 Portra 400 Amsterdam"]["syncStatus"],
        "synced"
    );
    assert_eq!(
        by_id["Personal/2025/20251018 Texel Dunes"]["syncStatus"],
        "nas_only"
    );

    // 3. Percent-encoded %2F album detail + DNG-only embedded preview WebP thumbnail
    let work_uri = format!(
        "/api/albums/{}",
        urlencoding::encode("Work/2026/20260904 Studio Noord")
    );
    let (status, work_detail) = send_json(&app, Method::GET, &work_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    let dng_only = work_detail["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p.get("rawFile").is_some() && p.get("jpegFile").is_none())
        .expect("Expected a DNG-only photo in Studio Noord");
    let thumb_url = dng_only["thumbnailUrl"].as_str().unwrap();
    let req_t = Request::builder()
        .method(Method::GET)
        .uri(thumb_url)
        .body(Body::empty())
        .unwrap();
    let res_t = app.clone().oneshot(req_t).await.unwrap();
    assert_eq!(res_t.status(), StatusCode::OK);
    assert_eq!(
        res_t.headers().get("content-type").and_then(|v| v.to_str().ok()),
        Some("image/webp")
    );
    let etag = res_t
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("Expected ETag header on thumbnail")
        .to_string();
    let t_bytes = res_t.into_body().collect().await.unwrap().to_bytes().to_vec();
    assert!(t_bytes.len() > 200);

    // Second request with If-None-Match should return 304 Not Modified
    let req_304 = Request::builder()
        .method(Method::GET)
        .uri(thumb_url)
        .header("if-none-match", &etag)
        .body(Body::empty())
        .unwrap();
    let res_304 = app.clone().oneshot(req_304).await.unwrap();
    assert_eq!(res_304.status(), StatusCode::NOT_MODIFIED);

    // 3b. Atomic .xmp rating / flag endpoint
    let dng_photo_id = dng_only["id"].as_str().unwrap();
    let rate_uri = format!(
        "/api/albums/{}/photos/{}/rating",
        urlencoding::encode("Work/2026/20260904 Studio Noord"),
        urlencoding::encode(dng_photo_id)
    );
    let (r_status, r_json) = send_json(
        &app,
        Method::POST,
        &rate_uri,
        Some(json!({ "rating": 4, "pickFlag": "pick" })),
    )
    .await;
    assert_eq!(r_status, StatusCode::OK);
    assert_eq!(r_json["ok"], true);
    assert_eq!(r_json["xmp"]["rating"], 4);
    assert_eq!(r_json["xmp"]["pickFlag"], "pick");
    let (_, work_after_rate) = send_json(&app, Method::GET, &work_uri, None).await;
    let rated_photo = work_after_rate["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == dng_photo_id)
        .unwrap();
    assert_eq!(rated_photo["xmp"]["rating"], 4);
    assert_eq!(rated_photo["xmp"]["pickFlag"], "pick");

    // 3c. SSE /api/events header check + cancel nonexistent job
    let req_sse = Request::builder()
        .method(Method::GET)
        .uri("/api/events")
        .body(Body::empty())
        .unwrap();
    let res_sse = app.clone().oneshot(req_sse).await.unwrap();
    assert_eq!(res_sse.status(), StatusCode::OK);
    let sse_ct = res_sse
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        sse_ct.starts_with("text/event-stream"),
        "Expected text/event-stream, got {}",
        sse_ct
    );

    let (c_status, c_json) =
        send_json(&app, Method::POST, "/api/jobs/nonexistent/cancel", None).await;
    assert_eq!(c_status, StatusCode::OK);
    assert_eq!(c_json["ok"], false);
    assert_eq!(c_json["jobId"], "nonexistent");

    // Verify Phase 2 initial seeded publish state BEFORE Phase 1 offloads Tschengla
    let (status, p_status1) = send_json(&app, Method::GET, "/api/publish/status", None).await;
    assert_eq!(status, StatusCode::OK);
    let p_map1: HashMap<&str, &Value> = p_status1["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["albumId"].as_str().unwrap(), a))
        .collect();
    assert_eq!(
        p_map1["Analog/2026/20260712 Portra 400 Amsterdam"]["status"],
        "published"
    );
    assert_eq!(
        p_map1["Personal/2026/20260821 Tschengla"]["status"],
        "unpublished"
    );
    assert_eq!(
        p_map1["Work/2026/20260904 Studio Noord"]["status"],
        "disabled"
    );

    // 4. Phase 2 Publish lifecycle on Tschengla
    let tschengla_enc = urlencoding::encode("Personal/2026/20260821 Tschengla");
    let (status, pub_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", tschengla_enc),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pub_res["status"], "completed", "pub_res={}", pub_res);
    assert_eq!(pub_res["renderedCount"], 4);
    assert_eq!(pub_res["skippedCount"], 0);

    let tschengla_pub_dir = std::path::Path::new(&pub_root).join("Personal/2026/20260821 Tschengla");
    let mut pub_files: Vec<String> = std::fs::read_dir(&tschengla_pub_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    pub_files.sort();
    assert_eq!(
        pub_files,
        vec!["L1004210.jpg", "L1004211.jpg", "L1004212.jpg", "L1004213.jpg"]
    );

    // Mutate L1004210.DNG.rrdata -> stale (toRenderCount: 1)
    let rrdata_path =
        std::path::Path::new(&local_root).join("Personal/2026/20260821 Tschengla/L1004210.DNG.rrdata");
    let prev_rr = std::fs::read_to_string(&rrdata_path).unwrap();
    std::fs::write(&rrdata_path, format!("{}\n", prev_rr)).unwrap();
    let future = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&rrdata_path)
        .unwrap()
        .set_modified(future)
        .unwrap();

    let (_, p_status2) = send_json(&app, Method::GET, "/api/publish/status", None).await;
    let t2 = p_status2["albums"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["albumId"] == "Personal/2026/20260821 Tschengla")
        .unwrap();
    assert_eq!(t2["status"], "stale");
    assert_eq!(t2["toRenderCount"], 1);

    // Incremental re-publish -> 1 rendered, 3 skipped
    let (_, repub) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", tschengla_enc),
        None,
    )
    .await;
    assert_eq!(repub["status"], "completed");
    assert_eq!(repub["renderedCount"], 1);
    assert_eq!(repub["skippedCount"], 3);

    // Change filter to min_rating: 5 -> toRemoveCount: 3 -> rsync --delete prunes
    let (_, rule_res) = send_json(
        &app,
        Method::PUT,
        &format!("/api/publish/albums/{}/rule", tschengla_enc),
        Some(json!({ "selectionMode": "min_rating", "minRating": 5 })),
    )
    .await;
    assert_eq!(rule_res["status"], "stale");
    assert_eq!(rule_res["toRemoveCount"], 3);

    let (_, pruned) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", tschengla_enc),
        None,
    )
    .await;
    assert_eq!(pruned["status"], "completed");
    assert_eq!(pruned["removedCount"], 3);
    let after_prune: Vec<String> = std::fs::read_dir(&tschengla_pub_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(after_prune, vec!["L1004210.jpg"]);

    // Unpublish removes folder and disables rule
    let (_, unpub) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/unpublish", tschengla_enc),
        Some(json!({ "deleteRemote": true })),
    )
    .await;
    assert_eq!(unpub["ok"], true);
    assert!(!tschengla_pub_dir.exists());

    // 5. Phase 1 Sync diff -> Offload safety refusal -> Push -> Offload -> Pull
    let (status, diff) = send_json(
        &app,
        Method::POST,
        "/api/sync/diff",
        Some(json!({ "albumId": "Personal/2026/20260821 Tschengla", "direction": "push" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(diff["totalChanges"].as_u64().unwrap() >= 4);

    let (_, bad_offload) = send_json(
        &app,
        Method::POST,
        "/api/sync/offload",
        Some(json!({ "albumId": "Personal/2026/20260821 Tschengla" })),
    )
    .await;
    assert_eq!(bad_offload["status"], "failed");

    let (_, push_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/push",
        Some(json!({ "albumId": "Personal/2026/20260821 Tschengla" })),
    )
    .await;
    assert_eq!(push_res["status"], "completed");

    let (_, offload_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/offload",
        Some(json!({ "albumId": "Personal/2026/20260821 Tschengla" })),
    )
    .await;
    assert_eq!(offload_res["status"], "completed");

    // Offline cover warmed into redb before local copy was deleted
    let (cov_status, cov_ct, cov_bytes) =
        send_raw(&app, &format!("/api/albums/{}/cover/0", tschengla_enc)).await;
    assert_eq!(cov_status, StatusCode::OK);
    assert_eq!(cov_ct.as_deref(), Some("image/webp"));
    assert!(cov_bytes.len() > 200);

    let (_, pull_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/pull",
        Some(json!({ "albumId": "Personal/2025/20251018 Texel Dunes" })),
    )
    .await;
    assert_eq!(pull_res["status"], "completed");

    let (_, after_sync) = send_json(&app, Method::GET, "/api/albums", None).await;
    let after_map: HashMap<&str, &Value> = after_sync["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a))
        .collect();
    assert_eq!(
        after_map["Personal/2026/20260821 Tschengla"]["syncStatus"],
        "nas_only"
    );
    assert_eq!(
        after_map["Personal/2025/20251018 Texel Dunes"]["syncStatus"],
        "synced"
    );

    // 6. SD Card ingest + duplicate detection + path containment 403
    let (_, dev_res) = send_json(&app, Method::GET, "/api/ingest/devices", None).await;
    let devices = dev_res["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    let dev_id = devices[0]["id"].as_str().unwrap();

    let (bad_status, _, _) = send_raw(
        &app,
        &format!("/api/ingest/devices/{}/thumb?file=/etc/passwd", dev_id),
    )
    .await;
    assert_eq!(bad_status, StatusCode::FORBIDDEN);

    let (_, scan) = send_json(
        &app,
        Method::GET,
        &format!("/api/ingest/devices/{}/scan", dev_id),
        None,
    )
    .await;
    assert_eq!(scan["totalPhotos"], 5);
    assert_eq!(scan["alreadyImportedPhotos"], 1);
    assert_eq!(scan["newPhotos"], 4);

    let new_ids: Vec<String> = scan["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["photos"].as_array().unwrap().iter())
        .filter(|p| !p["alreadyImported"].as_bool().unwrap())
        .take(3)
        .map(|p| p["id"].as_str().unwrap().to_string())
        .collect();

    let (status, ingest_res) = send_json(
        &app,
        Method::POST,
        "/api/ingest/run",
        Some(json!({
            "deviceId": dev_id,
            "photoIds": new_ids,
            "category": "Personal",
            "year": "2026",
            "albumFolderName": "20261224 Winter Alps",
            "skipAlreadyImported": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ingest_res["copiedPhotos"], 3);
    assert_eq!(ingest_res["copiedFiles"], 6);

    // 7. Raw/ subfolder grouping + .rrdata metadata merge + %2F thumbnail + recursive offload
    let raw_album_id = "Personal/2026/20261227 Raw Subfolder Test";
    let raw_album_dir = std::path::Path::new(&local_root).join(raw_album_id);
    let raw_subdir = raw_album_dir.join("Raw");
    std::fs::create_dir_all(&raw_subdir).unwrap();

    let src_work_dir = std::path::Path::new(&local_root).join("Work/2026/20260904 Studio Noord");
    let sample_dng = std::fs::read_dir(&src_work_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("dng")).unwrap_or(false))
        .unwrap();
    let src_analog_dir = std::path::Path::new(&local_root).join("Analog/2026/20260712 Portra 400 Amsterdam");
    let sample_jpg = std::fs::read_dir(&src_analog_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("jpg")).unwrap_or(false))
        .unwrap();

    // Paired shot: root JPG + Raw/DNG + Raw/rrdata + Raw/xmp
    std::fs::copy(&sample_jpg, raw_album_dir.join("R0001323.JPG")).unwrap();
    std::fs::copy(&sample_dng, raw_subdir.join("R0001323.DNG")).unwrap();
    std::fs::write(raw_subdir.join("R0001323.DNG.rrdata"), r#"{"edit":true}"#).unwrap();
    std::fs::write(
        raw_subdir.join("R0001323.DNG.xmp"),
        r#"<rdf:Description xmp:Rating="4" digiKam:PickLabel="3" />"#,
    )
    .unwrap();

    // RAW-only shot inside Raw/ with .rrdata rating/tags only (no .xmp)
    std::fs::copy(&sample_dng, raw_subdir.join("R0001324.DNG")).unwrap();
    std::fs::write(
        raw_subdir.join("R0001324.DNG.rrdata"),
        r#"{"version":1,"rating":4,"tags":["Christmas"],"adjustments":{}}"#,
    )
    .unwrap();

    let raw_uri = format!("/api/albums/{}", urlencoding::encode(raw_album_id));
    let (status, raw_detail) = send_json(&app, Method::GET, &raw_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    let raw_photos = raw_detail["photos"].as_array().unwrap();
    assert_eq!(raw_photos.len(), 2);
    assert_eq!(raw_detail["rawCount"], 2);
    assert_eq!(raw_detail["jpegCount"], 1);
    assert_eq!(raw_detail["editedCount"], 2);

    let paired = raw_photos.iter().find(|p| p["id"] == "R0001323").unwrap();
    assert_eq!(paired["rawFile"]["name"], "Raw/R0001323.DNG");
    assert_eq!(paired["jpegFile"]["name"], "R0001323.JPG");
    assert_eq!(paired["rrdataFile"]["name"], "Raw/R0001323.DNG.rrdata");
    assert_eq!(paired["xmpFile"]["name"], "Raw/R0001323.DNG.xmp");
    assert_eq!(paired["xmp"]["rating"], 4);
    assert_eq!(paired["xmp"]["pickFlag"], "pick");

    let raw_only = raw_photos.iter().find(|p| p["id"] == "R0001324").unwrap();
    assert_eq!(raw_only["rawFile"]["name"], "Raw/R0001324.DNG");
    assert!(raw_only.get("jpegFile").is_none());
    assert_eq!(raw_only["xmp"]["rating"], 4);
    assert_eq!(raw_only["xmp"]["keywords"], json!(["Christmas"]));

    let raw_thumb_url = raw_only["thumbnailUrl"].as_str().unwrap();
    let (rt_status, rt_ct, rt_bytes) = send_raw(&app, raw_thumb_url).await;
    assert_eq!(rt_status, StatusCode::OK);
    assert_eq!(rt_ct.as_deref(), Some("image/webp"));
    assert!(rt_bytes.len() > 200);

    let (_, raw_diff) = send_json(
        &app,
        Method::POST,
        "/api/sync/diff",
        Some(json!({ "albumId": raw_album_id, "direction": "push" })),
    )
    .await;
    let mut diff_paths: Vec<String> = raw_diff["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["relativePath"].as_str().unwrap().to_string())
        .collect();
    diff_paths.sort();
    assert_eq!(
        diff_paths,
        vec![
            "R0001323.JPG",
            "Raw/R0001323.DNG",
            "Raw/R0001323.DNG.rrdata",
            "Raw/R0001323.DNG.xmp",
            "Raw/R0001324.DNG",
            "Raw/R0001324.DNG.rrdata",
        ]
    );

    let (_, raw_push) = send_json(
        &app,
        Method::POST,
        "/api/sync/push",
        Some(json!({ "albumId": raw_album_id })),
    )
    .await;
    assert_eq!(raw_push["status"], "completed");

    let (_, raw_offload) = send_json(
        &app,
        Method::POST,
        "/api/sync/offload",
        Some(json!({ "albumId": raw_album_id })),
    )
    .await;
    assert_eq!(raw_offload["status"], "completed");
    assert_eq!(raw_offload["transferredCount"], 6);
    assert!(raw_offload["bytesTransferred"].as_u64().unwrap() > 0);

    // 8. RapidRAW edited DNG preview rendering, dual-variant caching, invalidation, batch job, and 503 fallback
    let preview_album_id = "Personal/2026/20261227 RapidRAW Preview Test";
    let preview_album_dir = std::path::Path::new(&local_root).join(preview_album_id);
    let preview_raw_dir = preview_album_dir.join("Raw");
    std::fs::create_dir_all(&preview_raw_dir).unwrap();

    let mut analog_jpgs: Vec<std::path::PathBuf> = std::fs::read_dir(&src_analog_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("jpg"))
                .unwrap_or(false)
        })
        .collect();
    analog_jpgs.sort();
    assert!(analog_jpgs.len() >= 2);
    let orig_jpg_fixture = &analog_jpgs[0];
    let edited_jpg_fixture = &analog_jpgs[1];

    // Paired shot (root JPG + Raw/DNG + Raw/DNG.rrdata)
    std::fs::copy(orig_jpg_fixture, preview_album_dir.join("PAIR01.JPG")).unwrap();
    std::fs::copy(&sample_dng, preview_raw_dir.join("PAIR01.DNG")).unwrap();
    let pair_rr_path = preview_raw_dir.join("PAIR01.DNG.rrdata");
    std::fs::write(&pair_rr_path, r#"{"version":1,"exposure":0.75}"#).unwrap();

    // Second edited DNG-only shot for batch render-previews test
    std::fs::copy(&sample_dng, preview_album_dir.join("DNGONLY01.DNG")).unwrap();
    std::fs::write(
        preview_album_dir.join("DNGONLY01.DNG.rrdata"),
        r#"{"version":1,"exposure":-0.5}"#,
    )
    .unwrap();

    let preview_album_uri = format!("/api/albums/{}", urlencoding::encode(preview_album_id));

    // 8a. With nonexistent RapidRAW CLI -> rapidRawCliAvailable: false & 503 on edited-preview
    let (status, detail_no_cli) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail_no_cli["rapidRawCliAvailable"], false);
    let pair_no_cli = detail_no_cli["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "PAIR01")
        .unwrap();
    let pair_edited_url_v1 = pair_no_cli["editedThumbnailUrl"].as_str().unwrap().to_string();
    assert!(pair_edited_url_v1.contains("?v="));
    assert_eq!(pair_no_cli["editedPreviewCached"], false);

    let (unavail_status, _, _) =
        send_raw(&app, &format!("{}&variant=preview", pair_edited_url_v1)).await;
    assert_eq!(unavail_status, StatusCode::SERVICE_UNAVAILABLE);

    // 8b. Point rapidRawAppPath to a mock CLI script that records invoked source paths
    let mock_dir = tempfile::TempDir::new().unwrap();
    let calls_log = mock_dir.path().join("calls.log");
    let mock_cli = mock_dir.path().join("mock-rapidraw");
    let mock_script = format!(
        "#!/bin/sh\n\
         src=\"$2\"\n\
         out=\"\"\n\
         while [ $# -gt 0 ]; do\n\
           if [ \"$1\" = \"--output\" ]; then\n\
             out=\"$2\"\n\
             shift 2\n\
           else\n\
             shift\n\
           fi\n\
         done\n\
         printf '%s\\n' \"$src\" >> '{}'\n\
         cp '{}' \"$out\"\n",
        calls_log.display(),
        edited_jpg_fixture.display()
    );
    std::fs::write(&mock_cli, mock_script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&mock_cli).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&mock_cli, perms).unwrap();
    }

    let (cfg_status, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({ "rapidRawAppPath": mock_cli.to_string_lossy() })),
    )
    .await;
    assert_eq!(cfg_status, StatusCode::OK);

    let (status, detail_with_cli) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail_with_cli["rapidRawCliAvailable"], true);

    let pair_orig_thumb_url = detail_with_cli["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "PAIR01")
        .unwrap()["thumbnailUrl"]
        .as_str()
        .unwrap()
        .to_string();
    let (orig_status, orig_ct, orig_bytes) =
        send_raw(&app, &format!("{}?variant=preview", pair_orig_thumb_url)).await;
    assert_eq!(orig_status, StatusCode::OK);
    assert_eq!(orig_ct.as_deref(), Some("image/webp"));

    // Request edited preview -> 200 WebP, distinct from unedited JPG, mock CLI invoked once with Raw/PAIR01.DNG
    let req_ed = Request::builder()
        .method(Method::GET)
        .uri(format!("{}&variant=preview", pair_edited_url_v1))
        .body(Body::empty())
        .unwrap();
    let res_ed = app.clone().oneshot(req_ed).await.unwrap();
    assert_eq!(res_ed.status(), StatusCode::OK);
    assert_eq!(
        res_ed
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("image/webp")
    );
    let ed_etag = res_ed
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .expect("Expected ETag on edited preview")
        .to_string();
    let ed_bytes = res_ed.into_body().collect().await.unwrap().to_bytes().to_vec();
    assert_eq!(&ed_bytes[0..4], b"RIFF");
    assert_eq!(&ed_bytes[8..12], b"WEBP");
    assert_ne!(ed_bytes, orig_bytes);

    let logged_calls: Vec<String> = std::fs::read_to_string(&calls_log)
        .unwrap()
        .lines()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(logged_calls.len(), 1);
    assert!(
        logged_calls[0].ends_with("Raw/PAIR01.DNG"),
        "Expected Raw/PAIR01.DNG, got {}",
        logged_calls[0]
    );

    // 8c. If-None-Match returns 304 without calling mock CLI
    let req_ed_304 = Request::builder()
        .method(Method::GET)
        .uri(format!("{}&variant=preview", pair_edited_url_v1))
        .header("if-none-match", &ed_etag)
        .body(Body::empty())
        .unwrap();
    let res_ed_304 = app.clone().oneshot(req_ed_304).await.unwrap();
    assert_eq!(res_ed_304.status(), StatusCode::NOT_MODIFIED);

    // 8d. Grid variant served directly from disk cache without re-invoking mock CLI
    let (grid_status, grid_ct, grid_bytes) =
        send_raw(&app, &format!("{}&variant=grid", pair_edited_url_v1)).await;
    assert_eq!(grid_status, StatusCode::OK);
    assert_eq!(grid_ct.as_deref(), Some("image/webp"));
    assert_eq!(&grid_bytes[0..4], b"RIFF");
    assert_eq!(&grid_bytes[8..12], b"WEBP");

    let call_count_after_grid = std::fs::read_to_string(&calls_log).unwrap().lines().count();
    assert_eq!(call_count_after_grid, 1);

    let (_, detail_cached) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    let pair_cached = detail_cached["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "PAIR01")
        .unwrap();
    assert_eq!(pair_cached["editedPreviewCached"], true);

    // 8e. Mutate .rrdata -> URL revision changes, editedPreviewCached flips to false, re-render invokes CLI once more
    std::fs::write(&pair_rr_path, r#"{"version":1,"exposure":2.25,"contrast":10}"#).unwrap();
    let future_rr = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&pair_rr_path)
        .unwrap()
        .set_modified(future_rr)
        .unwrap();

    let (_, detail_stale) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    let pair_stale = detail_stale["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "PAIR01")
        .unwrap();
    let pair_edited_url_v2 = pair_stale["editedThumbnailUrl"].as_str().unwrap().to_string();
    assert_ne!(pair_edited_url_v1, pair_edited_url_v2);
    assert_eq!(pair_stale["editedPreviewCached"], false);

    let (v2_status, v2_ct, _) =
        send_raw(&app, &format!("{}&variant=preview", pair_edited_url_v2)).await;
    assert_eq!(v2_status, StatusCode::OK);
    assert_eq!(v2_ct.as_deref(), Some("image/webp"));
    let call_count_after_v2 = std::fs::read_to_string(&calls_log).unwrap().lines().count();
    assert_eq!(call_count_after_v2, 2);

    // 8f. Batch POST /api/albums/{albumId}/render-previews renders remaining uncached edited photo (DNGONLY01) and skips PAIR01
    let (batch_status, batch_res) = send_json(
        &app,
        Method::POST,
        &format!("{}/render-previews", preview_album_uri),
        None,
    )
    .await;
    assert_eq!(batch_status, StatusCode::OK);
    assert_eq!(batch_res["renderedCount"], 1);
    assert_eq!(batch_res["skippedCount"], 1);
    assert_eq!(batch_res["failedCount"], 0);
    assert_eq!(batch_res["cancelled"], false);

    let call_count_after_batch = std::fs::read_to_string(&calls_log).unwrap().lines().count();
    assert_eq!(call_count_after_batch, 3);

    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}
