use axum::{
    body::Body,
    extract::{Path as AxumPath, Query},
    http::{header, HeaderMap, StatusCode, Uri},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::{get, post, put},
    Json, Router,
};
use eridani_core::{
    cache_db,
    config::{
        load_config, parse_and_validate_album_id, resolve_album_path, resolve_safe_album_file,
        save_config,
    },
    devices::list_ingest_devices,
    events::{emit_library_changed, global_event_hub, ServerEvent},
    ingest::{run_ingest, scan_ingest_device},
    models::{AppConfigPatch, IngestRequest, PhotoCategory, PickFlag, PublishRulePatch, SyncDirection},
    publish::{
        get_publish_overview, publish_album, publish_all_pending, unpublish_album,
        update_album_publish_rule,
    },
    rapidraw::{check_rapidraw_cli, open_in_rapidraw, reveal_in_file_manager},
    sandbox::{get_sandbox_status, initialize_sandbox},
    scanner::{
        get_album_detail, invalidate_nas_scan_cache, list_merged_albums_with_refresh,
        resolve_rapidraw_edit_source,
    },
    sync::{
        list_recent_sync_jobs, offload_album_from_mac, preview_album_sync, run_album_sync,
        test_nas_connection,
    },
    thumbnails::{
        compute_edited_thumbnail_etag, compute_thumbnail_etag,
        get_or_create_edited_thumbnail_dedup, get_or_create_thumbnail_dedup,
        render_album_edited_previews, warm_album_offline_covers_with_edits, ThumbnailVariant,
    },
    watcher::notify_config_reloaded,
    xmp::write_xmp_cull_metadata,
};
use futures_util::stream::{self, Stream};
use serde::Deserialize;
use serde_json::json;
use std::{
    convert::Infallible,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt as _;
use tower_http::{compression::CompressionLayer, cors::CorsLayer};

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

fn etag_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(raw) = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let quoted = format!("\"{}\"", etag);
    raw.split(',')
        .map(|s| s.trim())
        .any(|cand| cand == "*" || cand == etag || cand == quoted)
}

async fn health() -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "service": "eridani-photo-manager",
        "runtime": "rust"
    }))
}

async fn events_handler(
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let hub = global_event_hub();
    let rx = hub.subscribe();
    let snapshots = hub.active_job_snapshots();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(ev) => {
            let payload = serde_json::to_string(&ev).unwrap_or_else(|_| "{}".to_string());
            Some(Ok(Event::default().data(payload)))
        }
        Err(_) => None,
    });
    // Send an immediate connected comment/event so clients confirm the stream is live,
    // and replay any active job snapshots so reloads recover in-flight progress.
    let mut initial_events = vec![Ok::<Event, Infallible>(
        Event::default().comment("eridani-connected"),
    )];
    if !snapshots.is_empty() {
        let payload = serde_json::to_string(&ServerEvent::JobSnapshot { jobs: snapshots })
            .unwrap_or_else(|_| "{}".to_string());
        initial_events.push(Ok(Event::default().data(payload)));
    }
    let initial = stream::iter(initial_events);
    Sse::new(initial.chain(stream)).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("ping"),
    )
}

async fn cancel_job_handler(AxumPath(job_id): AxumPath<String>) -> impl IntoResponse {
    let ok = global_event_hub().cancel_job(&job_id);
    Json(json!({ "ok": ok, "jobId": job_id }))
}

async fn get_config_handler() -> impl IntoResponse {
    let config = load_config();
    let sandbox = get_sandbox_status();
    Json(json!({ "config": config, "sandbox": sandbox }))
}

async fn put_config_handler(Json(patch): Json<AppConfigPatch>) -> Response {
    match save_config(patch) {
        Ok(config) => {
            invalidate_nas_scan_cache();
            notify_config_reloaded();
            emit_library_changed("config_updated", None);
            Json(json!({ "config": config })).into_response()
        }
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
        Ok((config, status)) => {
            invalidate_nas_scan_cache();
            notify_config_reloaded();
            emit_library_changed("sandbox_initialized", None);
            Json(json!({ "config": config, "status": status })).into_response()
        }
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct ListAlbumsQuery {
    refresh: Option<String>,
}

async fn list_albums_handler(Query(query): Query<ListAlbumsQuery>) -> impl IntoResponse {
    let config = load_config();
    let force_refresh = matches!(
        query.refresh.as_deref(),
        Some("1") | Some("true") | Some("yes")
    );
    Json(list_merged_albums_with_refresh(&config, force_refresh).await)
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
    invalidate_nas_scan_cache();
    emit_library_changed("album_created", Some(parsed.normalized_id.clone()));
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
        Ok(Some(detail)) => {
            // Warm up to 3 offline covers in the background for local albums.
            if detail.summary.has_local {
                if let Ok(local_dir) =
                    resolve_album_path(Path::new(&config.local_root), &detail.summary.id)
                {
                    let norm_id = detail.summary.id.clone();
                    let preview_entries: Vec<(String, Option<String>)> = detail
                        .photos
                        .iter()
                        .filter_map(|u| {
                            if u.edited_preview_cached {
                                if let (Some(src), Some(rr)) =
                                    (resolve_rapidraw_edit_source(u), u.rrdata_file.as_ref())
                                {
                                    return Some((src.name.clone(), Some(rr.name.clone())));
                                }
                            }
                            u.jpeg_file
                                .as_ref()
                                .or(u.other_image_file.as_ref())
                                .or(u.raw_file.as_ref())
                                .map(|f| (f.name.clone(), None))
                        })
                        .take(3)
                        .collect();
                    if !preview_entries.is_empty() {
                        tokio::task::spawn_blocking(move || {
                            warm_album_offline_covers_with_edits(
                                &norm_id,
                                &local_dir,
                                &preview_entries,
                            );
                        });
                    }
                }
            }
            Json(detail).into_response()
        }
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn album_cover_handler(
    AxumPath((album_id, index)): AxumPath<(String, usize)>,
    headers: HeaderMap,
) -> Response {
    let decoded_album = decode_param(&album_id);
    let parsed = match parse_and_validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if index >= 3 {
        return err_json(StatusCode::NOT_FOUND, "Cover not found");
    }
    let norm_id = parsed.normalized_id;
    let bytes = tokio::task::spawn_blocking(move || cache_db::get_album_cover(&norm_id, index))
        .await
        .ok()
        .flatten();
    let Some(bytes) = bytes else {
        return err_json(StatusCode::NOT_FOUND, "Cover not cached");
    };
    let etag = format!("cover-{}-{}", index, bytes.len());
    if etag_matches(&headers, &etag) {
        return Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .header(header::ETAG, format!("\"{}\"", etag))
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::empty())
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/webp")
        .header(header::ETAG, format!("\"{}\"", etag))
        .header(header::CACHE_CONTROL, "public, max-age=3600")
        .body(Body::from(bytes))
        .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"))
}

#[derive(Deserialize)]
struct ThumbQuery {
    variant: Option<String>,
}

async fn album_thumb_handler(
    AxumPath((album_id, filename)): AxumPath<(String, String)>,
    Query(query): Query<ThumbQuery>,
    headers: HeaderMap,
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

    if let Ok(etag) = compute_thumbnail_etag(&file_path, variant) {
        if etag_matches(&headers, &etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, format!("\"{}\"", etag))
                .header(header::CACHE_CONTROL, "public, max-age=3600")
                .body(Body::empty())
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
        }
    }

    match get_or_create_thumbnail_dedup(file_path, variant).await {
        Ok(out) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, out.content_type)
            .header(header::ETAG, format!("\"{}\"", out.etag))
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::from(out.bytes))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
struct EditedPreviewQuery {
    variant: Option<String>,
    #[serde(rename = "v")]
    _v: Option<String>,
}

async fn photo_edited_preview_handler(
    AxumPath((album_id, photo_id)): AxumPath<(String, String)>,
    Query(query): Query<EditedPreviewQuery>,
    headers: HeaderMap,
) -> Response {
    let config = load_config();
    let variant = if query.variant.as_deref() == Some("grid") {
        ThumbnailVariant::Grid
    } else {
        ThumbnailVariant::Preview
    };
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match parse_and_validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let cli = check_rapidraw_cli(&config);
    if !cli.available {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("RapidRAW CLI is not available at {}", cli.binary_path),
        );
    }

    let detail = match get_album_detail(&config, &parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let Some(photo) = detail.photos.iter().find(|p| p.id == decoded_photo) else {
        return err_json(StatusCode::NOT_FOUND, "Photo not found");
    };
    let (Some(ref rr_meta), Some(src_meta)) =
        (&photo.rrdata_file, resolve_rapidraw_edit_source(photo))
    else {
        return err_json(StatusCode::NOT_FOUND, "Photo has no RapidRAW .rrdata edit");
    };

    let mut resolved_pair: Option<(PathBuf, PathBuf)> = None;
    let candidate_roots = [
        Some(PathBuf::from(&config.local_root)),
        (config.nas_mode == eridani_core::models::NasMode::Local
            && !config.nas_local_path.trim().is_empty())
        .then(|| PathBuf::from(&config.nas_local_path)),
    ];
    for root in candidate_roots.into_iter().flatten() {
        if let Ok(album_dir) = resolve_album_path(&root, &parsed.normalized_id) {
            let src_res = resolve_safe_album_file(&album_dir, &src_meta.name);
            let rr_res = resolve_safe_album_file(&album_dir, &rr_meta.name);
            if let (Ok(src_path), Ok(rr_path)) = (src_res, rr_res) {
                if src_path.is_file() && rr_path.is_file() {
                    resolved_pair = Some((src_path, rr_path));
                    break;
                }
            }
        }
    }

    let Some((source_path, rrdata_path)) = resolved_pair else {
        return err_json(StatusCode::NOT_FOUND, "Source or .rrdata file not found locally");
    };

    if let Ok(etag) = compute_edited_thumbnail_etag(&source_path, &rrdata_path, variant) {
        if etag_matches(&headers, &etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, format!("\"{}\"", etag))
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(Body::empty())
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
        }
    }

    match get_or_create_edited_thumbnail_dedup(cli.binary_path, source_path, rrdata_path, variant)
        .await
    {
        Ok(out) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, out.content_type)
            .header(header::ETAG, format!("\"{}\"", out.etag))
            .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
            .body(Body::from(out.bytes))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Err(err) => err_json(StatusCode::BAD_GATEWAY, err.to_string()),
    }
}

async fn render_album_previews_handler(AxumPath(album_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let parsed = match parse_and_validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let cli = check_rapidraw_cli(&config);
    if !cli.available {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("RapidRAW CLI is not available at {}", cli.binary_path),
        );
    }

    match render_album_edited_previews(&config, &parsed.normalized_id).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PhotoRatingBody {
    rating: Option<i32>,
    pick_flag: Option<PickFlag>,
}

async fn rate_photo_handler(
    AxumPath((album_id, photo_id)): AxumPath<(String, String)>,
    Json(body): Json<PhotoRatingBody>,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match parse_and_validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let detail = match get_album_detail(&config, &parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let Some(photo) = detail.photos.iter().find(|p| p.id == decoded_photo) else {
        return err_json(StatusCode::NOT_FOUND, "Photo not found");
    };
    if photo.location == eridani_core::models::PhotoLocation::Nas {
        return err_json(
            StatusCode::BAD_REQUEST,
            "Pull this album locally before editing ratings or flags.",
        );
    }

    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let rel_xmp = if let Some(ref existing) = photo.xmp_file {
        existing.name.clone()
    } else if let Some(primary) = photo
        .raw_file
        .as_ref()
        .or(photo.jpeg_file.as_ref())
        .or(photo.other_image_file.as_ref())
    {
        let p = Path::new(&primary.name);
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&photo.id);
        match p.parent().filter(|par| !par.as_os_str().is_empty()) {
            Some(parent) => format!("{}/{}.xmp", parent.to_string_lossy(), stem),
            None => format!("{}.xmp", stem),
        }
    } else {
        return err_json(StatusCode::BAD_REQUEST, "Photo has no primary file");
    };

    let xmp_path = match resolve_safe_album_file(&local_dir, &rel_xmp) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let rating = body.rating;
    let pick_flag = body.pick_flag;
    let write_res = tokio::task::spawn_blocking(move || {
        write_xmp_cull_metadata(&xmp_path, rating, pick_flag)
    })
    .await;

    match write_res {
        Ok(Ok(xmp)) => {
            invalidate_nas_scan_cache();
            emit_library_changed("photo_rated", Some(parsed.normalized_id.clone()));
            Json(json!({
                "ok": true,
                "albumId": parsed.normalized_id,
                "photoId": decoded_photo,
                "xmp": xmp
            }))
            .into_response()
        }
        Ok(Err(err)) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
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
    headers: HeaderMap,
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

    if let Ok(etag) = compute_thumbnail_etag(&file_abs, ThumbnailVariant::Grid) {
        if etag_matches(&headers, &etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, format!("\"{}\"", etag))
                .header(header::CACHE_CONTROL, "public, max-age=3600")
                .body(Body::empty())
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
        }
    }

    match get_or_create_thumbnail_dedup(file_abs, ThumbnailVariant::Grid).await {
        Ok(out) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, out.content_type)
            .header(header::ETAG, format!("\"{}\"", out.etag))
            .header(header::CACHE_CONTROL, "public, max-age=3600")
            .body(Body::from(out.bytes))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
        Err(err) => err_json(StatusCode::NOT_FOUND, err.to_string()),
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
        Ok(res) => {
            invalidate_nas_scan_cache();
            emit_library_changed("ingest_completed", Some(res.album_id.clone()));
            Json(res).into_response()
        }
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
    let res = run_album_sync(&config, &body.album_id, SyncDirection::Push).await;
    invalidate_nas_scan_cache();
    emit_library_changed("sync_push", Some(res.album_id.clone()));
    Json(res)
}

async fn sync_pull_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    let res = run_album_sync(&config, &body.album_id, SyncDirection::Pull).await;
    invalidate_nas_scan_cache();
    emit_library_changed("sync_pull", Some(res.album_id.clone()));
    Json(res)
}

async fn sync_offload_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    let res = offload_album_from_mac(&config, &body.album_id).await;
    invalidate_nas_scan_cache();
    emit_library_changed("sync_offload", Some(res.album_id.clone()));
    Json(res)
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
    let res = publish_album(&config, &decoded).await;
    invalidate_nas_scan_cache();
    emit_library_changed("publish_completed", Some(res.album_id.clone()));
    Json(res).into_response()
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
            invalidate_nas_scan_cache();
            emit_library_changed("unpublished", Some(id.clone()));
            Json(json!({ "ok": ok, "albumId": id, "message": message })).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn publish_run_all_handler() -> impl IntoResponse {
    let config = load_config();
    let jobs = publish_all_pending(&config).await;
    invalidate_nas_scan_cache();
    emit_library_changed("publish_all_completed", None);
    Json(json!({ "jobs": jobs }))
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
    let api_and_static = Router::new()
        .route("/api/health", get(health))
        .route("/api/jobs/{jobId}/cancel", post(cancel_job_handler))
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
            "/api/albums/{albumId}/cover/{index}",
            get(album_cover_handler),
        )
        .route(
            "/api/albums/{albumId}/thumb/{filename}",
            get(album_thumb_handler),
        )
        .route(
            "/api/albums/{albumId}/photos/{photoId}/edited-preview",
            get(photo_edited_preview_handler),
        )
        .route(
            "/api/albums/{albumId}/render-previews",
            post(render_album_previews_handler),
        )
        .route(
            "/api/albums/{albumId}/photos/{photoId}/rating",
            post(rate_photo_handler),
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
        .layer(CompressionLayer::new());

    // Keep SSE stream outside CompressionLayer so events flush immediately without buffering.
    Router::new()
        .route("/api/events", get(events_handler))
        .merge(api_and_static)
        .layer(CorsLayer::permissive())
}

pub async fn serve(listener: tokio::net::TcpListener) -> std::io::Result<()> {
    axum::serve(listener, build_router()).await
}
