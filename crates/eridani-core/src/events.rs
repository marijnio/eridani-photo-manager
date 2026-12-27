use crate::models::IngestDevice;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::broadcast;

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
        percent: u8,
        #[serde(rename = "currentFile", skip_serializing_if = "Option::is_none")]
        current_file: Option<String>,
        completed: usize,
        total: usize,
        message: String,
    },
    JobFinished {
        #[serde(rename = "jobId")]
        job_id: String,
        kind: String,
        #[serde(rename = "albumId", skip_serializing_if = "Option::is_none")]
        album_id: Option<String>,
        status: String,
        message: String,
    },
}

pub struct EventHub {
    tx: broadcast::Sender<ServerEvent>,
    cancellations: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl EventHub {
    fn new() -> Self {
        let (tx, _) = broadcast::channel(256);
        Self {
            tx,
            cancellations: Mutex::new(HashMap::new()),
        }
    }

    pub fn publish(&self, event: ServerEvent) {
        let _ = self.tx.send(event);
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
