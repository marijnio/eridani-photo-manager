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

fn test_env_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

#[tokio::test]
async fn end_to_end_phase1_and_phase2_workflows() {
    let _env_guard = test_env_lock().lock().await;
    let tmp = tempfile::TempDir::new().unwrap();
    let prev = std::env::var("ERIDANI_HOME").ok();
    std::env::set_var("ERIDANI_HOME", tmp.path());
    eridani_core::config::mark_session_archive_confirmed(false);

    let app = eridani_server::build_router();

    // 0. Health check
    let (status, health) = send_json(&app, Method::GET, "/api/health", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["runtime"], "rust");

    // 1. Initialize sandbox
    let (status, init) = send_json(&app, Method::POST, "/api/sandbox/init", None).await;
    assert_eq!(status, StatusCode::OK);
    // Isolate test from any editor installed on the host so synthetic sandbox DNGs use the embedded preview renderer.
    let (cfg_status, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({
            "editor": {
                "kind": "rapid_raw",
                "name": "RapidRAW",
                "appPath": "/nonexistent/RapidRAW",
                "sidecarExtensions": ["rrdata"]
            }
        })),
    )
    .await;
    assert_eq!(cfg_status, StatusCode::OK);
    let cfg = init["config"].clone();
    let local_root = cfg["localRoot"].as_str().unwrap().to_string();
    let pub_root = cfg["publishProfiles"][0]["localPath"].as_str().unwrap().to_string();

    // 1b. Editor detection endpoint responds cleanly
    let (det_status, det_resp) = send_json(&app, Method::GET, "/api/editors/detect", None).await;
    assert_eq!(det_status, StatusCode::OK);
    assert!(det_resp["editors"].is_array());

    // 2. Verify all 5 album sync states across 2-, 3-, and 4-level folder depths
    let (status, albums_resp) = send_json(&app, Method::GET, "/api/albums", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(albums_resp["cloudReachable"], true);
    let albums = albums_resp["albums"].as_array().unwrap();
    assert_eq!(albums.len(), 5);

    let by_id: HashMap<&str, &Value> = albums
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a))
        .collect();
    assert_eq!(
        by_id["Personal/2026/20260821 Mountain Ridge"]["syncStatus"],
        "local_ahead"
    );
    assert_eq!(
        by_id["Personal/2026/20261108 Dolomites Conflict"]["syncStatus"],
        "conflict"
    );
    assert_eq!(
        by_id["Projects/ClientA/20260904 Studio Session"]["syncStatus"],
        "local_only"
    );
    assert_eq!(
        by_id["Projects/ClientA/20260904 Studio Session"]["rootPublishByDefault"],
        false
    );
    assert_eq!(
        by_id["Film/Portra 400 City Walk"]["syncStatus"],
        "synced"
    );
    assert!(by_id["Film/Portra 400 City Walk"].get("year").is_none());
    assert_eq!(
        by_id["Personal/2025/20251018 Coastal Dunes"]["syncStatus"],
        "cloud_only"
    );

    // 2b. Verify /api/cloud/test reaches sandbox cloud
    let (test_status, test_resp) = send_json(&app, Method::POST, "/api/cloud/test", None).await;
    assert_eq!(test_status, StatusCode::OK);
    assert_eq!(test_resp["reachable"], true);

    // 3. Percent-encoded %2F nested 4-level album detail + .pp3 detection + DNG-only WebP thumbnail
    let proj_id = "Projects/ClientA/20260904 Studio Session";
    let proj_uri = format!("/api/albums/{}", urlencoding::encode(proj_id));
    let (status, proj_detail) = send_json(&app, Method::GET, &proj_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(proj_detail["editedCount"], 1);
    let pp3_shot = proj_detail["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "DSC09100")
        .unwrap();
    assert_eq!(pp3_shot["editSidecarFile"]["name"], "DSC09100.DNG.pp3");
    assert_eq!(pp3_shot["editSidecarEditor"], "raw_therapee");
    assert_eq!(pp3_shot["hasEdits"], true);

    let dng_only = proj_detail["photos"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p.get("rawFile").is_some() && p.get("jpegFile").is_none())
        .expect("Expected a DNG-only photo in Studio Session");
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
        urlencoding::encode(proj_id),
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
    let (_, proj_after_rate) = send_json(&app, Method::GET, &proj_uri, None).await;
    let rated_photo = proj_after_rate["photos"]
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

    // Verify Phase 2 initial seeded publish state BEFORE offloading Mountain Ridge
    let (status, p_status1) = send_json(&app, Method::GET, "/api/publish/status", None).await;
    assert_eq!(status, StatusCode::OK);
    let p_map1: HashMap<&str, &Value> = p_status1["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["albumId"].as_str().unwrap(), a))
        .collect();
    assert_eq!(
        p_map1["Film/Portra 400 City Walk"]["status"],
        "published"
    );
    assert_eq!(
        p_map1["Personal/2026/20260821 Mountain Ridge"]["status"],
        "unpublished"
    );
    assert_eq!(
        p_map1[proj_id]["status"],
        "disabled"
    );
    assert_eq!(p_map1[proj_id]["rootPublishByDefault"], false);

    // 4. Phase 2 Publish lifecycle on Mountain Ridge
    let ridge_id = "Personal/2026/20260821 Mountain Ridge";
    let ridge_enc = urlencoding::encode(ridge_id);
    let (status, pub_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", ridge_enc),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pub_res["status"], "completed", "pub_res={}", pub_res);
    assert_eq!(pub_res["renderedCount"], 4);
    assert_eq!(pub_res["skippedCount"], 0);

    let ridge_pub_dir = std::path::Path::new(&pub_root).join(ridge_id);
    let mut pub_files: Vec<String> = std::fs::read_dir(&ridge_pub_dir)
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
        std::path::Path::new(&local_root).join(ridge_id).join("L1004210.DNG.rrdata");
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
        .find(|a| a["albumId"] == ridge_id)
        .unwrap();
    assert_eq!(t2["status"], "stale");
    assert_eq!(t2["toRenderCount"], 1);

    // Incremental re-publish -> 1 rendered, 3 skipped
    let (_, repub) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", ridge_enc),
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
        &format!("/api/publish/albums/{}/rule", ridge_enc),
        Some(json!({ "selectionMode": "min_rating", "minRating": 5 })),
    )
    .await;
    assert_eq!(rule_res["status"], "stale");
    assert_eq!(rule_res["toRemoveCount"], 3);

    let (_, pruned) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/run", ridge_enc),
        None,
    )
    .await;
    assert_eq!(pruned["status"], "completed");
    assert_eq!(pruned["removedCount"], 3);
    let after_prune: Vec<String> = std::fs::read_dir(&ridge_pub_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(after_prune, vec!["L1004210.jpg"]);

    // Unpublish removes folder and disables rule
    let (_, unpub) = send_json(
        &app,
        Method::POST,
        &format!("/api/publish/albums/{}/unpublish", ridge_enc),
        Some(json!({ "deleteRemote": true })),
    )
    .await;
    assert_eq!(unpub["ok"], true);
    assert!(!ridge_pub_dir.exists());

    // 5. Phase 1 Sync diff -> Offload safety refusal -> Push -> Offload -> Pull
    let (status, diff) = send_json(
        &app,
        Method::POST,
        "/api/sync/diff",
        Some(json!({ "albumId": ridge_id, "direction": "push" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(diff["totalChanges"].as_u64().unwrap() >= 4);

    let (_, bad_offload) = send_json(
        &app,
        Method::POST,
        "/api/sync/offload",
        Some(json!({ "albumId": ridge_id })),
    )
    .await;
    assert_eq!(bad_offload["status"], "failed");

    let (_, push_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/push",
        Some(json!({ "albumId": ridge_id })),
    )
    .await;
    assert_eq!(push_res["status"], "completed");

    let (_, offload_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/offload",
        Some(json!({ "albumId": ridge_id })),
    )
    .await;
    assert_eq!(offload_res["status"], "completed");

    // Offline cover warmed into redb before local copy was deleted
    let (cov_status, cov_ct, cov_bytes) =
        send_raw(&app, &format!("/api/albums/{}/cover/0", ridge_enc)).await;
    assert_eq!(cov_status, StatusCode::OK);
    assert_eq!(cov_ct.as_deref(), Some("image/webp"));
    assert!(cov_bytes.len() > 200);

    let (_, pull_res) = send_json(
        &app,
        Method::POST,
        "/api/sync/pull",
        Some(json!({ "albumId": "Personal/2025/20251018 Coastal Dunes" })),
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
    assert_eq!(after_map[ridge_id]["syncStatus"], "cloud_only");
    assert_eq!(
        after_map["Personal/2025/20251018 Coastal Dunes"]["syncStatus"],
        "synced"
    );

    // 5b. Bidirectional 3-way compare, deep inspect (JSON .rrdata + INI .pp3 + XMP), preview A/B, 409 guard, resolve
    let conflict_id = "Personal/2026/20261108 Dolomites Conflict";
    let cloud_root = cfg["cloudLocalPath"].as_str().unwrap().to_string();

    let (cmp_status, cmp) = send_json(
        &app,
        Method::POST,
        "/api/sync/compare",
        Some(json!({ "albumId": conflict_id, "verifyChecksums": false })),
    )
    .await;
    assert_eq!(cmp_status, StatusCode::OK);
    assert_eq!(cmp["syncStatus"], "conflict");
    let cmp_files: HashMap<&str, &Value> = cmp["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["relativePath"].as_str().unwrap(), f))
        .collect();
    assert_eq!(cmp_files["L1006301.DNG.rrdata"]["state"], "conflict_both_modified");
    assert_eq!(cmp_files["L1006301.DNG.xmp"]["state"], "conflict_both_modified");
    assert_eq!(cmp_files["L1006301.JPG"]["state"], "conflict_both_modified");
    assert_eq!(cmp_files["L1006302.JPG.xmp"]["state"], "cloud_modified");
    assert_eq!(cmp_files["L1006303.JPG.pp3"]["state"], "local_modified");
    assert_eq!(cmp_files["L1006304.JPG"]["state"], "local_deleted");

    // Checksum-verified compare succeeds
    let (csum_status, csum_cmp) = send_json(
        &app,
        Method::POST,
        "/api/sync/compare",
        Some(json!({ "albumId": conflict_id, "verifyChecksums": true })),
    )
    .await;
    assert_eq!(csum_status, StatusCode::OK);
    assert_eq!(csum_cmp["checksumsVerified"], true);

    // Deep inspect returns .xmp diff, generalized sidecarDiff, and visual A/B preview URLs
    let (ins_status, ins) = send_json(
        &app,
        Method::POST,
        "/api/sync/inspect",
        Some(json!({ "albumId": conflict_id, "photoId": "L1006301" })),
    )
    .await;
    assert_eq!(ins_status, StatusCode::OK);
    let ins_files: HashMap<&str, &Value> = ins["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["relativePath"].as_str().unwrap(), f))
        .collect();
    let xmp_diff = &ins_files["L1006301.DNG.xmp"]["xmpDiff"];
    assert_eq!(xmp_diff["addedKeywordsLocal"], json!(["Sunrise"]));
    assert_eq!(xmp_diff["addedKeywordsCloud"], json!(["Fog"]));
    assert!(xmp_diff["mergedPreview"]["keywords"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k == "Sunrise"));
    assert!(xmp_diff["mergedPreview"]["keywords"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k == "Fog"));

    let sc_diff = &ins_files["L1006301.DNG.rrdata"]["sidecarDiff"];
    assert_eq!(sc_diff["format"], "json");
    assert_eq!(sc_diff["editorLabel"], "RapidRAW");
    let rr_diffs = sc_diff["diffs"].as_array().unwrap();
    assert!(rr_diffs.iter().any(|d| d["path"] == "adjustments.exposure"));
    assert!(rr_diffs.iter().any(|d| d["path"] == "adjustments.temperature"));

    // Deep inspect on INI .pp3 shot
    let (pp3_ins_status, pp3_ins) = send_json(
        &app,
        Method::POST,
        "/api/sync/inspect",
        Some(json!({ "albumId": conflict_id, "photoId": "L1006303" })),
    )
    .await;
    assert_eq!(pp3_ins_status, StatusCode::OK);
    let pp3_entry = pp3_ins["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["relativePath"] == "L1006303.JPG.pp3")
        .unwrap();
    assert_eq!(pp3_entry["sidecarDiff"]["format"], "ini");
    assert_eq!(pp3_entry["sidecarDiff"]["editorLabel"], "RawTherapee");

    let local_preview_url = ins["visual"]["localPreviewUrl"].as_str().unwrap();
    let cloud_preview_url = ins["visual"]["cloudPreviewUrl"].as_str().unwrap();
    for preview_url in [local_preview_url, cloud_preview_url] {
        let req_p = Request::builder()
            .method(Method::GET)
            .uri(preview_url)
            .body(Body::empty())
            .unwrap();
        let res_p = app.clone().oneshot(req_p).await.unwrap();
        assert_eq!(res_p.status(), StatusCode::OK);
        assert_eq!(
            res_p
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("image/webp")
        );
        let etag = res_p
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();
        let req_p304 = Request::builder()
            .method(Method::GET)
            .uri(preview_url)
            .header("if-none-match", &etag)
            .body(Body::empty())
            .unwrap();
        let res_p304 = app.clone().oneshot(req_p304).await.unwrap();
        assert_eq!(res_p304.status(), StatusCode::NOT_MODIFIED);
    }

    // Blind one-way push must be blocked with 409 Conflict
    let (guard_status, guard_body) = send_json(
        &app,
        Method::POST,
        "/api/sync/push",
        Some(json!({ "albumId": conflict_id })),
    )
    .await;
    assert_eq!(guard_status, StatusCode::CONFLICT);
    assert_eq!(guard_body["code"], "sync_conflict");

    // Resolve all conflicts with mixed actions
    let (res_status, resolve_job) = send_json(
        &app,
        Method::POST,
        "/api/sync/resolve",
        Some(json!({
            "albumId": conflict_id,
            "decisions": [
                { "relativePath": "L1006301.JPG", "action": "push_to_cloud" },
                { "relativePath": "L1006301.DNG.rrdata", "action": "keep_both" },
                { "relativePath": "L1006301.DNG.xmp", "action": "merge_xmp" },
                { "relativePath": "L1006302.JPG.xmp", "action": "pull_to_local" },
                { "relativePath": "L1006303.JPG.pp3", "action": "push_to_cloud" },
                { "relativePath": "L1006304.JPG", "action": "delete_cloud" }
            ]
        })),
    )
    .await;
    assert_eq!(res_status, StatusCode::OK);
    assert_eq!(resolve_job["status"], "completed", "resolve failed: {}", resolve_job["message"]);
    assert_eq!(resolve_job["action"], "resolve");

    // Verify keep_both created a .cloud-conflict-...rrdata copy on BOTH Local and Cloud
    let local_dolomites = std::path::Path::new(&local_root).join(conflict_id);
    let cloud_dolomites = std::path::Path::new(&cloud_root).join(conflict_id);
    let has_conflict_copy = |dir: &std::path::Path| {
        std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .any(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("L1006301.DNG.cloud-conflict-") && n.ends_with(".rrdata")
            })
    };
    assert!(has_conflict_copy(&local_dolomites));
    assert!(has_conflict_copy(&cloud_dolomites));

    // Verify merged XMP contains both keywords
    let merged_xmp_text =
        std::fs::read_to_string(local_dolomites.join("L1006301.DNG.xmp")).unwrap();
    assert!(merged_xmp_text.contains("Sunrise"));
    assert!(merged_xmp_text.contains("Fog"));

    // Verify L1006304.JPG deleted in cloud as requested
    assert!(!cloud_dolomites.join("L1006304.JPG").exists());

    // Album is now synced
    let (_, after_resolve) = send_json(&app, Method::GET, "/api/albums?refresh=1", None).await;
    let ar_map: HashMap<&str, &Value> = after_resolve["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a))
        .collect();
    assert_eq!(ar_map[conflict_id]["syncStatus"], "synced");

    // Modify one file in cloud afterward -> cleanly reports cloud_ahead
    let cloud_edit_xmp = cloud_dolomites.join("L1006302.JPG.xmp");
    let updated_cloud_xmp = std::fs::read_to_string(&cloud_edit_xmp)
        .unwrap()
        .replace("xmp:Rating=\"5\"", "xmp:Rating=\"3\"");
    std::fs::write(&cloud_edit_xmp, format!("{} ", updated_cloud_xmp)).unwrap();
    let future_time = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
    std::fs::OpenOptions::new()
        .write(true)
        .open(&cloud_edit_xmp)
        .unwrap()
        .set_modified(future_time)
        .unwrap();

    let (_, after_cloud_edit) = send_json(&app, Method::GET, "/api/albums?refresh=1", None).await;
    let ne_map: HashMap<&str, &Value> = after_cloud_edit["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["id"].as_str().unwrap(), a))
        .collect();
    assert_eq!(ne_map[conflict_id]["syncStatus"], "cloud_ahead");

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
            "rootId": "personal",
            "relativeAlbumPath": "2026/20261224 Winter Alps",
            "skipAlreadyImported": true
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ingest_res["copiedPhotos"], 3);
    assert_eq!(ingest_res["copiedFiles"], 6);

    // 7. Raw/ subfolder grouping + .rrdata metadata merge + Darktable XMP edit detection + recursive offload
    let raw_album_id = "Personal/2026/20261227 Raw Subfolder Test";
    let raw_album_dir = std::path::Path::new(&local_root).join(raw_album_id);
    let raw_subdir = raw_album_dir.join("Raw");
    std::fs::create_dir_all(&raw_subdir).unwrap();

    let src_proj_dir = std::path::Path::new(&local_root).join(proj_id);
    let sample_dng = std::fs::read_dir(&src_proj_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("dng")).unwrap_or(false))
        .unwrap();
    let src_film_dir = std::path::Path::new(&local_root).join("Film/Portra 400 City Walk");
    let sample_jpg = std::fs::read_dir(&src_film_dir)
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

    // Darktable XMP edited shot (no separate edit sidecar file)
    std::fs::copy(&sample_dng, raw_album_dir.join("DT0001.DNG")).unwrap();
    std::fs::write(
        raw_album_dir.join("DT0001.DNG.xmp"),
        r#"<x:xmpmeta><rdf:RDF><rdf:Description darktable:history_end="1"><darktable:history><rdf:Seq><rdf:li darktable:operation="exposure" darktable:enabled="1"/></rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"#,
    )
    .unwrap();

    let raw_uri = format!("/api/albums/{}", urlencoding::encode(raw_album_id));
    let (status, raw_detail) = send_json(&app, Method::GET, &raw_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    let raw_photos = raw_detail["photos"].as_array().unwrap();
    assert_eq!(raw_photos.len(), 3);
    assert_eq!(raw_detail["rawCount"], 3);
    assert_eq!(raw_detail["jpegCount"], 1);
    assert_eq!(raw_detail["editedCount"], 3);

    let paired = raw_photos.iter().find(|p| p["id"] == "R0001323").unwrap();
    assert_eq!(paired["rawFile"]["name"], "Raw/R0001323.DNG");
    assert_eq!(paired["jpegFile"]["name"], "R0001323.JPG");
    assert_eq!(paired["editSidecarFile"]["name"], "Raw/R0001323.DNG.rrdata");
    assert_eq!(paired["editSidecarEditor"], "rapid_raw");
    assert_eq!(paired["xmpFile"]["name"], "Raw/R0001323.DNG.xmp");
    assert_eq!(paired["xmp"]["rating"], 4);
    assert_eq!(paired["xmp"]["pickFlag"], "pick");

    let dt_shot = raw_photos.iter().find(|p| p["id"] == "DT0001").unwrap();
    assert_eq!(dt_shot["hasEdits"], true);
    assert_eq!(dt_shot["editSidecarEditor"], "darktable");
    assert_eq!(dt_shot["editSidecarFile"]["name"], "DT0001.DNG.xmp");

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
            "DT0001.DNG",
            "DT0001.DNG.xmp",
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
    assert_eq!(raw_offload["transferredCount"], 8);
    assert!(raw_offload["bytesTransferred"].as_u64().unwrap() > 0);

    // 8. Editor CLI edited DNG preview rendering, dual-variant caching, invalidation, batch job, and 503 fallback
    let preview_album_id = "Personal/2026/20261227 Editor Preview Test";
    let preview_album_dir = std::path::Path::new(&local_root).join(preview_album_id);
    let preview_raw_dir = preview_album_dir.join("Raw");
    std::fs::create_dir_all(&preview_raw_dir).unwrap();

    let mut film_jpgs: Vec<std::path::PathBuf> = std::fs::read_dir(&src_film_dir)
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
    film_jpgs.sort();
    assert!(film_jpgs.len() >= 2);
    let orig_jpg_fixture = &film_jpgs[0];
    let edited_jpg_fixture = &film_jpgs[1];

    std::fs::copy(orig_jpg_fixture, preview_album_dir.join("PAIR01.JPG")).unwrap();
    std::fs::copy(&sample_dng, preview_raw_dir.join("PAIR01.DNG")).unwrap();
    let pair_rr_path = preview_raw_dir.join("PAIR01.DNG.rrdata");
    std::fs::write(&pair_rr_path, r#"{"version":1,"exposure":0.75}"#).unwrap();

    std::fs::copy(&sample_dng, preview_album_dir.join("DNGONLY01.DNG")).unwrap();
    std::fs::write(
        preview_album_dir.join("DNGONLY01.DNG.rrdata"),
        r#"{"version":1,"exposure":-0.5}"#,
    )
    .unwrap();

    let preview_album_uri = format!("/api/albums/{}", urlencoding::encode(preview_album_id));

    // 8a. With nonexistent CLI -> editorCli.available: false & 503 on edited-preview
    let (status, detail_no_cli) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail_no_cli["editorCli"]["available"], false);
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

    // 8b. Point editor.appPath to a mock RapidRAW CLI script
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
        Some(json!({
            "autoWarmEditedPreviews": "off",
            "editor": {
                "kind": "rapid_raw",
                "name": "RapidRAW",
                "appPath": mock_cli.to_string_lossy(),
                "sidecarExtensions": ["rrdata"]
            }
        })),
    )
    .await;
    assert_eq!(cfg_status, StatusCode::OK);

    let (status, detail_with_cli) = send_json(&app, Method::GET, &preview_album_uri, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail_with_cli["editorCli"]["available"], true);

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

    let req_ed = Request::builder()
        .method(Method::GET)
        .uri(format!("{}&variant=preview", pair_edited_url_v1))
        .body(Body::empty())
        .unwrap();
    let res_ed = app.clone().oneshot(req_ed).await.unwrap();
    assert_eq!(res_ed.status(), StatusCode::OK);
    let ed_etag = res_ed
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .unwrap()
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
    assert!(logged_calls[0].ends_with("Raw/PAIR01.DNG"));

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
    let (grid_status, _, grid_bytes) =
        send_raw(&app, &format!("{}&variant=grid", pair_edited_url_v1)).await;
    assert_eq!(grid_status, StatusCode::OK);
    assert_eq!(&grid_bytes[0..4], b"RIFF");
    assert_eq!(&grid_bytes[8..12], b"WEBP");
    assert_eq!(std::fs::read_to_string(&calls_log).unwrap().lines().count(), 1);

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

    let (v2_status, _, _) =
        send_raw(&app, &format!("{}&variant=preview", pair_edited_url_v2)).await;
    assert_eq!(v2_status, StatusCode::OK);
    assert_eq!(std::fs::read_to_string(&calls_log).unwrap().lines().count(), 2);

    // 8f. Batch render-previews renders remaining uncached edited photo (DNGONLY01) and skips PAIR01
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
    assert_eq!(std::fs::read_to_string(&calls_log).unwrap().lines().count(), 3);

    // 8g. Low-priority thumb prefetch & clear-cache endpoint
    let (low_status, low_ct, low_bytes) =
        send_raw(&app, &format!("{}?variant=preview&priority=low", pair_orig_thumb_url)).await;
    assert_eq!(low_status, StatusCode::OK);
    assert_eq!(low_ct.as_deref(), Some("image/webp"));
    assert_eq!(&low_bytes[0..4], b"RIFF");

    let (ov_status, ov_before) = send_json(&app, Method::GET, "/api/storage/overview", None).await;
    assert_eq!(ov_status, StatusCode::OK);
    assert!(ov_before["thumbsCacheBytes"].as_u64().unwrap_or(0) > 0);

    let (clr_status, clr_res) =
        send_json(&app, Method::POST, "/api/storage/clear-cache", None).await;
    assert_eq!(clr_status, StatusCode::OK);
    assert_eq!(clr_res["ok"], true);
    assert!(clr_res["clearedFiles"].as_u64().unwrap_or(0) > 0);
    assert!(clr_res["freedBytes"].as_u64().unwrap_or(0) > 0);

    let (_, ov_after) = send_json(&app, Method::GET, "/api/storage/overview", None).await;
    assert_eq!(ov_after["thumbsCacheBytes"].as_u64().unwrap_or(1), 0);

    // 9. Single-root mode discovers year/album and flat albums directly under localRoot
    let single_dir = tempfile::TempDir::new().unwrap();
    std::fs::create_dir_all(single_dir.path().join("2026/My Trip")).unwrap();
    std::fs::copy(orig_jpg_fixture, single_dir.path().join("2026/My Trip/IMG_1.JPG")).unwrap();
    std::fs::create_dir_all(single_dir.path().join("Flat Album")).unwrap();
    std::fs::copy(orig_jpg_fixture, single_dir.path().join("Flat Album/IMG_2.JPG")).unwrap();
    let (s_cfg_status, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({
            "localRoot": single_dir.path().to_string_lossy(),
            "roots": [{
                "id": "default",
                "path": "",
                "label": "Archive",
                "icon": "camera",
                "publishByDefault": true
            }]
        })),
    )
    .await;
    assert_eq!(s_cfg_status, StatusCode::OK);
    let (_, s_albums) = send_json(&app, Method::GET, "/api/albums?refresh=1", None).await;
    let s_ids: Vec<&str> = s_albums["albums"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert!(s_ids.contains(&"2026/My Trip"));
    assert!(s_ids.contains(&"Flat Album"));

    // 10. End-to-end Immich publish profile against stateful offline mock curl script
    {
        let immich_tmp = tempfile::TempDir::new().unwrap();
        let immich_state_path = immich_tmp.path().join("immich-state.json");
        let mock_curl = immich_tmp.path().join("mock-curl.py");
        let py_script = format!(
            r#"#!/usr/bin/env python3
import json, os, sys
from urllib.parse import urlparse, unquote

STATE_PATH = {state_path:?}

def load_state():
    if os.path.exists(STATE_PATH):
        with open(STATE_PATH, "r", encoding="utf-8") as f:
            return json.load(f)
    return {{
        "next_asset": 0,
        "next_album": 0,
        "assets": {{}},
        "albums": {{}},
        "deleted_assets": [],
        "deleted_albums": [],
    }}

def save_state(st):
    with open(STATE_PATH, "w", encoding="utf-8") as f:
        json.dump(st, f)

def respond(status, body=""):
    if isinstance(body, (dict, list)):
        text = json.dumps(body)
    else:
        text = str(body)
    if text:
        sys.stdout.write(text + "\n" + str(status))
    else:
        sys.stdout.write(str(status))
    sys.exit(0)

method = "GET"
headers = {{}}
data = None
forms = {{}}
url = None

i = 1
args = sys.argv[1:]
while i < len(args):
    a = args[i]
    if a == "-X":
        method = args[i + 1].upper()
        i += 2
    elif a == "-H":
        hdr = args[i + 1]
        if ":" in hdr:
            k, v = hdr.split(":", 1)
            headers[k.strip().lower()] = v.strip()
        i += 2
    elif a == "-d":
        data = args[i + 1]
        i += 2
    elif a == "-F":
        kv = args[i + 1]
        if "=" in kv:
            k, v = kv.split("=", 1)
            forms[k] = v
        i += 2
    elif a in ("-w", "--max-time"):
        i += 2
    elif a.startswith("-"):
        i += 1
    else:
        url = a
        i += 1

if not url:
    sys.stderr.write("missing url\n")
    sys.exit(2)

path = unquote(urlparse(url).path).rstrip("/")
st = load_state()

api_key = headers.get("x-api-key")
if api_key != "test-immich-key":
    respond(401, {{"error": "unauthorized"}})

if method == "GET" and path == "/api/users/me":
    respond(200, {{"name": "Test Photographer", "email": "test@example.com"}})

if method == "GET" and path == "/api/albums":
    out = [{{"id": aid, "albumName": info["name"]}} for aid, info in st["albums"].items()]
    respond(200, out)

if method == "POST" and path == "/api/albums":
    payload = json.loads(data or "{{}}")
    st["next_album"] += 1
    aid = f"alb-{{st['next_album']}}"
    st["albums"][aid] = {{"name": payload.get("albumName", "Untitled"), "assets": []}}
    save_state(st)
    respond(201, {{"id": aid}})

if path.startswith("/api/albums/") and path.endswith("/assets") and method == "PUT":
    aid = path[len("/api/albums/"):-len("/assets")].strip("/")
    payload = json.loads(data or "{{}}")
    if aid in st["albums"]:
        st["albums"][aid]["assets"].extend(payload.get("ids", []))
        save_state(st)
    respond(200, [])

if path.startswith("/api/albums/"):
    aid = path[len("/api/albums/"):].strip("/")
    if method == "GET":
        if aid in st["albums"]:
            respond(200, {{"id": aid, "albumName": st["albums"][aid]["name"]}})
        else:
            respond(404, {{}})
    elif method == "DELETE":
        st["albums"].pop(aid, None)
        st["deleted_albums"].append(aid)
        save_state(st)
        respond(204, "")

if path == "/api/assets" and method == "POST":
    asset_field = forms.get("assetData", "")
    if not asset_field.startswith("@"):
        respond(400, {{"error": "missing assetData file"}})
    fpath = asset_field[1:]
    if not os.path.isfile(fpath) or os.path.getsize(fpath) == 0:
        respond(400, {{"error": f"invalid assetData file: {{fpath}}"}})
    st["next_asset"] += 1
    asset_id = f"asset-{{st['next_asset']}}"
    st["assets"][asset_id] = {{
        "size": os.path.getsize(fpath),
        "deviceAssetId": forms.get("deviceAssetId", ""),
    }}
    save_state(st)
    respond(201, {{"id": asset_id, "status": "created"}})

if path == "/api/assets" and method == "DELETE":
    payload = json.loads(data or "{{}}")
    for asset_id in payload.get("ids", []):
        st["assets"].pop(asset_id, None)
        st["deleted_assets"].append(asset_id)
    save_state(st)
    respond(204, "")

respond(404, {{"error": f"unhandled {{method}} {{path}}"}})
"#,
            state_path = immich_state_path.to_string_lossy()
        );
        std::fs::write(&mock_curl, py_script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&mock_curl).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&mock_curl, perms).unwrap();
        }

        let prev_curl = std::env::var_os("ERIDANI_CURL_BIN");
        std::env::set_var("ERIDANI_CURL_BIN", &mock_curl);

        // Switch back to multi-root pointing at a fresh album for Immich testing
        let immich_local = immich_tmp.path().join("local");
        let alb_id = "Gallery/2026/20261228 Immich Trip";
        let alb_dir = immich_local.join(alb_id);
        std::fs::create_dir_all(&alb_dir).unwrap();
        std::fs::copy(orig_jpg_fixture, alb_dir.join("IMG_01.JPG")).unwrap();
        std::fs::write(
            alb_dir.join("IMG_01.JPG.xmp"),
            r#"<rdf:Description xmp:Rating="5" digiKam:PickLabel="3"/>"#,
        )
        .unwrap();
        std::fs::copy(edited_jpg_fixture, alb_dir.join("IMG_02.JPG")).unwrap();
        std::fs::write(
            alb_dir.join("IMG_02.JPG.xmp"),
            r#"<rdf:Description xmp:Rating="3" digiKam:PickLabel="0"/>"#,
        )
        .unwrap();

        let (icfg_status, _) = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "localRoot": immich_local.to_string_lossy(),
                "roots": [{
                    "id": "gallery",
                    "path": "Gallery",
                    "label": "Gallery",
                    "icon": "camera",
                    "publishByDefault": true
                }],
                "publishProfiles": [{
                    "id": "immich-test",
                    "name": "Immich Test",
                    "kind": "immich",
                    "immichUrl": "http://mock-immich.invalid",
                    "immichApiKey": "test-immich-key",
                    "immichAlbumNameTemplate": "{datePrefix} {title}",
                    "maxEdgePx": 1200,
                    "jpegQuality": 85,
                    "defaultSelectionMode": "all_non_rejected",
                    "defaultMinRating": 3,
                    "includedRootIds": []
                }]
            })),
        )
        .await;
        assert_eq!(icfg_status, StatusCode::OK);

        // Test profile connection
        let (pt_status, pt_res) = send_json(
            &app,
            Method::POST,
            "/api/publish/profiles/immich-test/test",
            None,
        )
        .await;
        assert_eq!(pt_status, StatusCode::OK);
        assert_eq!(pt_res["reachable"], true, "immich test failed: {}", pt_res);
        assert!(pt_res["message"].as_str().unwrap().contains("Test Photographer"));

        // Publish album -> 2 assets uploaded & added to album
        let alb_enc = urlencoding::encode(alb_id);
        let (ip_status, ip_res) = send_json(
            &app,
            Method::POST,
            &format!("/api/publish/albums/{}/run?profileId=immich-test", alb_enc),
            None,
        )
        .await;
        assert_eq!(ip_status, StatusCode::OK);
        assert_eq!(ip_res["status"], "completed", "immich publish failed: {}", ip_res);
        assert_eq!(ip_res["renderedCount"], 2);
        {
            let st: Value = serde_json::from_str(&std::fs::read_to_string(&immich_state_path).unwrap()).unwrap();
            assert_eq!(st["assets"].as_object().unwrap().len(), 2);
            let albums = st["albums"].as_object().unwrap();
            assert_eq!(albums.len(), 1);
            let alb = albums.values().next().unwrap();
            assert_eq!(alb["name"], "2026-12-28 Immich Trip");
            assert_eq!(alb["assets"].as_array().unwrap().len(), 2);
        }

        // Tighten filter to min_rating 5 -> IMG_02 deleted from Immich
        let (_, _) = send_json(
            &app,
            Method::PUT,
            &format!("/api/publish/albums/{}/rule?profileId=immich-test", alb_enc),
            Some(json!({ "selectionMode": "min_rating", "minRating": 5 })),
        )
        .await;
        let (_, ip_prune) = send_json(
            &app,
            Method::POST,
            &format!("/api/publish/albums/{}/run?profileId=immich-test", alb_enc),
            None,
        )
        .await;
        assert_eq!(ip_prune["status"], "completed");
        assert_eq!(ip_prune["removedCount"], 1);
        {
            let st: Value = serde_json::from_str(&std::fs::read_to_string(&immich_state_path).unwrap()).unwrap();
            assert_eq!(st["deleted_assets"].as_array().unwrap().len(), 1);
        }

        // Unpublish with deleteRemote -> removes remaining asset and album
        let (iu_status, iu_res) = send_json(
            &app,
            Method::POST,
            &format!("/api/publish/albums/{}/unpublish?profileId=immich-test", alb_enc),
            Some(json!({ "deleteRemote": true })),
        )
        .await;
        assert_eq!(iu_status, StatusCode::OK);
        assert_eq!(iu_res["ok"], true);
        {
            let st: Value = serde_json::from_str(&std::fs::read_to_string(&immich_state_path).unwrap()).unwrap();
            assert_eq!(st["deleted_assets"].as_array().unwrap().len(), 2);
            assert_eq!(st["deleted_albums"].as_array().unwrap().len(), 1);
        }

        if let Some(p) = prev_curl {
            std::env::set_var("ERIDANI_CURL_BIN", p);
        } else {
            std::env::remove_var("ERIDANI_CURL_BIN");
        }
    }

    // 11. End-to-end rclone archive backend using a directory-backed mock rclone script
    {
        let rclone_tmp = tempfile::TempDir::new().unwrap();
        let rc_local = rclone_tmp.path().join("local");
        let rc_remote = rclone_tmp.path().join("remote");
        std::fs::create_dir_all(rc_local.join("Archive/2026/20261229 Rclone Test")).unwrap();
        std::fs::create_dir_all(&rc_remote).unwrap();
        std::fs::copy(
            orig_jpg_fixture,
            rc_local.join("Archive/2026/20261229 Rclone Test/RCL01.JPG"),
        )
        .unwrap();

        let mock_rclone = rclone_tmp.path().join("mock-rclone.py");
        let py_script = format!(
            r#"#!/usr/bin/env python3
import hashlib, json, os, shutil, sys, datetime
REMOTE_BASE = {remote:?}
def resolve(spec):
    if spec.startswith("mockb2:"):
        rel = spec[len("mockb2:"):].lstrip("/")
        if rel.startswith("archive"):
            rel = rel[len("archive"):].lstrip("/")
        return os.path.join(REMOTE_BASE, rel) if rel else REMOTE_BASE
    return spec
def sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for ch in iter(lambda: f.read(65536), b""): h.update(ch)
    return h.hexdigest()

cmd = sys.argv[1] if len(sys.argv) > 1 else ""
if cmd == "version":
    print("rclone v1.68.0-mock")
elif cmd == "listremotes":
    print("mockb2:")
elif cmd == "lsd":
    p = resolve(sys.argv[2])
    os.makedirs(p, exist_ok=True)
elif cmd == "lsjson":
    p = resolve(sys.argv[-1])
    out = []
    if os.path.isdir(p):
        for root, _, files in os.walk(p):
            for fn in files:
                fp = os.path.join(root, fn)
                rel = os.path.relpath(fp, p).replace("\\", "/")
                st = os.stat(fp)
                mt = datetime.datetime.fromtimestamp(st.st_mtime, datetime.timezone.utc).isoformat().replace("+00:00", "Z")
                out.append({{"Path": rel, "Size": st.st_size, "ModTime": mt, "IsDir": False}})
    print(json.dumps(out))
elif cmd == "copyto":
    src, dst = resolve(sys.argv[2]), resolve(sys.argv[3])
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copy2(src, dst)
elif cmd == "deletefile":
    p = resolve(sys.argv[2])
    if os.path.exists(p): os.remove(p)
elif cmd == "check":
    src, dst = resolve(sys.argv[2]), resolve(sys.argv[3])
    diffs = 0
    if os.path.isdir(src):
        for root, _, files in os.walk(src):
            for fn in files:
                sp = os.path.join(root, fn)
                rel = os.path.relpath(sp, src).replace("\\", "/")
                dp = os.path.join(dst, rel)
                if not os.path.exists(dp):
                    print(f"- {{rel}}")
                    diffs += 1
                elif sha256(sp) == sha256(dp):
                    print(f"= {{rel}}")
                else:
                    print(f"* {{rel}}")
                    diffs += 1
    sys.exit(1 if diffs > 0 else 0)
elif cmd == "copy":
    dry = "--dry-run" in sys.argv
    args = [a for a in sys.argv[2:] if not a.startswith("--")]
    # skip values following --exclude/--stats/--files-from-raw
    clean = []
    i = 2
    while i < len(sys.argv):
        a = sys.argv[i]
        if a in ("--exclude", "--stats", "--files-from-raw"):
            i += 2
        elif a.startswith("--"):
            i += 1
        else:
            clean.append(a)
            i += 1
    src, dst = resolve(clean[0]), resolve(clean[1])
    if os.path.isdir(src):
        for root, _, files in os.walk(src):
            for fn in files:
                sp = os.path.join(root, fn)
                rel = os.path.relpath(sp, src).replace("\\", "/")
                dp = os.path.join(dst, rel)
                sz = os.path.getsize(sp)
                if dry:
                    if not os.path.exists(dp) or os.path.getsize(dp) != sz:
                        print(json.dumps({{"level":"notice","msg":"Skipped copy as --dry-run is set","object":rel,"size":sz}}))
                else:
                    os.makedirs(os.path.dirname(dp), exist_ok=True)
                    shutil.copy2(sp, dp)
                    print(json.dumps({{"level":"info","msg":"Copied (new)","object":rel,"size":sz}}))
"#,
            remote = rc_remote.to_string_lossy()
        );
        std::fs::write(&mock_rclone, py_script).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&mock_rclone).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&mock_rclone, perms).unwrap();
        }

        let (rcfg_status, _) = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "localRoot": rc_local.to_string_lossy(),
                "cloudMode": "rclone",
                "cloudRcloneBin": mock_rclone.to_string_lossy(),
                "cloudRcloneRemote": "mockb2:archive",
                "roots": [{
                    "id": "archive",
                    "path": "Archive",
                    "label": "Archive",
                    "icon": "camera",
                    "publishByDefault": true
                }]
            })),
        )
        .await;
        assert_eq!(rcfg_status, StatusCode::OK);

        // List remotes
        let (rem_status, rem_json) =
            send_json(&app, Method::GET, "/api/cloud/rclone-remotes", None).await;
        assert_eq!(rem_status, StatusCode::OK);
        assert_eq!(rem_json["available"], true);
        assert_eq!(rem_json["remotes"], json!(["mockb2:"]));

        // Test connection
        let (rt_status, rt_json) = send_json(&app, Method::POST, "/api/cloud/test", None).await;
        assert_eq!(rt_status, StatusCode::OK);
        assert_eq!(rt_json["reachable"], true);
        assert_eq!(rt_json["mode"], "rclone");

        let rc_album = "Archive/2026/20261229 Rclone Test";
        let (_, rc_diff) = send_json(
            &app,
            Method::POST,
            "/api/sync/diff",
            Some(json!({ "albumId": rc_album, "direction": "push" })),
        )
        .await;
        assert_eq!(rc_diff["totalChanges"], 1);

        // Push to mock rclone
        let (_, rc_push) = send_json(
            &app,
            Method::POST,
            "/api/sync/push",
            Some(json!({ "albumId": rc_album })),
        )
        .await;
        assert_eq!(rc_push["status"], "completed", "rc_push={}", rc_push);
        assert!(rc_remote.join(rc_album).join("RCL01.JPG").is_file());

        // Checksum-verified compare
        let (_, rc_cmp) = send_json(
            &app,
            Method::POST,
            "/api/sync/compare",
            Some(json!({ "albumId": rc_album, "verifyChecksums": true })),
        )
        .await;
        assert_eq!(rc_cmp["checksumsVerified"], true);
        assert_eq!(rc_cmp["syncStatus"], "synced");

        // Safe offload (verified via rclone check)
        let (_, rc_offload) = send_json(
            &app,
            Method::POST,
            "/api/sync/offload",
            Some(json!({ "albumId": rc_album })),
        )
        .await;
        assert_eq!(rc_offload["status"], "completed", "rc_offload={}", rc_offload);
        assert!(!rc_local.join(rc_album).exists());

        // Pull back from mock rclone
        let (_, rc_pull) = send_json(
            &app,
            Method::POST,
            "/api/sync/pull",
            Some(json!({ "albumId": rc_album })),
        )
        .await;
        assert_eq!(rc_pull["status"], "completed", "rc_pull={}", rc_pull);
        assert!(rc_local.join(rc_album).join("RCL01.JPG").is_file());
    }

    // 12. Phase 7: video companions + Range streaming, batch metadata, cross-album search,
    // storage overview, batch offload, and offline photo-level proxies + metadata
    {
        let p7_tmp = tempfile::TempDir::new().unwrap();
        let p7_local = p7_tmp.path().join("local");
        let p7_cloud = p7_tmp.path().join("cloud");
        let p7_alb_id = "Archive/2026/20261229 Phase7 Test";
        let p7_alb_dir = p7_local.join(p7_alb_id);
        let p7_cloud_alb = p7_cloud.join(p7_alb_id);
        std::fs::create_dir_all(&p7_alb_dir).unwrap();
        std::fs::create_dir_all(&p7_cloud_alb).unwrap();

        std::fs::copy(orig_jpg_fixture, p7_alb_dir.join("IMG_01.JPG")).unwrap();
        std::fs::write(p7_alb_dir.join("IMG_01.MOV"), b"0123456789abcdefghijklmnopqrstuvwxyz").unwrap();
        std::fs::copy(edited_jpg_fixture, p7_alb_dir.join("IMG_02.JPG")).unwrap();
        std::fs::write(p7_alb_dir.join("CLIP_01.MP4"), b"abcdefghijklmnopqrstuvwxyz0123456789").unwrap();

        // Copy identically to cloud so the album is Synced and safe to offload
        for entry in std::fs::read_dir(&p7_alb_dir).unwrap().flatten() {
            std::fs::copy(entry.path(), p7_cloud_alb.join(entry.file_name())).unwrap();
        }

        let (cfg_status, _) = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "localRoot": p7_local.to_string_lossy(),
                "cloudMode": "local",
                "cloudLocalPath": p7_cloud.to_string_lossy(),
                "roots": [{
                    "id": "archive",
                    "path": "Archive",
                    "label": "Archive",
                    "icon": "camera",
                    "publishByDefault": true
                }]
            })),
        )
        .await;
        assert_eq!(cfg_status, StatusCode::OK);

        // Verify video companion + standalone video grouping
        let p7_enc = urlencoding::encode(p7_alb_id);
        let (det_status, det_json) =
            send_json(&app, Method::GET, &format!("/api/albums/{}", p7_enc), None).await;
        assert_eq!(det_status, StatusCode::OK);
        assert_eq!(det_json["videoCount"], 2);
        let photos = det_json["photos"].as_array().unwrap();
        assert_eq!(photos.len(), 3);
        let live = photos.iter().find(|p| p["id"] == "IMG_01").unwrap();
        assert_eq!(live["videoFile"]["name"], "IMG_01.MOV");

        // Verify HTTP Range streaming on /api/albums/{id}/media/{filename}
        let range_req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/albums/{}/media/IMG_01.MOV", p7_enc))
            .header("Range", "bytes=0-15")
            .body(Body::empty())
            .unwrap();
        let range_resp = app.clone().oneshot(range_req).await.unwrap();
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range_resp.headers().get("content-range").unwrap().to_str().unwrap(),
            "bytes 0-15/36"
        );
        let range_bytes = axum::body::to_bytes(range_resp.into_body(), 1024).await.unwrap();
        assert_eq!(&range_bytes[..], b"0123456789abcdef");

        // Batch metadata editing across IMG_01 + IMG_02
        let (bm_status, bm_json) = send_json(
            &app,
            Method::POST,
            &format!("/api/albums/{}/photos/batch-metadata", p7_enc),
            Some(json!({
                "photoIds": ["IMG_01", "IMG_02"],
                "rating": 5,
                "pickFlag": "pick",
                "label": "Green",
                "addKeywords": ["Alps", "Phase7"],
                "title": "Alpine Test"
            })),
        )
        .await;
        assert_eq!(bm_status, StatusCode::OK);
        assert_eq!(bm_json["updatedCount"], 2);

        // Remove one keyword from IMG_02 only
        let (_, bm2_json) = send_json(
            &app,
            Method::POST,
            &format!("/api/albums/{}/photos/batch-metadata", p7_enc),
            Some(json!({
                "photoIds": ["IMG_02"],
                "removeKeywords": ["phase7"]
            })),
        )
        .await;
        assert_eq!(bm2_json["updatedCount"], 1);
        assert_eq!(bm2_json["updatedXmp"]["IMG_02"]["keywords"], json!(["Alps"]));

        // Sync updated XMP sidecars to cloud so album returns to Synced
        let (_, push_res) = send_json(
            &app,
            Method::POST,
            "/api/sync/push",
            Some(json!({ "albumId": p7_alb_id, "force": true })),
        )
        .await;
        assert_eq!(push_res["status"], "completed");

        // Rebuild cross-album search index and run multi-facet query
        let (rb_status, rb_json) =
            send_json(&app, Method::POST, "/api/search/rebuild", None).await;
        assert_eq!(rb_status, StatusCode::OK);
        assert_eq!(rb_json["indexedPhotos"], 3);

        let (sr_status, sr_json) = send_json(
            &app,
            Method::GET,
            "/api/search?q=alpine&minRating=5&keyword=phase7&hasVideo=true",
            None,
        )
        .await;
        assert_eq!(sr_status, StatusCode::OK);
        assert_eq!(sr_json["totalMatched"], 1);
        assert_eq!(sr_json["items"][0]["photoId"], "IMG_01");

        // Storage overview reports accurate local & reclaimable bytes
        let (st_status, st_json) =
            send_json(&app, Method::GET, "/api/storage/overview", None).await;
        assert_eq!(st_status, StatusCode::OK);
        assert_eq!(st_json["syncedLocalAlbumCount"], 1);
        assert!(st_json["reclaimableBytes"].as_u64().unwrap() > 0);

        // Batch offload verifies checksums, warms offline photo proxies, and deletes local copy
        let (bo_status, bo_json) = send_json(
            &app,
            Method::POST,
            "/api/storage/offload-batch",
            Some(json!({ "albumIds": [p7_alb_id] })),
        )
        .await;
        assert_eq!(bo_status, StatusCode::OK);
        assert_eq!(bo_json["succeededCount"], 1);
        assert!(!p7_local.join(p7_alb_id).exists());

        // Offline photo proxy serves WebP bytes even after local files are removed
        let proxy_req = Request::builder()
            .method(Method::GET)
            .uri(format!("/api/albums/{}/proxies/IMG_01?variant=preview", p7_enc))
            .body(Body::empty())
            .unwrap();
        let proxy_resp = app.clone().oneshot(proxy_req).await.unwrap();
        assert_eq!(proxy_resp.status(), StatusCode::OK);
        assert_eq!(
            proxy_resp.headers().get("content-type").unwrap().to_str().unwrap(),
            "image/webp"
        );
        let proxy_bytes = axum::body::to_bytes(proxy_resp.into_body(), 1024 * 1024)
            .await
            .unwrap();
        assert!(!proxy_bytes.is_empty());

        // Cloud-only unit hydration serves proxyCached & offline XMP metadata when cloud is unreachable
        let _ = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "cloudMode": "local",
                "cloudLocalPath": p7_tmp.path().join("missing-cloud").to_string_lossy()
            })),
        )
        .await;
        // Direct check against cache_db offline metadata & proxy API
        assert!(eridani_core::cache_db::has_photo_proxy(p7_alb_id, "IMG_01", "grid"));
        let meta_bytes = eridani_core::cache_db::get_offline_photo_meta(p7_alb_id, "IMG_01").unwrap();
        let meta: eridani_core::models::OfflinePhotoMeta = serde_json::from_slice(&meta_bytes).unwrap();
        assert_eq!(meta.xmp.unwrap().rating, Some(5));
    }

    // 12. Flexible folder roles, multi-export PhotoUnits, child-album-safe offload,
    //     excludeExportsFromCloudSync refusal, export-aware publish, and Raw subfolder ingest
    {
        let fr_tmp = tempfile::TempDir::new().unwrap();
        let fr_local = fr_tmp.path().join("local");
        let fr_cloud = fr_tmp.path().join("cloud");
        let fr_pub = fr_tmp.path().join("published");
        let fr_sd = fr_tmp.path().join("sd_card");
        std::fs::create_dir_all(&fr_local).unwrap();
        std::fs::create_dir_all(&fr_cloud).unwrap();
        std::fs::create_dir_all(&fr_pub).unwrap();
        std::fs::create_dir_all(fr_sd.join("DCIM/100TEST")).unwrap();

        let jpg_orig = std::fs::read(orig_jpg_fixture).unwrap();
        let jpg_alt_path = if film_jpgs.len() > 1 {
            &film_jpgs[1]
        } else {
            orig_jpg_fixture
        };
        let jpg_export = std::fs::read(jpg_alt_path).unwrap();

        let parent_id = "Personal/2026/20260821 Parent";
        let parent_dir = fr_local.join(parent_id);
        let exp_web_dir = parent_dir.join("Exports/Web");
        let child_dir = parent_dir.join("Drone");
        std::fs::create_dir_all(&exp_web_dir).unwrap();
        std::fs::create_dir_all(&child_dir).unwrap();
        std::fs::write(parent_dir.join("IMG_001.JPG"), &jpg_orig).unwrap();
        std::fs::write(exp_web_dir.join("IMG_001.jpg"), &jpg_export).unwrap();
        std::fs::write(child_dir.join("DJI_001.JPG"), &jpg_orig).unwrap();

        let (cfg_st, _) = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "localRoot": fr_local.to_string_lossy(),
                "cloudMode": "local",
                "cloudLocalPath": fr_cloud.to_string_lossy(),
                "extraDevicePaths": [fr_sd.to_string_lossy()],
                "roots": [{
                    "id": "personal",
                    "path": "Personal",
                    "label": "Personal",
                    "icon": "user",
                    "publishByDefault": true
                }],
                "folderRules": {
                    "sourceSubfolders": ["Raw", "RAWs", "Originals"],
                    "exportSubfolders": ["Exports", "Web", "Print"],
                    "ignoredSubfolders": ["CaptureOne", ".dtrash"],
                    "excludeExportsFromCloudSync": false
                },
                "publishProfiles": [{
                    "id": "web-exp",
                    "name": "Web Exports",
                    "kind": "folder_local",
                    "localPath": fr_pub.to_string_lossy(),
                    "maxEdgePx": 1200,
                    "jpegQuality": 85,
                    "defaultSelectionMode": "all_non_rejected",
                    "defaultMinRating": 3,
                    "includedRootIds": [],
                    "sourceMode": "prefer_export",
                    "preferredExportSubfolder": "Exports/Web"
                }]
            })),
        )
        .await;
        assert_eq!(cfg_st, StatusCode::OK);

        // 12a. Verify Exports/Web does NOT spawn an album, while Drone DOES
        let (_, alb_res) = send_json(&app, Method::GET, "/api/albums?refresh=1", None).await;
        let ids: Vec<&str> = alb_res["albums"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap())
            .collect();
        assert!(ids.contains(&parent_id));
        assert!(ids.contains(&"Personal/2026/20260821 Parent/Drone"));
        assert!(!ids.iter().any(|id| id.contains("Exports")));

        let parent_enc = urlencoding::encode(parent_id);
        let (_, p_detail) = send_json(&app, Method::GET, &format!("/api/albums/{}", parent_enc), None).await;
        let img1 = p_detail["photos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "IMG_001")
            .unwrap();
        assert_eq!(img1["exports"].as_array().unwrap().len(), 1);
        assert_eq!(img1["exports"][0]["variantLabel"], "Web");

        // 12b. Export-aware publish uses Exports/Web/IMG_001.jpg and detects staleness
        let (rule_st, _) = send_json(
            &app,
            Method::PUT,
            &format!("/api/publish/albums/{}/rule?profileId=web-exp", parent_enc),
            Some(json!({ "enabled": true, "selectionMode": "all_non_rejected" })),
        )
        .await;
        assert_eq!(rule_st, StatusCode::OK);
        let (pub_st, pub_res) = send_json(
            &app,
            Method::POST,
            &format!("/api/publish/albums/{}/run?profileId=web-exp", parent_enc),
            None,
        )
        .await;
        assert_eq!(pub_st, StatusCode::OK, "publish run failed: {:?}", pub_res);
        assert_eq!(pub_res["renderedCount"], 1);
        let pub_jpg_path = fr_pub.join(parent_id).join("IMG_001.jpg");
        assert!(pub_jpg_path.is_file());
        let pub_bytes = std::fs::read(&pub_jpg_path).unwrap();
        assert!(pub_bytes.starts_with(&[0xFF, 0xD8, 0xFF]));

        // Mutate export file -> publish status flips to stale
        let exp_file = exp_web_dir.join("IMG_001.jpg");
        std::fs::write(&exp_file, &jpg_orig).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&exp_file)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();
        let (_, ov_after) = send_json(&app, Method::GET, "/api/publish/status?profileId=web-exp", None).await;
        let alb_pub = ov_after["albums"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["albumId"] == parent_id)
            .unwrap();
        assert_eq!(alb_pub["status"], "stale");

        // 12c. Push + Offload parent removes parent files and preserves child Drone/ untouched
        let (push_st, push_res) = send_json(
            &app,
            Method::POST,
            "/api/sync/push",
            Some(json!({ "albumId": parent_id })),
        )
        .await;
        assert_eq!(push_st, StatusCode::OK, "push failed: {:?}", push_res);
        assert!(!fr_cloud.join(parent_id).join("Drone").exists());
        assert!(fr_cloud.join(parent_id).join("Exports/Web/IMG_001.jpg").is_file());

        let (off_st, off_res) = send_json(
            &app,
            Method::POST,
            "/api/sync/offload",
            Some(json!({ "albumId": parent_id })),
        )
        .await;
        assert_eq!(off_st, StatusCode::OK, "offload failed: {:?}", off_res);
        assert_eq!(off_res["status"], "completed", "offload result: {:?}", off_res);
        assert!(!parent_dir.join("IMG_001.JPG").exists());
        assert!(!parent_dir.join("Exports").exists());
        assert!(child_dir.join("DJI_001.JPG").is_file(), "child album Drone/ must be preserved!");

        // 12d. excludeExportsFromCloudSync = true skips Exports/ in push, marks synced, and refuses offload
        let ex_id = "Personal/2026/20260822 ExcludedExp";
        let ex_dir = fr_local.join(ex_id);
        std::fs::create_dir_all(ex_dir.join("Exports/Web")).unwrap();
        std::fs::write(ex_dir.join("IMG_002.JPG"), &jpg_orig).unwrap();
        std::fs::write(ex_dir.join("Exports/Web/IMG_002.jpg"), &jpg_export).unwrap();

        let _ = send_json(
            &app,
            Method::PUT,
            "/api/config",
            Some(json!({
                "folderRules": {
                    "sourceSubfolders": ["Raw", "RAWs", "Originals"],
                    "exportSubfolders": ["Exports", "Web", "Print"],
                    "ignoredSubfolders": ["CaptureOne", ".dtrash"],
                    "excludeExportsFromCloudSync": true
                }
            })),
        )
        .await;
        let (ex_push_st, _) = send_json(
            &app,
            Method::POST,
            "/api/sync/push",
            Some(json!({ "albumId": ex_id })),
        )
        .await;
        assert_eq!(ex_push_st, StatusCode::OK);
        assert!(!fr_cloud.join(ex_id).join("Exports").exists());

        let (_, ex_list) = send_json(&app, Method::GET, "/api/albums?refresh=1", None).await;
        let ex_summary = ex_list["albums"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == ex_id)
            .unwrap();
        assert_eq!(ex_summary["syncStatus"], "synced");

        let (ex_off_st, ex_off_res) = send_json(
            &app,
            Method::POST,
            "/api/sync/offload",
            Some(json!({ "albumId": ex_id })),
        )
        .await;
        assert_eq!(ex_off_st, StatusCode::OK);
        assert_eq!(ex_off_res["status"], "failed", "expected offload refusal: {:?}", ex_off_res);
        assert!(
            ex_off_res["message"].as_str().unwrap_or("").contains("excluded from cloud sync"),
            "unexpected refusal message: {:?}",
            ex_off_res["message"]
        );
        assert!(ex_dir.join("Exports/Web/IMG_002.jpg").is_file());

        // 12e. Camera Ingest with rawSubfolder="Raw" splits RAW into Raw/ and detects duplicates
        let shot_dng = fr_sd.join("DCIM/100TEST/SHOT01.DNG");
        let shot_jpg = fr_sd.join("DCIM/100TEST/SHOT01.JPG");
        let dummy_dng = vec![0x49, 0x49, 0x2A, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00];
        std::fs::write(&shot_dng, &dummy_dng).unwrap();
        std::fs::write(&shot_jpg, &jpg_orig).unwrap();

        let (_, devs) = send_json(&app, Method::GET, "/api/ingest/devices", None).await;
        let dev_id = devs["devices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|d| d["mountPath"].as_str() == Some(&fr_sd.to_string_lossy()))
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
        let (_, scan1) = send_json(
            &app,
            Method::GET,
            &format!("/api/ingest/devices/{}/scan", urlencoding::encode(&dev_id)),
            None,
        )
        .await;
        let photo_id = scan1["groups"][0]["photos"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(scan1["groups"][0]["photos"][0]["alreadyImported"], false);

        let (ing_st, ing_res) = send_json(
            &app,
            Method::POST,
            "/api/ingest/run",
            Some(json!({
                "deviceId": dev_id,
                "photoIds": [photo_id],
                "rootId": "personal",
                "relativeAlbumPath": "2026/20260825 RawSplit",
                "skipAlreadyImported": true,
                "rawSubfolder": "Raw"
            })),
        )
        .await;
        assert_eq!(ing_st, StatusCode::OK, "ingest failed: {:?}", ing_res);
        assert!(fr_local.join("Personal/2026/20260825 RawSplit/Raw/SHOT01.DNG").is_file());
        assert!(fr_local.join("Personal/2026/20260825 RawSplit/SHOT01.JPG").is_file());

        let (_, scan2) = send_json(
            &app,
            Method::GET,
            &format!("/api/ingest/devices/{}/scan", urlencoding::encode(&dev_id)),
            None,
        )
        .await;
        assert_eq!(scan2["groups"][0]["photos"][0]["alreadyImported"], true);
    }

    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}

#[tokio::test]
async fn multi_archive_lifecycle_and_isolation() {
    let _env_guard = test_env_lock().lock().await;
    let tmp = tempfile::TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let parent = tmp.path().join("libraries");
    let arch1 = parent.join("PersonalArchive");
    let arch2 = parent.join("ClientArchive");
    std::fs::create_dir_all(arch1.join("2026")).unwrap();
    std::fs::create_dir_all(arch2.join("Clients")).unwrap();
    std::fs::create_dir_all(arch2.join("Studio")).unwrap();

    let prev = std::env::var("ERIDANI_HOME").ok();
    std::env::set_var("ERIDANI_HOME", &home);
    eridani_core::config::mark_session_archive_confirmed(false);

    let app = eridani_server::build_router();

    // 1. Fresh home prompts on startup
    let (st, overview) = send_json(&app, Method::GET, "/api/archives", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(overview["shouldPromptOnStartup"], true);
    assert!(overview["recentArchives"].as_array().unwrap().is_empty());

    // 2. Inspect both archives
    let (st, insp1) = send_json(
        &app,
        Method::POST,
        "/api/archives/inspect",
        Some(json!({ "path": arch1.to_string_lossy() })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(insp1["hasArchiveConfig"], false);
    assert_eq!(insp1["suggestedSingleRoot"], true);

    let (st, insp2) = send_json(
        &app,
        Method::POST,
        "/api/archives/inspect",
        Some(json!({ "path": arch2.to_string_lossy() })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(insp2["hasArchiveConfig"], false);
    assert_eq!(insp2["suggestedSingleRoot"], false);

    // 3. Open Archive 1, save portable + secret config, and create an album
    let (st, open1) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": arch1.to_string_lossy(),
            "name": "Personal Photos",
            "roots": insp1["suggestedRoots"],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(open1["config"]["archiveName"], "Personal Photos");
    assert_eq!(open1["archives"]["shouldPromptOnStartup"], false);
    let arch1_id = open1["config"]["archiveId"].as_str().unwrap().to_string();

    let (st, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({
            "publishProfiles": [{
                "id": "immich-pers",
                "name": "Personal Immich",
                "kind": "immich",
                "localPath": "",
                "sshHost": "",
                "sshPort": 22,
                "sshUser": "",
                "sshKeyPath": "",
                "remotePath": "",
                "immichUrl": "https://immich.personal.test",
                "immichApiKey": "arch1-secret-token",
                "immichAlbumNameTemplate": "{title}",
                "maxEdgePx": 2048,
                "jpegQuality": 85,
                "defaultSelectionMode": "all_non_rejected",
                "defaultMinRating": 3,
                "includedRootIds": [],
                "sourceMode": "auto",
                "preferredExportSubfolder": ""
            }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let arch1_file = std::fs::read_to_string(arch1.join(".eridani/archive.json")).unwrap();
    assert!(!arch1_file.contains("arch1-secret-token"));
    assert!(arch1_file.contains("immich.personal.test"));

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/albums",
        Some(json!({
            "rootId": "default",
            "relativePath": "2026/20260501 Alps Trip"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 4. Open Archive 2 and verify complete isolation from Archive 1
    let (st, open2) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": arch2.to_string_lossy(),
            "name": "Client Shoots",
            "roots": insp2["suggestedRoots"],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(open2["config"]["archiveName"], "Client Shoots");
    assert_ne!(open2["config"]["archiveId"], arch1_id);
    assert_eq!(open2["archives"]["recentArchives"].as_array().unwrap().len(), 2);

    let (st, albs2) = send_json(&app, Method::GET, "/api/albums", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(albs2["albums"].as_array().unwrap().len(), 0);

    let (st, search2) = send_json(&app, Method::GET, "/api/search?q=Alps", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(search2["totalMatched"], 0);

    // 5. Browse directories detects hasArchiveConfig on both archives
    let (st, browse) = send_json(
        &app,
        Method::GET,
        &format!("/api/fs/browse?path={}", urlencoding::encode(&parent.to_string_lossy())),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let entries = browse["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert!(entries.iter().all(|e| e["hasArchiveConfig"] == true));

    // 6. Toggle startup preference
    let (st, prefs) = send_json(
        &app,
        Method::PUT,
        "/api/archives/preferences",
        Some(json!({ "autoOpenLastArchive": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(prefs["autoOpenLastArchive"], true);

    // 7. Pin Archive 1 and confirm pin order
    let (st, pinned) = send_json(
        &app,
        Method::PUT,
        &format!("/api/archives/{}", urlencoding::encode(&arch1_id)),
        Some(json!({ "pinned": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pinned["recentArchives"][0]["archiveId"], arch1_id);
    assert_eq!(pinned["recentArchives"][0]["pinned"], true);

    // 8. Launch Sandbox and confirm Archive 1's state & secret stay completely untouched
    let (st, _) = send_json(&app, Method::POST, "/api/sandbox/init", None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, back1) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({ "path": arch1.to_string_lossy() })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(back1["config"]["archiveId"], arch1_id);
    assert_eq!(back1["config"]["sandboxActive"], false);
    assert_eq!(
        back1["config"]["publishProfiles"][0]["immichApiKey"],
        "arch1-secret-token"
    );

    let (st, albs1_after) = send_json(&app, Method::GET, "/api/albums", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(albs1_after["albums"].as_array().unwrap().len(), 1);
    assert_eq!(albs1_after["albums"][0]["id"], "2026/20260501 Alps Trip");

    eridani_core::config::mark_session_archive_confirmed(false);
    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}

#[tokio::test]
async fn culling_labels_and_safe_trash_delete() {
    let _guard = test_env_lock().lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("eridani_home");
    let local_root = tmp.path().join("local_archive");
    let album_dir = local_root.join("2026").join("20260615 Coastal Culling");
    std::fs::create_dir_all(&album_dir).unwrap();

    // Create two grouped logical units: DSC0001 (RAW+JPG+XMP) and DSC0002 (JPG)
    std::fs::write(album_dir.join("DSC0001.ARW"), b"raw-bytes-123456").unwrap();
    std::fs::write(album_dir.join("DSC0001.JPG"), b"jpg-bytes-1234").unwrap();
    std::fs::write(album_dir.join("DSC0002.JPG"), b"keep-jpg-bytes").unwrap();

    let prev = std::env::var_os("ERIDANI_HOME");
    std::env::set_var("ERIDANI_HOME", &home);
    eridani_core::config::mark_session_archive_confirmed(false);
    eridani_core::exif::reset_exif_memory_cache();
    eridani_core::search::reset_search_memory_cache();
    eridani_core::scanner::invalidate_cloud_scan_cache();
    let app = eridani_server::build_router();

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": local_root.to_string_lossy(),
            "name": "Culling Test",
            "roots": [{
                "id": "default",
                "path": "",
                "label": "Library",
                "icon": "folder",
                "publishByDefault": true
            }],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let album_id = "2026/20260615 Coastal Culling";
    let enc_album = urlencoding::encode(album_id);
    let (st, detail) = send_json(&app, Method::GET, &format!("/api/albums/{}", enc_album), None).await;
    assert_eq!(st, StatusCode::OK);
    let photos = detail["photos"].as_array().unwrap();
    assert_eq!(photos.len(), 2);
    let dsc1_id = photos
        .iter()
        .find(|p| p["displayName"] == "DSC0001")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Set rating + pickFlag + label, then clear label while preserving rating & pickFlag
    let (st, rated) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/{}/rating", enc_album, urlencoding::encode(&dsc1_id)),
        Some(json!({ "rating": 4, "pickFlag": "pick", "label": "Red" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rated["xmp"]["rating"], 4);
    assert_eq!(rated["xmp"]["pickFlag"], "pick");
    assert_eq!(rated["xmp"]["label"], "Red");

    let (st, cleared) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/{}/rating", enc_album, urlencoding::encode(&dsc1_id)),
        Some(json!({ "label": "" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cleared["xmp"]["rating"], 4);
    assert_eq!(cleared["xmp"]["pickFlag"], "pick");
    assert!(cleared["xmp"].get("label").is_none() || cleared["xmp"]["label"].is_null());

    // 2. Empty photoIds rejected with 400
    let (st, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/delete", enc_album),
        Some(json!({ "photoIds": [] })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 3. Delete DSC0001 + nonexistent ID into .eridani/trash
    let (st, del) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/delete", enc_album),
        Some(json!({ "photoIds": [dsc1_id, "missing-id"], "permanent": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del["deletedPhotos"], 1);
    assert_eq!(del["deletedFiles"], 3); // ARW + JPG + XMP
    assert_eq!(del["skippedCount"], 1);
    assert!(del["freedBytes"].as_u64().unwrap() > 0);
    let trash_dir = std::path::PathBuf::from(del["trashDir"].as_str().unwrap());
    assert!(trash_dir.join(album_id).join("DSC0001.ARW").is_file());
    assert!(trash_dir.join(album_id).join("DSC0001.JPG").is_file());
    assert!(trash_dir.join(album_id).join("DSC0001.xmp").is_file());
    assert!(!album_dir.join("DSC0001.ARW").exists());
    assert!(!album_dir.join("DSC0001.JPG").exists());
    assert!(!album_dir.join("DSC0001.xmp").exists());
    assert!(album_dir.join("DSC0002.JPG").is_file());

    let (st, after) = send_json(&app, Method::GET, &format!("/api/albums/{}", enc_album), None).await;
    assert_eq!(st, StatusCode::OK);
    let rem = after["photos"].as_array().unwrap();
    assert_eq!(rem.len(), 1);
    assert_eq!(rem[0]["displayName"], "DSC0002");

    eridani_core::config::mark_session_archive_confirmed(false);
    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}

#[tokio::test]
async fn full_resolution_loupe_serving_and_etag() {
    let _guard = test_env_lock().lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("eridani_home");
    let local_root = tmp.path().join("local_archive");
    let album_dir = local_root.join("2026").join("20260701 Loupe Test");
    std::fs::create_dir_all(&album_dir).unwrap();

    let jpeg_bytes = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00full-res-test-payload\xff\xd9".to_vec();
    std::fs::write(album_dir.join("HERO_01.JPG"), &jpeg_bytes).unwrap();

    let prev = std::env::var_os("ERIDANI_HOME");
    std::env::set_var("ERIDANI_HOME", &home);
    eridani_core::config::mark_session_archive_confirmed(false);
    eridani_core::exif::reset_exif_memory_cache();
    eridani_core::search::reset_search_memory_cache();
    eridani_core::scanner::invalidate_cloud_scan_cache();
    let app = eridani_server::build_router();

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": local_root.to_string_lossy(),
            "name": "Loupe Test",
            "roots": [{
                "id": "default",
                "path": "",
                "label": "Library",
                "icon": "folder",
                "publishByDefault": true
            }],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let uri = format!(
        "/api/albums/{}/thumb/HERO_01.JPG?variant=full",
        urlencoding::encode("2026/20260701 Loupe Test")
    );
    let (st, ct, body) = send_raw(&app, &uri).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ct.as_deref(), Some("image/jpeg"));
    assert_eq!(body, jpeg_bytes);

    let etag = eridani_core::thumbnails::compute_full_image_etag(&album_dir.join("HERO_01.JPG")).unwrap();
    let req = axum::http::Request::builder()
        .uri(&uri)
        .header(axum::http::header::IF_NONE_MATCH, format!("\"{}\"", etag))
        .body(axum::body::Body::empty())
        .unwrap();
    let resp = tower::ServiceExt::oneshot(app.clone(), req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);

    eridani_core::config::mark_session_archive_confirmed(false);
    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}

#[tokio::test]
async fn ingest_verify_and_album_organization_workflows() {
    let _guard = test_env_lock().lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("eridani_home");
    let local_root = tmp.path().join("local_archive");
    let sd_card = tmp.path().join("sd_card");
    std::fs::create_dir_all(&local_root).unwrap();
    std::fs::create_dir_all(sd_card.join("DCIM/100MSDCF")).unwrap();
    std::fs::create_dir_all(sd_card.join("PRIVATE/M4ROOT/CLIP")).unwrap();
    std::fs::write(sd_card.join("DCIM/100MSDCF/DSC0001.JPG"), b"photo-one-data").unwrap();
    std::fs::write(sd_card.join("DCIM/100MSDCF/DSC0002.JPG"), b"photo-two-data").unwrap();
    std::fs::write(sd_card.join("PRIVATE/M4ROOT/CLIP/C0001.MP4"), b"sony-video-data").unwrap();

    let prev = std::env::var_os("ERIDANI_HOME");
    std::env::set_var("ERIDANI_HOME", &home);
    eridani_core::config::mark_session_archive_confirmed(false);
    eridani_core::exif::reset_exif_memory_cache();
    eridani_core::search::reset_search_memory_cache();
    eridani_core::scanner::invalidate_cloud_scan_cache();
    let app = eridani_server::build_router();

    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": local_root.to_string_lossy(),
            "name": "Org Test",
            "roots": [{
                "id": "default",
                "path": "",
                "label": "Library",
                "icon": "folder",
                "publishByDefault": true
            }],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({
            "extraDevicePaths": [sd_card.to_string_lossy()]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 1. Scan finds DCIM photos AND Sony PRIVATE/M4ROOT/CLIP video
    let (st, devs) = send_json(&app, Method::GET, "/api/ingest/devices", None).await;
    assert_eq!(st, StatusCode::OK);
    let dev_id = devs["devices"][0]["id"].as_str().unwrap().to_string();
    let (st, scan) = send_json(
        &app,
        Method::GET,
        &format!("/api/ingest/devices/{}/scan", urlencoding::encode(&dev_id)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(scan["totalPhotos"], 3);
    let photo_ids: Vec<String> = scan["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["photos"].as_array().unwrap().iter())
        .map(|p| p["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(photo_ids.len(), 3);

    // 2. Run ingest with SHA-256 verification
    let alb_id = "2026/20260710 Trip Day 1";
    let (st, ing) = send_json(
        &app,
        Method::POST,
        "/api/ingest/run",
        Some(json!({
            "deviceId": dev_id,
            "photoIds": photo_ids,
            "rootId": "default",
            "relativeAlbumPath": alb_id,
            "skipAlreadyImported": true,
            "verifyChecksums": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ing["copiedFiles"], 3);
    assert_eq!(ing["verifiedFiles"], 3);

    // 3. Set custom cover to DSC0002 and verify it comes first in coverThumbnails
    let enc_alb = urlencoding::encode(alb_id);
    let (st, _) = send_json(
        &app,
        Method::PUT,
        &format!("/api/albums/{}/cover", enc_alb),
        Some(json!({ "photoId": "DSC0002" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, list) = send_json(&app, Method::GET, "/api/albums", None).await;
    assert_eq!(st, StatusCode::OK);
    let first_alb = &list["albums"][0];
    assert_eq!(first_alb["coverPhotoId"], "DSC0002");
    assert!(first_alb["coverThumbnails"][0]
        .as_str()
        .unwrap()
        .contains("DSC0002"));

    // 4. Label DSC0001 Red and search by label=Red
    let (st, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/DSC0001/rating", enc_alb),
        Some(json!({ "label": "Red" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = send_json(&app, Method::POST, "/api/search/rebuild", None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, sr) = send_json(&app, Method::GET, "/api/search?label=Red", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(sr["totalMatched"], 1);
    assert_eq!(sr["items"][0]["photoId"], "DSC0001");

    // 5. Move DSC0001 into a new album
    let dst_id = "2026/20260711 Trip Day 2";
    let (st, mv) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/photos/move", enc_alb),
        Some(json!({ "photoIds": ["DSC0001"], "targetAlbumId": dst_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mv["movedPhotos"], 1);

    let (st, src_after) = send_json(&app, Method::GET, &format!("/api/albums/{}", enc_alb), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(src_after["photos"].as_array().unwrap().len(), 2);

    // 6. Rename album and confirm coverPhotoId persists under new ID, and conflict returns 409
    let (st, ren) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/rename", enc_alb),
        Some(json!({ "newFolderName": "20260710 Renamed Day 1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let new_id = ren["newAlbumId"].as_str().unwrap().to_string();
    assert_eq!(new_id, "2026/20260710 Renamed Day 1");

    let (st, ren_detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/albums/{}", urlencoding::encode(&new_id)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ren_detail["coverPhotoId"], "DSC0002");

    let (st, _) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/rename", urlencoding::encode(&new_id)),
        Some(json!({ "newFolderName": "20260711 Trip Day 2" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    eridani_core::config::mark_session_archive_confirmed(false);
    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}

fn build_test_exif_gps_segment() -> Vec<u8> {
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    let model_bytes = b"Leica Q3\0";
    let model_off = 38u32;
    let gps_ifd_off = 48u32;
    let gps_lat_off = 78u32;
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&0x0110u16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&(model_bytes.len() as u32).to_le_bytes());
    tiff.extend_from_slice(&model_off.to_le_bytes());
    tiff.extend_from_slice(&0x8825u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&gps_ifd_off.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(model_bytes);
    tiff.push(0);
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&0x0001u16.to_le_bytes());
    tiff.extend_from_slice(&2u16.to_le_bytes());
    tiff.extend_from_slice(&2u32.to_le_bytes());
    tiff.extend_from_slice(b"N\0\0\0");
    tiff.extend_from_slice(&0x0002u16.to_le_bytes());
    tiff.extend_from_slice(&5u16.to_le_bytes());
    tiff.extend_from_slice(&3u32.to_le_bytes());
    tiff.extend_from_slice(&gps_lat_off.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    for (num, den) in [(52u32, 1u32), (22, 1), (30, 1)] {
        tiff.extend_from_slice(&num.to_le_bytes());
        tiff.extend_from_slice(&den.to_le_bytes());
    }
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    payload
}

fn inject_jpeg_segment(jpeg: &[u8], marker: u8, payload: &[u8]) -> Vec<u8> {
    assert!(jpeg.starts_with(&[0xFF, 0xD8]));
    let seg_len = (payload.len() + 2) as u16;
    let mut out = Vec::with_capacity(jpeg.len() + payload.len() + 4);
    out.extend_from_slice(&jpeg[..2]);
    out.push(0xFF);
    out.push(marker);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(payload);
    out.extend_from_slice(&jpeg[2..]);
    out
}

fn parse_jpeg_info(jpeg: &[u8]) -> (Option<(u16, u16)>, Vec<u8>, Vec<u8>) {
    let mut dims = None;
    let mut app1 = Vec::new();
    let mut app2 = Vec::new();
    let mut i = 2usize;
    while i + 4 <= jpeg.len() {
        if jpeg[i] != 0xFF {
            break;
        }
        let marker = jpeg[i + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
        if len < 2 || i + 2 + len > jpeg.len() {
            break;
        }
        let data = &jpeg[i + 4..i + 2 + len];
        if marker == 0xE1 {
            app1.extend_from_slice(data);
        } else if marker == 0xE2 {
            app2.extend_from_slice(data);
        } else if matches!(marker, 0xC0 | 0xC2) && data.len() >= 5 {
            let h = u16::from_be_bytes([data[1], data[2]]);
            let w = u16::from_be_bytes([data[3], data[4]]);
            dims = Some((w, h));
        }
        i += 2 + len;
    }
    (dims, app1, app2)
}

#[tokio::test]
async fn delivery_privacy_quick_export_and_collections_workflows() {
    let _guard = test_env_lock().lock().await;
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("eridani_home");
    let local_root = tmp.path().join("local_archive");
    let custom_export = tmp.path().join("client_delivery");
    std::fs::create_dir_all(&local_root).unwrap();

    let prev = std::env::var_os("ERIDANI_HOME");
    std::env::set_var("ERIDANI_HOME", &home);
    eridani_core::config::mark_session_archive_confirmed(false);
    eridani_core::exif::reset_exif_memory_cache();
    eridani_core::search::reset_search_memory_cache();
    eridani_core::scanner::invalidate_cloud_scan_cache();
    let app = eridani_server::build_router();

    // Bootstrap a real valid JPEG from sandbox init
    let (st, sb) = send_json(&app, Method::POST, "/api/sandbox/init", None).await;
    assert_eq!(st, StatusCode::OK, "sandbox init failed: {:?}", sb);
    let sb_root = std::path::PathBuf::from(sb["config"]["localRoot"].as_str().unwrap());
    let mut base_jpeg = Vec::new();
    for entry in std::fs::read_dir(&sb_root).unwrap().flatten() {
        if entry.path().is_dir() {
            for sub in std::fs::read_dir(entry.path()).unwrap().flatten() {
                if sub.path().is_dir() {
                    for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
                        let p = f.path();
                        if p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg")) {
                            base_jpeg = std::fs::read(&p).unwrap();
                            break;
                        }
                    }
                }
                if !base_jpeg.is_empty() { break; }
            }
        }
        if !base_jpeg.is_empty() { break; }
    }
    if base_jpeg.is_empty() {
        // Recursive fallback walk inside sandbox
        let mut stack = vec![sb_root];
        while let Some(dir) = stack.pop() {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.extension().and_then(|x| x.to_str()).is_some_and(|x| x.eq_ignore_ascii_case("jpg")) {
                        base_jpeg = std::fs::read(&p).unwrap();
                        break;
                    }
                }
            }
            if !base_jpeg.is_empty() { break; }
        }
    }
    assert!(base_jpeg.starts_with(&[0xFF, 0xD8]), "expected valid sandbox JPEG");

    // Inject EXIF (Model + GPS), XMP (GPS + Rating), and ICC APP2
    let with_icc = inject_jpeg_segment(&base_jpeg, 0xE2, b"ICC_PROFILE\0\x01\x01test-icc");
    let with_xmp = inject_jpeg_segment(
        &with_icc,
        0xE1,
        b"http://ns.adobe.com/xap/1.0/\0<rdf:Description exif:GPSLatitude=\"52,22N\" xmp:Rating=\"5\"/>",
    );
    let sample_jpg = inject_jpeg_segment(&with_xmp, 0xE1, &build_test_exif_gps_segment());

    // Open fresh archive with 2 albums
    let (st, _) = send_json(
        &app,
        Method::POST,
        "/api/archives/open",
        Some(json!({
            "path": local_root.to_string_lossy(),
            "name": "P3 Test Archive",
            "roots": [{
                "id": "default",
                "path": "",
                "label": "Library",
                "icon": "folder",
                "publishByDefault": true
            }],
            "createIfMissing": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let alb_a = "2026/20260701 Alps";
    let alb_b = "2026/20260702 Coast";
    std::fs::create_dir_all(local_root.join(alb_a)).unwrap();
    std::fs::create_dir_all(local_root.join(alb_b)).unwrap();
    std::fs::write(local_root.join(alb_a).join("IMG_A1.JPG"), &sample_jpg).unwrap();
    std::fs::write(local_root.join(alb_b).join("IMG_B1.JPG"), &sample_jpg).unwrap();

    // 1. Update publish profile metadataPolicy to strip_gps and verify config + publish status
    let (st, cfg_res) = send_json(&app, Method::GET, "/api/config", None).await;
    assert_eq!(st, StatusCode::OK);
    let mut profiles = cfg_res["config"]["publishProfiles"].as_array().unwrap().clone();
    profiles[0]["metadataPolicy"] = json!("strip_gps");
    let (st, saved) = send_json(
        &app,
        Method::PUT,
        "/api/config",
        Some(json!({ "publishProfiles": profiles })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(saved["config"]["publishProfiles"][0]["metadataPolicy"], "strip_gps");

    let (st, pub_st) = send_json(&app, Method::GET, "/api/publish/status", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pub_st["profiles"][0]["metadataPolicy"], "strip_gps");

    // 2. Collections CRUD + cross-album items + rename album referential integrity
    let (st, col) = send_json(
        &app,
        Method::POST,
        "/api/collections",
        Some(json!({ "name": "Portfolio 2026", "description": "Client highlights" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let col_id = col["id"].as_str().unwrap().to_string();

    let (st, add_res) = send_json(
        &app,
        Method::POST,
        &format!("/api/collections/{}/items", urlencoding::encode(&col_id)),
        Some(json!({
            "items": [
                { "albumId": alb_a, "photoId": "IMG_A1" },
                { "albumId": alb_b, "photoId": "IMG_B1" }
            ]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(add_res["addedCount"], 2);

    let (st, col_list) = send_json(&app, Method::GET, "/api/collections", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(col_list["collections"].as_array().unwrap().len(), 1);
    assert_eq!(col_list["collections"][0]["itemCount"], 2);

    let (st, col_detail) = send_json(
        &app,
        Method::GET,
        &format!("/api/collections/{}", urlencoding::encode(&col_id)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(col_detail["photos"].as_array().unwrap().len(), 2);

    // Rename alb_a -> verify collection item updated automatically
    let (st, ren) = send_json(
        &app,
        Method::POST,
        &format!("/api/albums/{}/rename", urlencoding::encode(alb_a)),
        Some(json!({ "newFolderName": "20260701 Dolomites" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let new_alb_a = ren["newAlbumId"].as_str().unwrap().to_string();
    assert_eq!(new_alb_a, "2026/20260701 Dolomites");

    let (st, col_after_ren) = send_json(
        &app,
        Method::GET,
        &format!("/api/collections/{}", urlencoding::encode(&col_id)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(col_after_ren["photos"].as_array().unwrap().len(), 2);
    assert!(col_after_ren["missingItems"].as_array().unwrap().is_empty());

    // Remove one item & delete collection
    let (st, rem) = send_json(
        &app,
        Method::POST,
        &format!("/api/collections/{}/items/remove", urlencoding::encode(&col_id)),
        Some(json!({
            "items": [{ "albumId": alb_b, "photoId": "IMG_B1" }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rem["removedCount"], 1);

    // 3a. Quick export into album subfolder Exports/Client with strip_gps
    let (st, exp_sub) = send_json(
        &app,
        Method::POST,
        "/api/export/photos",
        Some(json!({
            "items": [{ "albumId": new_alb_a, "photoId": "IMG_A1" }],
            "albumExportSubfolder": "Exports/Client",
            "maxEdgePx": 64,
            "jpegQuality": 88,
            "metadataPolicy": "strip_gps",
            "useEditorCli": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "export subfolder failed: {:?}", exp_sub);
    assert_eq!(exp_sub["exportedCount"], 1);
    let sub_out_path = local_root.join(&new_alb_a).join("Exports/Client/IMG_A1.jpg");
    assert!(sub_out_path.is_file());
    let sub_bytes = std::fs::read(&sub_out_path).unwrap();
    let (dims, app1, app2) = parse_jpeg_info(&sub_bytes);
    let (w, h) = dims.expect("expected SOF dims");
    assert!(w <= 64 && h <= 64);
    assert!(app1.windows(8).any(|w| w == b"Leica Q3"), "camera model should be kept");
    assert!(!app1.windows(11).any(|w| w == b"GPSLatitude"), "GPS should be stripped from XMP");
    assert!(app2.windows(11).any(|w| w == b"ICC_PROFILE"), "ICC profile should be kept");

    // 3b. Quick export into custom directory across 2 albums with strip_all
    let (st, exp_custom) = send_json(
        &app,
        Method::POST,
        "/api/export/photos",
        Some(json!({
            "items": [
                { "albumId": new_alb_a, "photoId": "IMG_A1" },
                { "albumId": alb_b, "photoId": "IMG_B1" }
            ],
            "destinationDir": custom_export.to_string_lossy(),
            "maxEdgePx": 64,
            "jpegQuality": 85,
            "metadataPolicy": "strip_all",
            "useEditorCli": false,
            "filenamePrefix": "web_"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "custom export failed: {:?}", exp_custom);
    assert_eq!(exp_custom["exportedCount"], 2);
    let custom_out_path = custom_export.join("web_IMG_A1.jpg");
    assert!(custom_out_path.is_file());
    let custom_bytes = std::fs::read(&custom_out_path).unwrap();
    let (dims2, app1_2, app2_2) = parse_jpeg_info(&custom_bytes);
    let (w2, h2) = dims2.expect("expected SOF dims");
    assert!(w2 <= 64 && h2 <= 64);
    assert!(app1_2.is_empty(), "strip_all should drop all APP1 segments");
    assert!(app2_2.windows(11).any(|w| w == b"ICC_PROFILE"), "strip_all should keep ICC profile");

    // Delete collection
    let (st, del_res) = send_json(
        &app,
        Method::DELETE,
        &format!("/api/collections/{}", urlencoding::encode(&col_id)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_res["ok"], true);

    eridani_core::config::mark_session_archive_confirmed(false);
    if let Some(p) = prev {
        std::env::set_var("ERIDANI_HOME", p);
    } else {
        std::env::remove_var("ERIDANI_HOME");
    }
}




