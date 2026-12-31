use crate::models::IngestDevice;
use chrono::Utc;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::broadcast;

const MAX_JOB_LOGS: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobLogEntry {
    pub timestamp: String,
    pub action: String, // "info" | "upload" | "download" | "update" | "delete" | "copy" | "render" | "verify" | "error"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_bps: Option<u64>,
    pub status: String, // "info" | "done" | "error"
}

impl JobLogEntry {
    pub fn now(
        action: impl Into<String>,
        path: Option<String>,
        detail: impl Into<String>,
        size_bytes: Option<u64>,
        speed_bps: Option<u64>,
        status: impl Into<String>,
    ) -> Self {
        Self {
            timestamp: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            action: action.into(),
            path,
            detail: detail.into(),
            size_bytes,
            speed_bps,
            status: status.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveJobSnapshot {
    pub job_id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    pub indeterminate: bool,
    pub percent: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file: Option<String>,
    pub completed: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_transferred: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed_bps: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file_total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_file_percent: Option<u8>,
    pub message: String,
    pub logs: Vec<JobLogEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerEvent {
    LibraryChanged {
        reason: String,
        #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
        album_id: Option<String>,
    },
    DevicesChanged {
        devices: Vec<IngestDevice>,
    },
    JobProgress {
        #[serde(rename = "jobId")]
        job_id: String,
        kind: String,
        #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
        album_id: Option<String>,
        status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
        indeterminate: bool,
        percent: u8,
        #[serde(rename = "currentFile", skip_serializing_if = "Option::is_none")]
        current_file: Option<String>,
        completed: usize,
        total: usize,
        #[serde(rename = "bytesTransferred", skip_serializing_if = "Option::is_none")]
        bytes_transferred: Option<u64>,
        #[serde(rename = "bytesTotal", skip_serializing_if = "Option::is_none")]
        bytes_total: Option<u64>,
        #[serde(rename = "speedBps", skip_serializing_if = "Option::is_none")]
        speed_bps: Option<u64>,
        #[serde(rename = "etaSeconds", skip_serializing_if = "Option::is_none")]
        eta_seconds: Option<u64>,
        #[serde(rename = "elapsedSeconds", skip_serializing_if = "Option::is_none")]
        elapsed_seconds: Option<u64>,
        #[serde(rename = "currentFileBytes", skip_serializing_if = "Option::is_none")]
        current_file_bytes: Option<u64>,
        #[serde(rename = "currentFileTotal", skip_serializing_if = "Option::is_none")]
        current_file_total: Option<u64>,
        #[serde(rename = "currentFilePercent", skip_serializing_if = "Option::is_none")]
        current_file_percent: Option<u8>,
        message: String,
        #[serde(rename = "logEntry", skip_serializing_if = "Option::is_none")]
        log_entry: Option<JobLogEntry>,
    },
    JobFinished {
        #[serde(rename = "jobId")]
        job_id: String,
        kind: String,
        #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
        album_id: Option<String>,
        status: String,
        message: String,
        #[serde(rename = "transferredCount", skip_serializing_if = "Option::is_none")]
        transferred_count: Option<usize>,
        #[serde(rename = "bytesTransferred", skip_serializing_if = "Option::is_none")]
        bytes_transferred: Option<u64>,
        #[serde(rename = "durationMs", skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        #[serde(rename = "averageSpeedBps", skip_serializing_if = "Option::is_none")]
        average_speed_bps: Option<u64>,
    },
    JobSnapshot {
        jobs: Vec<ActiveJobSnapshot>,
    },
    EditedPreviewReady {
        #[serde(rename = "albumId")]
        album_id: String,
        #[serde(rename = "photoId")]
        photo_id: String,
    },
}

pub struct EventHub {
    tx: broadcast::Sender<ServerEvent>,
    cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
    active_jobs: Mutex<HashMap<String, ActiveJobSnapshot>>,
}

impl EventHub {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            tx,
            cancellations: Mutex::new(HashMap::new()),
            active_jobs: Mutex::new(HashMap::new()),
        }
    }

    pub fn publish(&self, event: ServerEvent) {
        match &event {
            ServerEvent::JobProgress {
                job_id,
                kind,
                album_id,
                status,
                phase,
                indeterminate,
                percent,
                current_file,
                completed,
                total,
                bytes_transferred,
                bytes_total,
                speed_bps,
                eta_seconds,
                elapsed_seconds,
                current_file_bytes,
                current_file_total,
                current_file_percent,
                message,
                log_entry,
            } => {
                if let Ok(mut map) = self.active_jobs.lock() {
                    let entry = map
                        .entry(job_id.clone())
                        .or_insert_with(|| ActiveJobSnapshot {
                            job_id: job_id.clone(),
                            kind: kind.clone(),
                            album_id: album_id.clone(),
                            status: status.clone(),
                            phase: phase.clone(),
                            indeterminate: *indeterminate,
                            percent: *percent,
                            current_file: current_file.clone(),
                            completed: *completed,
                            total: *total,
                            bytes_transferred: *bytes_transferred,
                            bytes_total: *bytes_total,
                            speed_bps: *speed_bps,
                            eta_seconds: *eta_seconds,
                            elapsed_seconds: *elapsed_seconds,
                            current_file_bytes: *current_file_bytes,
                            current_file_total: *current_file_total,
                            current_file_percent: *current_file_percent,
                            message: message.clone(),
                            logs: Vec::new(),
                        });
                    entry.kind = kind.clone();
                    entry.album_id = album_id.clone();
                    entry.status = status.clone();
                    entry.phase = phase.clone();
                    entry.indeterminate = *indeterminate;
                    entry.percent = *percent;
                    entry.current_file = current_file.clone();
                    entry.completed = *completed;
                    entry.total = *total;
                    entry.bytes_transferred = *bytes_transferred;
                    entry.bytes_total = *bytes_total;
                    entry.speed_bps = *speed_bps;
                    entry.eta_seconds = *eta_seconds;
                    entry.elapsed_seconds = *elapsed_seconds;
                    entry.current_file_bytes = *current_file_bytes;
                    entry.current_file_total = *current_file_total;
                    entry.current_file_percent = *current_file_percent;
                    entry.message = message.clone();
                    if let Some(log) = log_entry {
                        entry.logs.push(log.clone());
                        if entry.logs.len() > MAX_JOB_LOGS {
                            let overflow = entry.logs.len() - MAX_JOB_LOGS;
                            entry.logs.drain(0..overflow);
                        }
                    }
                }
            }
            ServerEvent::JobFinished { job_id, .. } => {
                if let Ok(mut map) = self.active_jobs.lock() {
                    map.remove(job_id);
                }
            }
            _ => {}
        }
        let _ = self.tx.send(event);
    }

    pub fn active_job_snapshots(&self) -> Vec<ActiveJobSnapshot> {
        self.active_jobs
            .lock()
            .map(|map| map.values().cloned().collect())
            .unwrap_or_default()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ServerEvent> {
        self.tx.subscribe()
    }

    pub fn register_job(&self, job_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut map) = self.cancellations.lock() {
            map.insert(job_id.to_string(), Arc::clone(&flag));
        }
        flag
    }

    pub fn cancel_job(&self, job_id: &str) -> bool {
        if let Ok(map) = self.cancellations.lock() {
            if let Some(flag) = map.get(job_id) {
                flag.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    pub fn unregister_job(&self, job_id: &str) {
        if let Ok(mut map) = self.cancellations.lock() {
            map.remove(job_id);
        }
    }
}

pub fn global_event_hub() -> &'static EventHub {
    static HUB: OnceLock<EventHub> = OnceLock::new();
    HUB.get_or_init(EventHub::new)
}

pub fn emit_library_changed(reason: impl Into<String>, album_id: Option<String>) {
    global_event_hub().publish(ServerEvent::LibraryChanged {
        reason: reason.into(),
        album_id,
    });
}
