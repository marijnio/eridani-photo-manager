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
    collections::{
        add_items_to_collection, create_collection, delete_collection, get_collection_detail,
        list_collection_summaries, move_photos_in_collections, remove_deleted_photos_from_collections,
        remove_items_from_collection, rename_album_in_collections, update_collection,
    },
    config::{
        browse_directories, build_album_id_in_root, create_directory, inspect_archive_folder,
        is_valid_segment, list_archives_overview, load_config, load_config_with_writability,
        open_archive, rename_album_cover_key, resolve_album_path, resolve_safe_album_file,
        save_config, set_album_cover, update_archive_preferences, update_recent_archive,
        validate_album_id,
    },
    devices::{eject_ingest_device, list_ingest_devices},
    editors::{
        check_editor_cli, detect_installed_editors, open_in_editor, resolve_edit_source,
        reveal_in_file_manager,
    },
    events::{emit_library_changed, global_event_hub, ServerEvent},
    exif::reset_exif_memory_cache,
    ingest::{run_ingest, scan_ingest_device},
    models::{
        AppConfigPatch, BatchMetadataPatch, BatchMetadataResult, CollectionItemRef,
        DeletePhotosRequest, DeletePhotosResult, IngestRequest, MovePhotosRequest,
        MovePhotosResult, OpenArchiveRequest, PickFlag, PublishRulePatch, QuickExportRequest,
        RenameAlbumRequest, RenameAlbumResult, SearchQuery, SetAlbumCoverRequest, SyncDirection,
        SyncResolveRequest,
    },
    publish::{
        clear_recent_publish_jobs, get_publish_overview, publish_album, publish_all_pending,
        rename_album_publish_rules, run_quick_export, test_publish_profile, unpublish_album,
        update_album_publish_rule,
    },
    rclone::list_rclone_remotes,
    sandbox::{get_sandbox_status, initialize_sandbox},
    scanner::{
        get_album_detail, invalidate_cloud_scan_cache, list_merged_albums_with_refresh,
        resolve_photo_edit_pair_fast,
    },
    search::{query_search_index, rebuild_search_index, reindex_album_in_search, reset_search_memory_cache},
    storage::{get_storage_overview, offload_albums_batch},
    sync::{
        check_safe_one_way_sync, clear_recent_sync_jobs, execute_sync_resolution,
        list_recent_sync_jobs, offload_album_from_local, preview_album_sync, run_album_sync,
        test_cloud_connection,
    },
    sync_compare::{compare_album, inspect_sync_conflict, render_compare_preview},
    sync_state::{rename_album_baseline, reset_sync_state_handles},
    thumbnails::{
        cancel_background_warming, clear_thumbs_cache, compute_edited_thumbnail_etag,
        compute_full_image_etag, compute_thumbnail_etag, get_full_resolution_image,
        get_or_create_edited_thumbnail_dedup_with_priority, get_or_create_thumbnail_dedup,
        get_or_create_thumbnail_dedup_with_priority, render_album_edited_previews,
        schedule_album_preview_warm, warm_album_offline_covers_with_edits,
        warm_album_offline_proxies, RenderPriority, ThumbnailVariant,
    },
    af_points::extract_af_points,
    watcher::notify_config_reloaded,
    xmp::{
        compute_patched_metadata, read_embedded_xmp_metadata, read_xmp_file,
        write_photo_sidecar_metadata,
    },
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

fn reset_archive_runtime_caches() {
    cancel_background_warming();
    invalidate_cloud_scan_cache();
    reset_search_memory_cache();
    reset_exif_memory_cache();
    cache_db::reset_cache_handles();
    reset_sync_state_handles();
    clear_recent_sync_jobs();
    clear_recent_publish_jobs();
}

async fn get_config_handler() -> impl IntoResponse {
    let config = load_config_with_writability();
    let sandbox = get_sandbox_status();
    let archives = list_archives_overview();
    Json(json!({ "config": config, "sandbox": sandbox, "archives": archives }))
}

async fn put_config_handler(Json(patch): Json<AppConfigPatch>) -> Response {
    let prev_root = load_config().local_root;
    let switching_root = patch
        .local_root
        .as_deref()
        .map(|p| p.trim() != prev_root.trim())
        .unwrap_or(false);
    match save_config(patch) {
        Ok(config) => {
            if switching_root {
                reset_archive_runtime_caches();
            } else {
                cancel_background_warming();
                invalidate_cloud_scan_cache();
            }
            notify_config_reloaded();
            emit_library_changed(
                if switching_root {
                    "archive_switched"
                } else {
                    "config_updated"
                },
                None,
            );
            let archives = list_archives_overview();
            Json(json!({ "config": config, "archives": archives })).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn list_archives_handler() -> impl IntoResponse {
    Json(list_archives_overview())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InspectArchiveBody {
    path: String,
}

async fn inspect_archive_handler(Json(body): Json<InspectArchiveBody>) -> Response {
    match inspect_archive_folder(&body.path) {
        Ok(result) => Json(result).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn open_archive_handler(Json(req): Json<OpenArchiveRequest>) -> Response {
    let has_running_job = global_event_hub()
        .active_job_snapshots()
        .iter()
        .any(|j| j.status == "running");
    if has_running_job {
        return err_json(
            StatusCode::CONFLICT,
            "Cannot switch archive while a background job is running. Wait for or cancel active jobs first.",
        );
    }
    match open_archive(req) {
        Ok((config, archives)) => {
            reset_archive_runtime_caches();
            notify_config_reloaded();
            emit_library_changed("archive_switched", None);
            let sandbox = get_sandbox_status();
            Json(json!({
                "config": config,
                "archives": archives,
                "sandbox": sandbox
            }))
            .into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchivePrefsBody {
    auto_open_last_archive: bool,
}

async fn update_archive_prefs_handler(Json(body): Json<ArchivePrefsBody>) -> Response {
    match update_archive_preferences(body.auto_open_last_archive) {
        Ok(overview) => Json(overview).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PinArchiveBody {
    pinned: bool,
}

async fn pin_archive_handler(
    AxumPath(archive_id): AxumPath<String>,
    Json(body): Json<PinArchiveBody>,
) -> Response {
    let decoded = decode_param(&archive_id);
    match update_recent_archive(&decoded, Some(body.pinned), false) {
        Ok(overview) => Json(overview).into_response(),
        Err(err) => err_json(StatusCode::NOT_FOUND, err.to_string()),
    }
}

async fn remove_recent_archive_handler(AxumPath(archive_id): AxumPath<String>) -> Response {
    let decoded = decode_param(&archive_id);
    match update_recent_archive(&decoded, None, true) {
        Ok(overview) => Json(overview).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize, Default)]
struct FsBrowseQuery {
    path: Option<String>,
}

async fn fs_browse_handler(Query(query): Query<FsBrowseQuery>) -> Response {
    match browse_directories(query.path.as_deref()) {
        Ok(resp) => Json(resp).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FsMkdirBody {
    parent_path: String,
    name: String,
}

async fn fs_mkdir_handler(Json(body): Json<FsMkdirBody>) -> Response {
    match create_directory(&body.parent_path, &body.name) {
        Ok(path) => Json(json!({ "path": path.to_string_lossy() })).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn detect_editors_handler() -> impl IntoResponse {
    Json(json!({ "editors": detect_installed_editors() }))
}

async fn rclone_remotes_handler() -> impl IntoResponse {
    let config = load_config();
    match list_rclone_remotes(&config.cloud_rclone_bin).await {
        Ok(remotes) => Json(json!({ "available": true, "remotes": remotes })),
        Err(err) => Json(json!({
            "available": false,
            "remotes": [],
            "error": err.to_string()
        })),
    }
}

async fn cloud_test_handler() -> impl IntoResponse {
    let config = load_config();
    Json(test_cloud_connection(&config).await)
}

async fn sandbox_status_handler() -> impl IntoResponse {
    Json(get_sandbox_status())
}

async fn sandbox_init_handler() -> Response {
    match initialize_sandbox().await {
        Ok((config, status)) => {
            cancel_background_warming();
            invalidate_cloud_scan_cache();
            notify_config_reloaded();
            emit_library_changed("sandbox_initialized", None);
            let archives = list_archives_overview();
            Json(json!({ "config": config, "status": status, "archives": archives })).into_response()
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
    root_id: Option<String>,
    relative_path: Option<String>,
    album_id: Option<String>,
}

async fn create_album_handler(Json(body): Json<CreateAlbumBody>) -> Response {
    let config = load_config();
    let parsed = if let Some(ref direct) = body.album_id {
        match validate_album_id(direct) {
            Ok(p) => p,
            Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
        }
    } else {
        let Some(ref root_id) = body.root_id else {
            return err_json(StatusCode::BAD_REQUEST, "Provide rootId and relativePath, or albumId");
        };
        let Some(ref rel) = body.relative_path else {
            return err_json(StatusCode::BAD_REQUEST, "relativePath is required");
        };
        let Some(root) = config.roots.iter().find(|r| r.id == *root_id) else {
            return err_json(StatusCode::BAD_REQUEST, format!("Unknown library root \"{}\"", root_id));
        };
        match build_album_id_in_root(root, rel.trim()) {
            Ok(p) => p,
            Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
        }
    };
    let local_path = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id)
    {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if let Err(err) = std::fs::create_dir_all(&local_path) {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    invalidate_cloud_scan_cache();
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
            if detail.summary.has_local {
                if let Ok(local_dir) =
                    resolve_album_path(Path::new(&config.local_root), &detail.summary.id)
                {
                    let norm_id = detail.summary.id.clone();
                    let editor_kind = config.editor.kind;
                    let preview_entries: Vec<(String, Option<String>)> = detail
                        .photos
                        .iter()
                        .filter_map(|u| {
                            if u.edited_preview_cached {
                                if let (Some(src), Some(sc)) =
                                    (resolve_edit_source(u), u.edit_sidecar_file.as_ref())
                                {
                                    return Some((src.name.clone(), Some(sc.name.clone())));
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
                        let local_dir_covers = local_dir.clone();
                        let norm_id_covers = norm_id.clone();
                        tokio::task::spawn_blocking(move || {
                            warm_album_offline_covers_with_edits(
                                editor_kind,
                                &norm_id_covers,
                                &local_dir_covers,
                                &preview_entries,
                            );
                        });
                    }
                    schedule_album_preview_warm(&config, &norm_id, local_dir, &detail.photos);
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
    let parsed = match validate_album_id(&decoded_album) {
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
    priority: Option<String>,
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
    let parsed = match validate_album_id(&decoded_album) {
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
        && config.cloud_mode == eridani_core::models::CloudMode::Local
        && !config.cloud_local_path.trim().is_empty()
    {
        if let Ok(cloud_dir) =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)
        {
            match resolve_safe_album_file(&cloud_dir, &decoded_file) {
                Ok(cand) if cand.is_file() => resolved_file = Some(cand),
                Ok(_) => {}
                Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
            }
        }
    }

    let Some(file_path) = resolved_file else {
        return err_json(StatusCode::NOT_FOUND, "File not found locally");
    };

    if query.variant.as_deref() == Some("full") {
        if let Ok(etag) = compute_full_image_etag(&file_path) {
            if etag_matches(&headers, &etag) {
                return Response::builder()
                    .status(StatusCode::NOT_MODIFIED)
                    .header(header::ETAG, format!("\"{}\"", etag))
                    .header(header::CACHE_CONTROL, "public, max-age=3600")
                    .body(Body::empty())
                    .unwrap_or_else(|_| {
                        err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")
                    });
            }
        }
        let full_res =
            tokio::task::spawn_blocking(move || get_full_resolution_image(&file_path)).await;
        return match full_res {
            Ok(Ok(out)) => Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, out.content_type)
                .header(header::ETAG, format!("\"{}\"", out.etag))
                .header(header::CACHE_CONTROL, "public, max-age=3600")
                .body(Body::from(out.bytes))
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")),
            Ok(Err(err)) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
            Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        };
    }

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

    let priority = if query.priority.as_deref() == Some("low") {
        RenderPriority::Background
    } else {
        RenderPriority::Interactive
    };
    match get_or_create_thumbnail_dedup_with_priority(
        file_path,
        variant,
        priority,
        config.auto_warm_previews,
    )
    .await
    {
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
    priority: Option<String>,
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
    let priority = if query.priority.as_deref() == Some("low") {
        RenderPriority::Background
    } else {
        RenderPriority::Interactive
    };
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let cli = check_editor_cli(&config.editor);
    if !cli.supports_headless_render || !cli.available {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{} CLI is not available at {}", config.editor.name, cli.binary_path),
        );
    }

    let cfg_for_resolve = config.clone();
    let norm_id_for_resolve = parsed.normalized_id.clone();
    let photo_id_for_resolve = decoded_photo.clone();
    let resolved_pair = match tokio::task::spawn_blocking(move || {
        resolve_photo_edit_pair_fast(&cfg_for_resolve, &norm_id_for_resolve, &photo_id_for_resolve)
    })
    .await
    {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
        Err(err) => return err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };

    let Some((source_path, sidecar_path)) = resolved_pair else {
        return err_json(StatusCode::NOT_FOUND, "Photo edit sidecar not found locally");
    };

    if let Ok(etag) =
        compute_edited_thumbnail_etag(config.editor.kind, &source_path, &sidecar_path, variant)
    {
        if etag_matches(&headers, &etag) {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, format!("\"{}\"", etag))
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(Body::empty())
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
        }
    }

    match get_or_create_edited_thumbnail_dedup_with_priority(
        config.editor,
        source_path,
        sidecar_path,
        variant,
        priority,
    )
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
    let parsed = match validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let cli = check_editor_cli(&config.editor);
    if !cli.supports_headless_render || !cli.available {
        return err_json(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("{} CLI is not available at {}", config.editor.name, cli.binary_path),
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
    label: Option<String>,
}

async fn rate_photo_handler(
    AxumPath((album_id, photo_id)): AxumPath<(String, String)>,
    Json(body): Json<PhotoRatingBody>,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match validate_album_id(&decoded_album) {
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
    if photo.location == eridani_core::models::PhotoLocation::Cloud {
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

    let primary_abs = photo
        .raw_file
        .as_ref()
        .or(photo.jpeg_file.as_ref())
        .or(photo.other_image_file.as_ref())
        .and_then(|f| resolve_safe_album_file(&local_dir, &f.name).ok());

    let rrdata_path = if photo.edit_sidecar_editor
        == Some(eridani_core::models::EditorKind::RapidRaw)
    {
        photo
            .edit_sidecar_file
            .as_ref()
            .and_then(|f| resolve_safe_album_file(&local_dir, &f.name).ok())
    } else if config.editor.kind == eridani_core::models::EditorKind::RapidRaw {
        primary_abs.as_ref().map(|p| {
            let mut s = p.as_os_str().to_os_string();
            s.push(".rrdata");
            PathBuf::from(s)
        })
    } else {
        None
    };

    let sync_mode = config.editor.sidecar_sync_mode;
    let rating = body.rating;
    let pick_flag = body.pick_flag;
    let label = body.label;
    let write_res = tokio::task::spawn_blocking(move || {
        let mut merged = if xmp_path.is_file() {
            read_xmp_file(&xmp_path).unwrap_or_default()
        } else {
            primary_abs
                .as_deref()
                .and_then(read_embedded_xmp_metadata)
                .unwrap_or_default()
        };
        if let Some(r) = rating {
            merged.rating = Some(r.clamp(0, 5));
        }
        if let Some(flag) = pick_flag {
            merged.pick_flag = Some(flag);
        }
        if let Some(ref raw_label) = label {
            let trimmed = raw_label.trim();
            merged.label = if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            };
        }
        write_photo_sidecar_metadata(&xmp_path, rrdata_path.as_deref(), sync_mode, &merged)
    })
    .await;

    match write_res {
        Ok(Ok(xmp)) => {
            invalidate_cloud_scan_cache();
            let alb_for_idx = parsed.normalized_id.clone();
            let cfg_for_idx = config.clone();
            tokio::spawn(async move {
                reindex_album_in_search(&cfg_for_idx, &alb_for_idx).await;
            });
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

async fn photo_af_points_handler(
    AxumPath((album_id, photo_id)): AxumPath<(String, String)>,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match validate_album_id(&decoded_album) {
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
    if photo.location == eridani_core::models::PhotoLocation::Cloud {
        return Json(eridani_core::models::AfPointsResponse::default()).into_response();
    }
    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let Some(primary) = photo
        .raw_file
        .as_ref()
        .or(photo.jpeg_file.as_ref())
        .or(photo.other_image_file.as_ref())
    else {
        return Json(eridani_core::models::AfPointsResponse::default()).into_response();
    };
    let Ok(photo_abs) = resolve_safe_album_file(&local_dir, &primary.name) else {
        return Json(eridani_core::models::AfPointsResponse::default()).into_response();
    };
    let xmp_abs = photo
        .xmp_file
        .as_ref()
        .and_then(|f| resolve_safe_album_file(&local_dir, &f.name).ok());
    let size = primary.size;
    let mtime_ms = primary.mtime_ms;
    let res = tokio::task::spawn_blocking(move || {
        extract_af_points(&photo_abs, xmp_abs.as_deref(), size, mtime_ms)
    })
    .await;
    match res {
        Ok(af) => Json(af).into_response(),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn album_proxy_handler(
    AxumPath((album_id, photo_id)): AxumPath<(String, String)>,
    Query(query): Query<ThumbQuery>,
    headers: HeaderMap,
) -> Response {
    let decoded_album = decode_param(&album_id);
    let decoded_photo = decode_param(&photo_id);
    let parsed = match validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let variant = if query.variant.as_deref() == Some("preview") {
        "preview"
    } else {
        "grid"
    };
    let norm_id = parsed.normalized_id;
    let photo_key = decoded_photo.clone();
    let bytes = tokio::task::spawn_blocking(move || {
        cache_db::get_photo_proxy(&norm_id, &photo_key, variant).or_else(|| {
            if variant == "preview" {
                cache_db::get_photo_proxy(&norm_id, &photo_key, "grid")
            } else {
                None
            }
        })
    })
    .await
    .ok()
    .flatten();

    let Some(bytes) = bytes else {
        return err_json(StatusCode::NOT_FOUND, "Offline proxy not cached");
    };
    let etag = format!("proxy-{}-{}-{}", decoded_photo, variant, bytes.len());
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

async fn warm_album_proxies_handler(AxumPath(album_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let parsed = match validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let detail = match get_album_detail(&config, &parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if !detail.summary.has_local {
        return err_json(StatusCode::BAD_REQUEST, "Album is not available locally");
    }
    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let norm_id = parsed.normalized_id.clone();
    let editor_kind = config.editor.kind;
    let photos = detail.photos;
    let proxied_count = tokio::task::spawn_blocking(move || {
        warm_album_offline_proxies(editor_kind, &norm_id, &local_dir, &photos)
    })
    .await
    .unwrap_or(0);

    emit_library_changed("proxies_warmed", Some(parsed.normalized_id.clone()));
    Json(json!({
        "ok": true,
        "albumId": parsed.normalized_id,
        "proxiedCount": proxied_count
    }))
    .into_response()
}

fn parse_byte_range(header_val: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let raw = header_val.trim().strip_prefix("bytes=")?;
    let first = raw.split(',').next()?.trim();
    let (start_s, end_s) = first.split_once('-')?;
    if start_s.is_empty() {
        let suffix = end_s.parse::<u64>().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start = start_s.parse::<u64>().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_s.is_empty() {
        total_len - 1
    } else {
        end_s.parse::<u64>().ok()?.min(total_len - 1)
    };
    if end < start {
        return None;
    }
    Some((start, end))
}

async fn album_media_handler(
    AxumPath((album_id, filename)): AxumPath<(String, String)>,
    headers: HeaderMap,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let decoded_file = decode_param(&filename);
    let parsed = match validate_album_id(&decoded_album) {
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
        && config.cloud_mode == eridani_core::models::CloudMode::Local
        && !config.cloud_local_path.trim().is_empty()
    {
        if let Ok(cloud_dir) =
            resolve_album_path(Path::new(&config.cloud_local_path), &parsed.normalized_id)
        {
            match resolve_safe_album_file(&cloud_dir, &decoded_file) {
                Ok(cand) if cand.is_file() => resolved_file = Some(cand),
                Ok(_) => {}
                Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
            }
        }
    }

    let Some(file_path) = resolved_file else {
        return err_json(StatusCode::NOT_FOUND, "Media file not found locally");
    };
    let mime = mime_guess::from_path(&file_path).first_or_octet_stream();
    let Ok(meta) = tokio::fs::metadata(&file_path).await else {
        return err_json(StatusCode::NOT_FOUND, "Media file unreadable");
    };
    let total_len = meta.len();

    let range_opt = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|raw| parse_byte_range(raw, total_len));

    let Ok(mut file) = tokio::fs::File::open(&file_path).await else {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed to open media file");
    };

    if let Some((start, end)) = range_opt {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let chunk_len = end - start + 1;
        if file.seek(std::io::SeekFrom::Start(start)).await.is_err() {
            return err_json(StatusCode::RANGE_NOT_SATISFIABLE, "Invalid seek range");
        }
        let mut buf = vec![0u8; chunk_len as usize];
        if file.read_exact(&mut buf).await.is_err() {
            return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed reading media range");
        }
        return Response::builder()
            .status(StatusCode::PARTIAL_CONTENT)
            .header(header::CONTENT_TYPE, mime.as_ref())
            .header(header::ACCEPT_RANGES, "bytes")
            .header(
                header::CONTENT_RANGE,
                format!("bytes {}-{}/{}", start, end, total_len),
            )
            .header(header::CONTENT_LENGTH, chunk_len.to_string())
            .body(Body::from(buf))
            .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"));
    }

    use tokio::io::AsyncReadExt;
    let mut buf = Vec::with_capacity(total_len.min(16 * 1024 * 1024) as usize);
    if file.read_to_end(&mut buf).await.is_err() {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, "Failed reading media file");
    }
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, total_len.to_string())
        .body(Body::from(buf))
        .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"))
}

async fn batch_metadata_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(patch): Json<BatchMetadataPatch>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let parsed = match validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if patch.photo_ids.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "photoIds must not be empty");
    }

    let detail = match get_album_detail(&config, &parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let targets: Vec<(String, PathBuf, Option<PathBuf>, Option<PathBuf>, Option<String>)> = patch
        .photo_ids
        .iter()
        .filter_map(|pid| {
            let photo = detail.photos.iter().find(|p| p.id == *pid)?;
            if photo.location == eridani_core::models::PhotoLocation::Cloud {
                return None;
            }
            let primary_meta = photo
                .raw_file
                .as_ref()
                .or(photo.jpeg_file.as_ref())
                .or(photo.other_image_file.as_ref())
                .or(photo.video_file.as_ref())?;
            let primary_abs = resolve_safe_album_file(&local_dir, &primary_meta.name).ok();
            let rel_xmp = if let Some(ref existing) = photo.xmp_file {
                existing.name.clone()
            } else {
                let p = Path::new(&primary_meta.name);
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&photo.id);
                match p.parent().filter(|par| !par.as_os_str().is_empty()) {
                    Some(parent) => format!("{}/{}.xmp", parent.to_string_lossy(), stem),
                    None => format!("{}.xmp", stem),
                }
            };
            let full_xmp = resolve_safe_album_file(&local_dir, &rel_xmp).ok()?;
            let rrdata_path = if photo.edit_sidecar_editor
                == Some(eridani_core::models::EditorKind::RapidRaw)
            {
                photo
                    .edit_sidecar_file
                    .as_ref()
                    .and_then(|f| resolve_safe_album_file(&local_dir, &f.name).ok())
            } else if config.editor.kind == eridani_core::models::EditorKind::RapidRaw {
                primary_abs.as_ref().map(|p| {
                    let mut s = p.as_os_str().to_os_string();
                    s.push(".rrdata");
                    PathBuf::from(s)
                })
            } else {
                None
            };
            Some((
                pid.clone(),
                full_xmp,
                primary_abs,
                rrdata_path,
                photo.captured_at.clone(),
            ))
        })
        .collect();

    let requested_len = patch.photo_ids.len();
    let skipped_count = requested_len.saturating_sub(targets.len());
    let patch_clone = patch.clone();
    let alb_id = parsed.normalized_id.clone();
    let sync_mode = config.editor.sidecar_sync_mode;

    let res = tokio::task::spawn_blocking(move || {
        let mut updated_xmp = std::collections::HashMap::new();
        let mut errors = Vec::new();
        for (pid, xmp_path, primary_abs, rrdata_path, current_cap) in targets {
            let base = if xmp_path.is_file() {
                read_xmp_file(&xmp_path).unwrap_or_default()
            } else {
                primary_abs
                    .as_deref()
                    .and_then(read_embedded_xmp_metadata)
                    .unwrap_or_default()
            };
            let merged = compute_patched_metadata(base, &patch_clone, current_cap.as_deref());
            match write_photo_sidecar_metadata(
                &xmp_path,
                rrdata_path.as_deref(),
                sync_mode,
                &merged,
            ) {
                Ok(xmp) => {
                    updated_xmp.insert(pid, xmp);
                }
                Err(err) => {
                    errors.push(format!("{}: {}", pid, err));
                }
            }
        }
        BatchMetadataResult {
            album_id: alb_id,
            updated_count: updated_xmp.len(),
            skipped_count,
            updated_xmp,
            errors,
        }
    })
    .await;

    match res {
        Ok(result) => {
            invalidate_cloud_scan_cache();
            let alb_for_idx = parsed.normalized_id.clone();
            let cfg_for_idx = config.clone();
            tokio::spawn(async move {
                reindex_album_in_search(&cfg_for_idx, &alb_for_idx).await;
            });
            emit_library_changed("batch_metadata_updated", Some(parsed.normalized_id));
            Json(result).into_response()
        }
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

fn collect_local_photo_files(photo: &eridani_core::models::PhotoUnit) -> Vec<String> {
    let mut rel_files = std::collections::HashSet::new();
    for f in [
        photo.raw_file.as_ref(),
        photo.jpeg_file.as_ref(),
        photo.other_image_file.as_ref(),
        photo.video_file.as_ref(),
        photo.edit_sidecar_file.as_ref(),
        photo.xmp_file.as_ref(),
    ]
    .into_iter()
    .flatten()
    {
        rel_files.insert(f.name.clone());
    }
    for exp in &photo.exports {
        if exp.location != eridani_core::models::PhotoLocation::Cloud {
            rel_files.insert(exp.file.name.clone());
        }
    }
    let mut sorted: Vec<String> = rel_files.into_iter().collect();
    sorted.sort();
    sorted
}

async fn delete_photos_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(body): Json<DeletePhotosRequest>,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let parsed = match validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if body.photo_ids.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "photoIds must not be empty");
    }

    let detail = match get_album_detail(&config, &parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let local_dir = match resolve_album_path(Path::new(&config.local_root), &parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut targets: Vec<(String, Vec<String>)> = Vec::new();
    let mut skipped_count = 0usize;
    let mut seen_ids = std::collections::HashSet::new();
    for pid in &body.photo_ids {
        if !seen_ids.insert(pid.clone()) {
            continue;
        }
        let Some(photo) = detail.photos.iter().find(|p| p.id == *pid) else {
            skipped_count += 1;
            continue;
        };
        if photo.location == eridani_core::models::PhotoLocation::Cloud {
            skipped_count += 1;
            continue;
        }
        targets.push((pid.clone(), collect_local_photo_files(photo)));
    }

    let permanent = body.permanent;
    let local_root = PathBuf::from(&config.local_root);
    let alb_id = parsed.normalized_id.clone();

    let res = tokio::task::spawn_blocking(move || {
        use std::sync::atomic::{AtomicU64, Ordering};
        static TRASH_SEQ: AtomicU64 = AtomicU64::new(0);
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let seq = TRASH_SEQ.fetch_add(1, Ordering::Relaxed);
        let batch_name = format!("{}_{}_{}", now_secs, std::process::id(), seq);
        let trash_batch_dir = local_root.join(".eridani").join("trash").join(batch_name);
        let mut used_trash = false;

        let mut deleted_photos = 0usize;
        let mut deleted_files = 0usize;
        let mut freed_bytes = 0u64;
        let mut errors = Vec::new();
        let mut deleted_photo_ids = Vec::new();

        for (pid, rel_files) in targets {
            let mut removed_any = false;
            for rel in rel_files {
                let full_path = match resolve_safe_album_file(&local_dir, &rel) {
                    Ok(p) => p,
                    Err(err) => {
                        errors.push(format!("{}/{}: {}", pid, rel, err));
                        continue;
                    }
                };
                if !full_path.is_file() {
                    continue;
                }
                let size = std::fs::metadata(&full_path).map(|m| m.len()).unwrap_or(0);
                let op_res: std::io::Result<()> = if permanent {
                    std::fs::remove_file(&full_path)
                } else {
                    let target = trash_batch_dir.join(&alb_id).join(&rel);
                    if let Some(parent) = target.parent() {
                        if let Err(err) = std::fs::create_dir_all(parent) {
                            errors.push(format!("{}/{}: {}", pid, rel, err));
                            continue;
                        }
                    }
                    match std::fs::rename(&full_path, &target) {
                        Ok(()) => Ok(()),
                        Err(_) => std::fs::copy(&full_path, &target)
                            .and_then(|_| std::fs::remove_file(&full_path)),
                    }
                };
                match op_res {
                    Ok(()) => {
                        if !permanent {
                            used_trash = true;
                        }
                        deleted_files += 1;
                        freed_bytes += size;
                        removed_any = true;
                    }
                    Err(err) => {
                        errors.push(format!("{}/{}: {}", pid, rel, err));
                    }
                }
            }
            if removed_any {
                deleted_photos += 1;
                deleted_photo_ids.push(pid);
            }
        }

        (
            DeletePhotosResult {
                album_id: alb_id,
                deleted_photos,
                deleted_files,
                freed_bytes,
                skipped_count,
                trash_dir: used_trash.then(|| trash_batch_dir.to_string_lossy().into_owned()),
                errors,
            },
            deleted_photo_ids,
        )
    })
    .await;

    match res {
        Ok((result, deleted_photo_ids)) => {
            remove_deleted_photos_from_collections(
                &config.local_root,
                &parsed.normalized_id,
                &deleted_photo_ids,
            );
            invalidate_cloud_scan_cache();
            let alb_for_idx = parsed.normalized_id.clone();
            let cfg_for_idx = config.clone();
            tokio::spawn(async move {
                reindex_album_in_search(&cfg_for_idx, &alb_for_idx).await;
            });
            emit_library_changed("photos_deleted", Some(parsed.normalized_id));
            Json(result).into_response()
        }
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn rename_album_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(body): Json<RenameAlbumRequest>,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let parsed = match validate_album_id(&decoded_album) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let new_name = body.new_folder_name.trim();
    if new_name.is_empty() || !is_valid_segment(new_name) {
        return err_json(StatusCode::BAD_REQUEST, "Invalid folder name");
    }

    let old_id = parsed.normalized_id.clone();
    let new_id = match old_id.rsplit_once('/') {
        Some((parent, _)) => format!("{}/{}", parent, new_name),
        None => new_name.to_string(),
    };
    let new_parsed = match validate_album_id(&new_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    if new_parsed.normalized_id == old_id {
        let local_path = resolve_album_path(Path::new(&config.local_root), &old_id)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Json(RenameAlbumResult {
            old_album_id: old_id,
            new_album_id: new_parsed.normalized_id,
            local_path,
        })
        .into_response();
    }

    let old_dir = match resolve_album_path(Path::new(&config.local_root), &old_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let new_dir = match resolve_album_path(Path::new(&config.local_root), &new_parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if !old_dir.is_dir() {
        return err_json(StatusCode::NOT_FOUND, "Local album folder not found");
    }
    if new_dir.exists() {
        return err_json(
            StatusCode::CONFLICT,
            format!("An album named \"{}\" already exists", new_name),
        );
    }
    if let Err(err) = std::fs::rename(&old_dir, &new_dir) {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }

    let new_id_norm = new_parsed.normalized_id.clone();
    rename_album_cover_key(&config.local_root, &old_id, &new_id_norm);
    rename_album_in_collections(&config.local_root, &old_id, &new_id_norm);
    rename_album_baseline(&config, &old_id, &new_id_norm);
    rename_album_publish_rules(&old_id, &new_id_norm);
    invalidate_cloud_scan_cache();

    let cfg_idx = config.clone();
    let old_idx = old_id.clone();
    let new_idx = new_id_norm.clone();
    tokio::spawn(async move {
        reindex_album_in_search(&cfg_idx, &old_idx).await;
        reindex_album_in_search(&cfg_idx, &new_idx).await;
    });
    emit_library_changed("album_renamed", Some(new_id_norm.clone()));

    Json(RenameAlbumResult {
        old_album_id: old_id,
        new_album_id: new_id_norm,
        local_path: new_dir.to_string_lossy().into_owned(),
    })
    .into_response()
}

async fn move_photos_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(body): Json<MovePhotosRequest>,
) -> Response {
    let config = load_config();
    let decoded_src = decode_param(&album_id);
    let src_parsed = match validate_album_id(&decoded_src) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let dst_parsed = match validate_album_id(body.target_album_id.trim()) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    if body.photo_ids.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "photoIds must not be empty");
    }
    if src_parsed.normalized_id == dst_parsed.normalized_id {
        return err_json(
            StatusCode::BAD_REQUEST,
            "Target album must differ from source album",
        );
    }

    let detail = match get_album_detail(&config, &src_parsed.normalized_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return err_json(StatusCode::NOT_FOUND, "Source album not found"),
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let src_dir = match resolve_album_path(Path::new(&config.local_root), &src_parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let dst_dir = match resolve_album_path(Path::new(&config.local_root), &dst_parsed.normalized_id) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };

    let mut targets: Vec<(String, Vec<String>)> = Vec::new();
    let mut skipped_count = 0usize;
    let mut seen_ids = std::collections::HashSet::new();
    for pid in &body.photo_ids {
        if !seen_ids.insert(pid.clone()) {
            continue;
        }
        let Some(photo) = detail.photos.iter().find(|p| p.id == *pid) else {
            skipped_count += 1;
            continue;
        };
        if photo.location == eridani_core::models::PhotoLocation::Cloud {
            skipped_count += 1;
            continue;
        }
        targets.push((pid.clone(), collect_local_photo_files(photo)));
    }

    let src_id = src_parsed.normalized_id.clone();
    let dst_id = dst_parsed.normalized_id.clone();
    let move_res = tokio::task::spawn_blocking(move || {
        let mut moved_photos = 0usize;
        let mut moved_files = 0usize;
        let mut errors = Vec::new();
        let mut created_dst = false;
        let mut moved_photo_ids = Vec::new();

        for (pid, rel_files) in targets {
            let mut moved_any = false;
            for rel in rel_files {
                let src_file = match resolve_safe_album_file(&src_dir, &rel) {
                    Ok(p) => p,
                    Err(err) => {
                        errors.push(format!("{}/{}: {}", pid, rel, err));
                        continue;
                    }
                };
                if !src_file.is_file() {
                    continue;
                }
                if !created_dst {
                    if let Err(err) = std::fs::create_dir_all(&dst_dir) {
                        errors.push(format!("Failed to create target album: {}", err));
                        return (
                            MovePhotosResult {
                                source_album_id: src_id,
                                target_album_id: dst_id,
                                moved_photos,
                                moved_files,
                                skipped_count,
                                errors,
                            },
                            moved_photo_ids,
                        );
                    }
                    created_dst = true;
                }
                let dst_file = match resolve_safe_album_file(&dst_dir, &rel) {
                    Ok(p) => p,
                    Err(err) => {
                        errors.push(format!("{}/{}: {}", pid, rel, err));
                        continue;
                    }
                };
                if dst_file.exists() {
                    errors.push(format!("{}/{}: already exists in target album", pid, rel));
                    continue;
                }
                if let Some(parent) = dst_file.parent() {
                    if let Err(err) = std::fs::create_dir_all(parent) {
                        errors.push(format!("{}/{}: {}", pid, rel, err));
                        continue;
                    }
                }
                let op = match std::fs::rename(&src_file, &dst_file) {
                    Ok(()) => Ok(()),
                    Err(_) => std::fs::copy(&src_file, &dst_file)
                        .and_then(|_| std::fs::remove_file(&src_file)),
                };
                match op {
                    Ok(()) => {
                        moved_files += 1;
                        moved_any = true;
                    }
                    Err(err) => errors.push(format!("{}/{}: {}", pid, rel, err)),
                }
            }
            if moved_any {
                moved_photos += 1;
                moved_photo_ids.push(pid);
            }
        }

        (
            MovePhotosResult {
                source_album_id: src_id,
                target_album_id: dst_id,
                moved_photos,
                moved_files,
                skipped_count,
                errors,
            },
            moved_photo_ids,
        )
    })
    .await;

    match move_res {
        Ok((result, moved_photo_ids)) => {
            move_photos_in_collections(
                &config.local_root,
                &src_parsed.normalized_id,
                &dst_parsed.normalized_id,
                &moved_photo_ids,
            );
            invalidate_cloud_scan_cache();
            let cfg_idx = config.clone();
            let s_id = src_parsed.normalized_id.clone();
            let d_id = dst_parsed.normalized_id.clone();
            tokio::spawn(async move {
                reindex_album_in_search(&cfg_idx, &s_id).await;
                reindex_album_in_search(&cfg_idx, &d_id).await;
            });
            emit_library_changed("photos_moved", Some(src_parsed.normalized_id));
            Json(result).into_response()
        }
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn set_album_cover_handler(
    AxumPath(album_id): AxumPath<String>,
    Json(body): Json<SetAlbumCoverRequest>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let parsed = match validate_album_id(&decoded) {
        Ok(p) => p,
        Err(err) => return err_json(StatusCode::BAD_REQUEST, err.to_string()),
    };
    let pid = body
        .photo_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Err(err) = set_album_cover(&config.local_root, &parsed.normalized_id, pid) {
        return err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string());
    }
    emit_library_changed("album_cover_updated", Some(parsed.normalized_id.clone()));
    Json(json!({
        "ok": true,
        "albumId": parsed.normalized_id,
        "coverPhotoId": pid,
    }))
    .into_response()
}

async fn quick_export_handler(Json(req): Json<QuickExportRequest>) -> Response {
    let config = load_config();
    let single_album_for_reindex = req
        .album_export_subfolder
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|_| req.items.first())
        .and_then(|it| validate_album_id(it.album_id.trim()).ok())
        .map(|p| p.normalized_id);

    match run_quick_export(&config, req).await {
        Ok(result) => {
            if let Some(alb_id) = single_album_for_reindex {
                invalidate_cloud_scan_cache();
                let cfg_idx = config.clone();
                let alb_idx = alb_id.clone();
                tokio::spawn(async move {
                    reindex_album_in_search(&cfg_idx, &alb_idx).await;
                });
                emit_library_changed("photos_exported", Some(alb_id));
            }
            Json(result).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateCollectionBody {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateCollectionBody {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CollectionItemsBody {
    items: Vec<CollectionItemRef>,
}

async fn list_collections_handler() -> Response {
    let config = load_config();
    let collections = list_collection_summaries(&config).await;
    Json(json!({ "collections": collections })).into_response()
}

async fn create_collection_handler(Json(body): Json<CreateCollectionBody>) -> Response {
    let config = load_config();
    match create_collection(&config.local_root, &body.name, body.description.as_deref()) {
        Ok(col) => {
            emit_library_changed("collections_updated", None);
            (StatusCode::CREATED, Json(col)).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn get_collection_handler(AxumPath(collection_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&collection_id);
    match get_collection_detail(&config, &decoded).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => err_json(StatusCode::NOT_FOUND, "Collection not found"),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn update_collection_handler(
    AxumPath(collection_id): AxumPath<String>,
    Json(body): Json<UpdateCollectionBody>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&collection_id);
    match update_collection(
        &config.local_root,
        &decoded,
        body.name.as_deref(),
        body.description.as_deref(),
    ) {
        Ok(col) => {
            emit_library_changed("collections_updated", None);
            Json(col).into_response()
        }
        Err(err) => {
            let msg = err.to_string();
            let status = if msg.starts_with("Collection not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            err_json(status, msg)
        }
    }
}

async fn delete_collection_handler(AxumPath(collection_id): AxumPath<String>) -> Response {
    let config = load_config();
    let decoded = decode_param(&collection_id);
    match delete_collection(&config.local_root, &decoded) {
        Ok(true) => {
            emit_library_changed("collections_updated", None);
            Json(json!({ "ok": true, "id": decoded })).into_response()
        }
        Ok(false) => err_json(StatusCode::NOT_FOUND, "Collection not found"),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn add_collection_items_handler(
    AxumPath(collection_id): AxumPath<String>,
    Json(body): Json<CollectionItemsBody>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&collection_id);
    match add_items_to_collection(&config.local_root, &decoded, &body.items) {
        Ok((collection, added_count)) => {
            emit_library_changed("collections_updated", None);
            Json(json!({
                "collection": collection,
                "addedCount": added_count,
            }))
            .into_response()
        }
        Err(err) => {
            let msg = err.to_string();
            let status = if msg.starts_with("Collection not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            err_json(status, msg)
        }
    }
}

async fn remove_collection_items_handler(
    AxumPath(collection_id): AxumPath<String>,
    Json(body): Json<CollectionItemsBody>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&collection_id);
    match remove_items_from_collection(&config.local_root, &decoded, &body.items) {
        Ok((collection, removed_count)) => {
            emit_library_changed("collections_updated", None);
            Json(json!({
                "collection": collection,
                "removedCount": removed_count,
            }))
            .into_response()
        }
        Err(err) => {
            let msg = err.to_string();
            let status = if msg.starts_with("Collection not found") {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            };
            err_json(status, msg)
        }
    }
}

async fn storage_clear_cache_handler() -> Response {
    match tokio::task::spawn_blocking(clear_thumbs_cache).await {
        Ok(Ok((cleared_files, freed_bytes))) => Json(json!({
            "ok": true,
            "clearedFiles": cleared_files,
            "freedBytes": freed_bytes
        }))
        .into_response(),
        Ok(Err(err)) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn storage_overview_handler() -> impl IntoResponse {
    let config = load_config();
    Json(get_storage_overview(&config).await)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BatchOffloadBody {
    album_ids: Vec<String>,
}

async fn storage_offload_batch_handler(Json(body): Json<BatchOffloadBody>) -> Response {
    if body.album_ids.is_empty() {
        return err_json(StatusCode::BAD_REQUEST, "albumIds must not be empty");
    }
    let config = load_config();
    let res = offload_albums_batch(&config, &body.album_ids).await;
    invalidate_cloud_scan_cache();
    let cfg_for_idx = config.clone();
    let ids = body.album_ids.clone();
    tokio::spawn(async move {
        for id in ids {
            reindex_album_in_search(&cfg_for_idx, &id).await;
        }
    });
    emit_library_changed("sync_offload_batch", None);
    Json(res).into_response()
}

async fn search_handler(Query(query): Query<SearchQuery>) -> Response {
    let config = load_config();
    match query_search_index(&config, &query).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    }
}

async fn search_rebuild_handler() -> Response {
    let config = load_config();
    match rebuild_search_index(&config).await {
        Ok(stats) => Json(stats).into_response(),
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
    let parsed = match validate_album_id(&decoded) {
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

    let res = if body.action == "file_manager" || body.action == "finder" {
        reveal_in_file_manager(&target).await
    } else {
        open_in_editor(&config.editor, &target).await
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
            invalidate_cloud_scan_cache();
            emit_library_changed("ingest_completed", Some(res.album_id.clone()));
            Json(res).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn eject_device_handler(AxumPath(device_id): AxumPath<String>) -> Response {
    let config = load_config();
    let devices = list_ingest_devices(&config);
    let Some(device) = devices.into_iter().find(|d| d.id == device_id) else {
        return err_json(StatusCode::NOT_FOUND, "Device not found");
    };
    let dev_clone = device.clone();
    match tokio::task::spawn_blocking(move || eject_ingest_device(&dev_clone)).await {
        Ok(Ok(message)) => {
            emit_library_changed("device_ejected", None);
            Json(json!({ "ok": true, "message": message })).into_response()
        }
        Ok(Err(err)) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
        Err(err) => err_json(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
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
    #[serde(default)]
    force: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncCompareBody {
    album_id: String,
    #[serde(default)]
    verify_checksums: bool,
}

async fn sync_compare_handler(Json(body): Json<SyncCompareBody>) -> Response {
    let config = load_config();
    match compare_album(&config, &body.album_id, body.verify_checksums).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SyncInspectBody {
    album_id: String,
    photo_id: String,
    relative_path: Option<String>,
}

async fn sync_inspect_handler(Json(body): Json<SyncInspectBody>) -> Response {
    let config = load_config();
    match inspect_sync_conflict(
        &config,
        &body.album_id,
        &body.photo_id,
        body.relative_path.as_deref(),
    )
    .await
    {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

#[derive(Deserialize)]
struct ComparePreviewQuery {
    kind: Option<String>,
    #[serde(rename = "v")]
    _v: Option<String>,
}

async fn sync_compare_preview_handler(
    AxumPath((album_id, side, relative_path)): AxumPath<(String, String, String)>,
    Query(query): Query<ComparePreviewQuery>,
    headers: HeaderMap,
) -> Response {
    let config = load_config();
    let decoded_album = decode_param(&album_id);
    let decoded_file = decode_param(&relative_path);
    let kind = query.kind.as_deref().unwrap_or("image");

    match render_compare_preview(&config, &decoded_album, &side, &decoded_file, kind).await {
        Ok(out) => {
            if etag_matches(&headers, &out.etag) {
                return Response::builder()
                    .status(StatusCode::NOT_MODIFIED)
                    .header(header::ETAG, format!("\"{}\"", out.etag))
                    .header(header::CACHE_CONTROL, "private, max-age=3600")
                    .body(Body::empty())
                    .unwrap_or_else(|_| {
                        err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error")
                    });
            }
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, out.content_type)
                .header(header::ETAG, format!("\"{}\"", out.etag))
                .header(header::CACHE_CONTROL, "private, max-age=3600")
                .body(Body::from(out.bytes))
                .unwrap_or_else(|_| err_json(StatusCode::INTERNAL_SERVER_ERROR, "Response error"))
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn sync_resolve_handler(Json(payload): Json<SyncResolveRequest>) -> impl IntoResponse {
    let config = load_config();
    let res = execute_sync_resolution(&config, payload).await;
    invalidate_cloud_scan_cache();
    emit_library_changed("sync_resolve", Some(res.album_id.clone()));
    Json(res)
}

async fn sync_push_handler(Json(body): Json<AlbumIdBody>) -> Response {
    let config = load_config();
    if !body.force {
        if let Ok(Some(comparison)) =
            check_safe_one_way_sync(&config, &body.album_id, SyncDirection::Push).await
        {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "Album has conflicts, deletions, or newer cloud changes. Use Compare & Resolve to choose which versions to keep.",
                    "code": "sync_conflict",
                    "comparison": comparison
                })),
            )
                .into_response();
        }
    }
    let res = run_album_sync(&config, &body.album_id, SyncDirection::Push).await;
    invalidate_cloud_scan_cache();
    emit_library_changed("sync_push", Some(res.album_id.clone()));
    Json(res).into_response()
}

async fn sync_pull_handler(Json(body): Json<AlbumIdBody>) -> Response {
    let config = load_config();
    if !body.force {
        if let Ok(Some(comparison)) =
            check_safe_one_way_sync(&config, &body.album_id, SyncDirection::Pull).await
        {
            return (
                StatusCode::CONFLICT,
                Json(json!({
                    "error": "Album has conflicts, deletions, or local changes. Use Compare & Resolve to choose which versions to keep.",
                    "code": "sync_conflict",
                    "comparison": comparison
                })),
            )
                .into_response();
        }
    }
    let res = run_album_sync(&config, &body.album_id, SyncDirection::Pull).await;
    invalidate_cloud_scan_cache();
    emit_library_changed("sync_pull", Some(res.album_id.clone()));
    Json(res).into_response()
}

async fn sync_offload_handler(Json(body): Json<AlbumIdBody>) -> impl IntoResponse {
    let config = load_config();
    let res = offload_album_from_local(&config, &body.album_id).await;
    invalidate_cloud_scan_cache();
    let cfg_for_idx = config.clone();
    let alb_for_idx = res.album_id.clone();
    tokio::spawn(async move {
        reindex_album_in_search(&cfg_for_idx, &alb_for_idx).await;
    });
    emit_library_changed("sync_offload", Some(res.album_id.clone()));
    Json(res)
}

#[derive(Deserialize, Default)]
struct ProfileQuery {
    #[serde(rename = "profileId")]
    profile_id: Option<String>,
}

async fn publish_test_profile_handler(AxumPath(profile_id): AxumPath<String>) -> Response {
    let config = load_config();
    match test_publish_profile(&config, &profile_id).await {
        Ok(res) => Json(res).into_response(),
        Err(err) => err_json(StatusCode::NOT_FOUND, err.to_string()),
    }
}

async fn publish_status_handler(Query(query): Query<ProfileQuery>) -> impl IntoResponse {
    let config = load_config();
    Json(get_publish_overview(&config, query.profile_id.as_deref()).await)
}

async fn publish_rule_handler(
    AxumPath(album_id): AxumPath<String>,
    Query(query): Query<ProfileQuery>,
    Json(patch): Json<PublishRulePatch>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    match update_album_publish_rule(&config, query.profile_id.as_deref(), &decoded, patch).await {
        Ok(summary) => Json(summary).into_response(),
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn publish_run_handler(
    AxumPath(album_id): AxumPath<String>,
    Query(query): Query<ProfileQuery>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    if validate_album_id(&decoded).is_err() {
        return err_json(StatusCode::BAD_REQUEST, "Invalid album ID");
    }
    let res = publish_album(&config, query.profile_id.as_deref(), &decoded).await;
    invalidate_cloud_scan_cache();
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
    Query(query): Query<ProfileQuery>,
    body: Option<Json<UnpublishBody>>,
) -> Response {
    let config = load_config();
    let decoded = decode_param(&album_id);
    let delete_remote = body.and_then(|b| b.delete_remote).unwrap_or(true);
    match unpublish_album(
        &config,
        query.profile_id.as_deref(),
        &decoded,
        delete_remote,
    )
    .await
    {
        Ok((ok, id, message)) => {
            invalidate_cloud_scan_cache();
            emit_library_changed("unpublished", Some(id.clone()));
            Json(json!({ "ok": ok, "albumId": id, "message": message })).into_response()
        }
        Err(err) => err_json(StatusCode::BAD_REQUEST, err.to_string()),
    }
}

async fn publish_run_all_handler(Query(query): Query<ProfileQuery>) -> impl IntoResponse {
    let config = load_config();
    let jobs = publish_all_pending(&config, query.profile_id.as_deref()).await;
    invalidate_cloud_scan_cache();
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
        .route("/api/archives", get(list_archives_handler))
        .route("/api/archives/inspect", post(inspect_archive_handler))
        .route("/api/archives/open", post(open_archive_handler))
        .route("/api/archives/preferences", put(update_archive_prefs_handler))
        .route(
            "/api/archives/{archiveId}",
            put(pin_archive_handler).delete(remove_recent_archive_handler),
        )
        .route("/api/fs/browse", get(fs_browse_handler))
        .route("/api/fs/mkdir", post(fs_mkdir_handler))
        .route("/api/editors/detect", get(detect_editors_handler))
        .route("/api/cloud/test", post(cloud_test_handler))
        .route("/api/cloud/rclone-remotes", get(rclone_remotes_handler))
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
        .route(
            "/api/albums/{albumId}/photos/batch-metadata",
            post(batch_metadata_handler),
        )
        .route(
            "/api/albums/{albumId}/photos/delete",
            post(delete_photos_handler),
        )
        .route(
            "/api/albums/{albumId}/photos/move",
            post(move_photos_handler),
        )
        .route(
            "/api/albums/{albumId}/rename",
            post(rename_album_handler),
        )
        .route(
            "/api/albums/{albumId}/cover",
            put(set_album_cover_handler),
        )
        .route(
            "/api/albums/{albumId}/photos/{photoId}/af-points",
            get(photo_af_points_handler),
        )
        .route(
            "/api/albums/{albumId}/proxies/{photoId}",
            get(album_proxy_handler),
        )
        .route(
            "/api/albums/{albumId}/warm-proxies",
            post(warm_album_proxies_handler),
        )
        .route(
            "/api/albums/{albumId}/media/{filename}",
            get(album_media_handler),
        )
        .route("/api/albums/{albumId}/open", post(open_album_handler))
        .route("/api/export/photos", post(quick_export_handler))
        .route(
            "/api/collections",
            get(list_collections_handler).post(create_collection_handler),
        )
        .route(
            "/api/collections/{collectionId}",
            get(get_collection_handler)
                .put(update_collection_handler)
                .delete(delete_collection_handler),
        )
        .route(
            "/api/collections/{collectionId}/items",
            post(add_collection_items_handler),
        )
        .route(
            "/api/collections/{collectionId}/items/remove",
            post(remove_collection_items_handler),
        )
        .route("/api/storage/overview", get(storage_overview_handler))
        .route("/api/storage/clear-cache", post(storage_clear_cache_handler))
        .route(
            "/api/storage/offload-batch",
            post(storage_offload_batch_handler),
        )
        .route("/api/search", get(search_handler))
        .route("/api/search/rebuild", post(search_rebuild_handler))
        .route("/api/ingest/devices", get(list_devices_handler))
        .route(
            "/api/ingest/devices/{deviceId}/scan",
            get(scan_device_handler),
        )
        .route(
            "/api/ingest/devices/{deviceId}/thumb",
            get(device_thumb_handler),
        )
        .route(
            "/api/ingest/devices/{deviceId}/eject",
            post(eject_device_handler),
        )
        .route("/api/ingest/run", post(run_ingest_handler))
        .route("/api/sync/jobs", get(sync_jobs_handler))
        .route("/api/sync/diff", post(sync_diff_handler))
        .route("/api/sync/compare", post(sync_compare_handler))
        .route("/api/sync/inspect", post(sync_inspect_handler))
        .route(
            "/api/sync/compare-preview/{albumId}/{side}/{relativePath}",
            get(sync_compare_preview_handler),
        )
        .route("/api/sync/resolve", post(sync_resolve_handler))
        .route("/api/sync/push", post(sync_push_handler))
        .route("/api/sync/pull", post(sync_pull_handler))
        .route("/api/sync/offload", post(sync_offload_handler))
        .route("/api/publish/status", get(publish_status_handler))
        .route(
            "/api/publish/profiles/{profileId}/test",
            post(publish_test_profile_handler),
        )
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
