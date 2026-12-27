use axum::{
    body::Body,
    extract::{Path as AxumPath, Query},
    http::{header, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
use eridani_core::{
    config::{
        load_config, parse_and_validate_album_id, resolve_album_path, resolve_safe_album_file,
        save_config,
    },
    devices::list_ingest_devices,
    ingest::{run_ingest, scan_ingest_device},
    models::{AppConfigPatch, IngestRequest, PhotoCategory, PublishRulePatch, SyncDirection},
    publish::{
        get_publish_overview, publish_album, publish_all_pending, unpublish_album,
        update_album_publish_rule,
    },
    rapidraw::{open_in_rapidraw, reveal_in_file_manager},
    sandbox::{get_sandbox_status, initialize_sandbox},
    scanner::{get_album_detail, list_merged_albums},
    sync::{
        list_recent_sync_jobs, offload_album_from_mac, preview_album_sync, run_album_sync,
        test_nas_connection,
    },
    thumbnails::{get_or_create_thumbnail, ThumbnailVariant},
};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use tower_http::cors::CorsLayer;

#[cfg(feature = "embed-web")]
#[derive(rust_embed::RustEmbed)]
#[folder = "../../apps/web/dist"]
struct EmbeddedWeb;

fn err_json(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

fn decode_param(raw: &str) -> String {
    urlencoding::decode(raw)
        .map(|c| c.into_owned())
        .unwrap_or_else(|_| raw.to_string())
}

async fn health() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "service": "eridani-photo-manager",
        "runtime": "rust"
    }))
}

async fn get_config_handler() -> impl IntoResponse {
    let config = load_config();
    let sandbox = get_sandbox_status();
    Json(json!({ "config": config, "sandbox": sandbox }))
}

async fn put_config_handler(Json(patch): Json<AppConfigPatch>) -> Response {
    match save_config(patch) {
        Ok(config) => Json(json!({ "config": config })).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn nas_test_handler() -> impl IntoResponse {
    let config = load_config();
    Json(test_nas_connection(&config).await)
}

async fn sandbox_status_handler() -> impl IntoResponse {
    Json(get_sandbox_status())
}

async fn sandbox_init_handler() -> Response {
    match initialize_sandbox().await {
        Ok((config, status)) => Json(json!({ "config": config, "status": status })).into_response(),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn list_albums_handler() -> impl IntoResponse {
    let config = load_config();
    Json(list_merged_albums(&config).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateAlbumBody {
    category: PhotoCategory,
    year: String,
    folder_name: String,
}

async fn create_album_handler(Json(body): Json<CreateAlbumBody>) -> Response {
    let config = load_config();
    let album_id = format!(
        "{}/{}/{}",
        body.category.as_str(),
        body.year,
        body.folder_name.trim()
    );
    let parsed = match parse_and_validate_album_id(&album_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let local_path = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if let Err(err) = std::fs::create_dir_all(&local_path) {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    Json(json!({
        "albumId": parsed.normalized_id,
        "localPath": local_path.to_string_lossy()
    }))
    .into_response()
}

async fn get_album_handler(AxumPath(album_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    match get_album_detail(&config, &decoded).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
struct ThumbQuery {
    variant: Option<String>,
}

async fn album_thumb_handler(
    AxumPath((album_id, filename)): AxumPath<(String, String)>,
    Query(query): Query<ThumbQuery>,
) -> Response {
    let config = load_config();
    let variant = if query.variant.as_deref() == Some("preview") {
        ThumbnailVariant::Preview
    } else {
        ThumbnailVariant::Grid
    };
    let decoded_album = decode_param(&album_id);
    let decoded_file = decode_param(&filename);
    let parsed = match parse_and_validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut resolved_file: Option<PathBuf> = None;
    if let Ok(local_dir) = resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    {
        match resolve_safe_album_file(&local_dir, &decoded_file) {
            Ok(cand) if cand.is_file() => resolved_file = Some(cand),
            Ok(_) => {}
            Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
        }
    }
    if resolved_file.is_none()
        && config.nas_mode == eridani_core::models::NasMode::Local
        && !config.nas_local_path.trim().is_empty()
    {
        if let Ok(nas_dir) =
            resolve_album_path(Path::new(&config.nas_local_path), &parsed.normalized_id)
        {
            match resolve_safe_album_file(&nas_dir, &decoded_file) {
                Ok(cand) if cand.is_file() => resolved_file = Some(cand),
                Ok(_) => {}
                Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
            }
        }
    }

    let Some(file_path) = resolved_file else {
        return err_json(StatusCode::NOT_FOUND, "File not found locally");
    };

    let thumb = tokio::task::spawn_blocking(move || get_or_create_thumbnail(&file_path, variant))
        .await;
    match thumb {
        Ok(Ok((bytes, content_type))) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::from(bytes))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Ok(Err(err)) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

#[derive(Deserialize)]
struct OpenAlbumBody {
    filename: Option<String>,
    action: String,
}

async fn open_album_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(body): Json<OpenAlbumBody>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let parsed = match parse_and_validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "message": err.to_string() })),
            )
                .into_response()
        }
    };
    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    {
        Ok(p) => p,
        Err(err) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "ok": false, "message": err.to_string() })),
            )
                .into_response()
        }
    };
    let target = match body.filename {
        Some(f) if !f.is_empty() => match resolve_safe_album_file(&local_dir, &f) {
            Ok(p) => p,
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({ "ok": false, "message": err.to_string() })),
                )
                    .into_response()
            }
        },
        _ => local_dir,
    };

    let res = if body.action == "finder" {
        reveal_in_file_manager(&target).await
    } else {
        open_in_rapidraw(&config, &target).await
    };
    match res {
        Ok((ok, message)) => Json(json!({ "ok": ok, "message": message })).into_response(),
        Err(err) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "ok": false, "message": err.to_string() })),
        )
            .into_response(),
    }
}

async fn list_devices_handler() -> impl IntoResponse {
    let config = load_config();
    Json(json!({ "devices": list_ingest_devices(&config) }))
}

async fn scan_device_handler(AxumPath(device_id): AxumPath<String>) -> Response {
    let config = load_config();
    let devices = list_ingest_devices(&config);
    let Some(device) = devices.into_iter().find(|d| d.id == device_id) else {
        return err_json(StatusCode::NOT_FOUND, "Device not found");
    };
    Json(scan_ingest_device(&config, &device).await).into_response()
}

#[derive(Deserialize)]
struct DeviceThumbQuery {
    file: Option<String>,
}

async fn device_thumb_handler(
    AxumPath(device_id): AxumPath<String>,
    Query(query): Query<DeviceThumbQuery>,
) -> Response {
    let config = load_config();
    let devices = list_ingest_devices(&config);
    let Some(device) = devices.into_iter().find(|d| d.id == device_id) else {
        return err_json(StatusCode::NOT_FOUND, "Device or file not found");
    };
    let Some(file_str) = query.file else {
        return err_json(StatusCode::NOT_FOUND, "Device or file not found");
    };

    let mount_abs = std::path::absolute(Path::new(&device.mount_path))
        .unwrap_or_else(|_| PathBuf::from(&device.mount_path));
    let file_abs = std::path::absolute(Path::new(&file_str))
        .unwrap_or_else(|_| PathBuf::from(&file_str));
    if !file_abs.starts_with(&mount_abs) || file_abs == mount_abs {
        return err_json(StatusCode::FORBIDDEN, "Path outside device rejected");
    }

    let thumb = tokio::task::spawn_blocking(move || {
        get_or_create_thumbnail(&file_abs, ThumbnailVariant::Grid)
    })
    .await;
    match thumb {
        Ok(Ok((bytes, content_type))) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(bytes))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Ok(Err(err)) => err_json(StatusCode::NOT_FOUND, err.to_string()),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn run_ingest_handler(Json(payload): Json<IngestRequest>) -> Response {
    if payload.photo_ids.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "photoIds cannot be empty");
    }
    let config = load_config();
    let devices = list_ingest_devices(&config);
    let Some(device) = devices.into_iter().find(|d| d.id == payload.device_id) else {
        return err_json(StatusCode::NOT_FOUND, "Device not found");
    };
    match run_ingest(&config, &device, &payload).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn sync_jobs_handler() -> impl IntoResponse {
    Json(json!({ "jobs": list_recent_sync_jobs() }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncDiffBody {
    album_id: String,
    direction: SyncDirection,
}

async fn sync_diff_handler(Json(body): Json<SyncDiffBody>) -> Response {
    let config = load_config();
    match preview_album_sync(&config, &body.album_id, body.direction, false).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumIdBody {
    album_id: String,
}

async fn sync_push_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    Json(run_album_sync(&config, &body.album_id, SyncDirection::Push).await)
}

async fn sync_pull_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    Json(run_album_sync(&config, &body.album_id, SyncDirection::Pull).await)
}

async fn sync_offload_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    Json(offload_album_from_mac(&config, &body.album_id).await)
}

async fn publish_status_handler() -> impl IntoResponse {
    let config = load_config();
    Json(get_publish_overview(&config).await)
}

async fn publish_rule_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(patch): Json<PublishRulePatch>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    match update_album_publish_rule(&config, &decoded, patch).await {
        Ok(summary) => Json(summary).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn publish_run_handler(AxumPath(album_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    if parse_and_validate_album_id(&decoded).is_err() {
        return err_json(StatusCode::BAD_REQUEST, "Invalid album ID");
    }
    Json(publish_album(&config, &decoded).await).into_response()
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct UnpublishBody {
    delete_remote: Option<bool>,
}

async fn publish_unpublish_handler(
    AxumPath(album_id): AxumPath<String>,
    body: Option<Json<UnpublishBody>>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let delete_remote = body.and_then(|b| b.delete_remote).unwrap_or(true);
    match unpublish_album(&config, &decoded, delete_remote).await {
        Ok((ok, id, message)) => {
            Json(json!({ "ok": ok, "albumId": id, "message": message })).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn publish_run_all_handler() -> impl IntoResponse {
    let config = load_config();
    Json(json!({ "jobs": publish_all_pending(&config).await }))
}

#[cfg(feature = "embed-web")]
async fn static_fallback(uri: Uri) -> Response {
    let req_path = uri.path().trim_start_matches('/');
    if req_path.starts_with("api/") {
        return err_json(StatusCode::NOT_FOUND, "Not found");
    }
    let lookup = if req_path.is_empty() {
        "index.html"
    } else {
        req_path
    };
    if let Some(asset) = EmbeddedWeb::get(lookup) {
        let mime = mime_guess::from_path(lookup).first_or_octet_stream();
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, mime.as_ref())
            .body(Body::from(asset.data.into_owned()))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
    }
    if let Some(index) = EmbeddedWeb::get("index.html") {
        return Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .body(Body::from(index.data.into_owned()))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
    }
    err_json(StatusCode::NOT_FOUND, "Not found")
}

#[cfg(not(feature = "embed-web"))]
async fn static_fallback(uri: Uri) -> Response {
    let req_path = uri.path().trim_start_matches('/');
    if req_path.starts_with("api/") {
        return err_json(StatusCode::NOT_FOUND, "Not found");
    }
    let dist_candidates = [
        std::env::var("ERIDANI_WEB_DIST").ok(),
        Some("apps/web/dist".to_string()),
        Some("../../apps/web/dist".to_string()),
    ];
    let dist_dir = dist_candidates
        .into_iter()
        .flatten()
        .map(PathBuf::from)
        .find(|p| p.join("index.html").is_file());
    let Some(dist_dir) = dist_dir else {
        return err_json(StatusCode::NOT_FOUND, "Frontend dist not found");
    };
    let lookup = if req_path.is_empty() {
        "index.html"
    } else {
        req_path
    };
    let candidate = dist_dir.join(lookup);
    let target = if candidate.is_file() && candidate.starts_with(&dist_dir) {
        candidate
    } else {
        dist_dir.join("index.html")
    };
    match std::fs::read(&target) {
        Ok(bytes) => {
            let mime = mime_guess::from_path(&target).first_or_octet_stream();
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime.as_ref())
                .body(Body::from(bytes))
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"))
        }
        Err(_) => err_json(StatusCode::NOT_FOUND, "Not found"),
    }
}

pub fn build_router() -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/config", get(get_config_handler).put(put_config_handler))
        .route("/api/nas/test", post(nas_test_handler))
        .route("/api/sandbox/status", get(sandbox_status_handler))
        .route("/api/sandbox/init", post(sandbox_init_handler))
        .route(
            "/api/albums",
            get(list_albums_handler).post(create_album_handler),
        )
        .route("/api/albums/{albumId}", get(get_album_handler))
        .route(
            "/api/albums/{albumId}/thumb/{filename}",
            get(album_thumb_handler),
        )
        .route("/api/albums/{albumId}/open", post(open_album_handler))
        .route("/api/ingest/devices", get(list_devices_handler))
        .route(
            "/api/ingest/devices/{deviceId}/scan",
            get(scan_device_handler),
        )
        .route(
            "/api/ingest/devices/{deviceId}/thumb",
            get(device_thumb_handler),
        )
        .route("/api/ingest/run", post(run_ingest_handler))
        .route("/api/sync/jobs", get(sync_jobs_handler))
        .route("/api/sync/diff", post(sync_diff_handler))
        .route("/api/sync/push", post(sync_push_handler))
        .route("/api/sync/pull", post(sync_pull_handler))
        .route("/api/sync/offload", post(sync_offload_handler))
        .route("/api/publish/status", get(publish_status_handler))
        .route(
            "/api/publish/albums/{albumId}/rule",
            put(publish_rule_handler),
        )
        .route(
            "/api/publish/albums/{albumId}/run",
            post(publish_run_handler),
        )
        .route(
            "/api/publish/albums/{albumId}/unpublish",
            post(publish_unpublish_handler),
        )
        .route("/api/publish/run-all", post(publish_run_all_handler))
        .fallback(static_fallback)
        .layer(CorsLayer::permissive())
}
