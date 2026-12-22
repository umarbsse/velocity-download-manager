//! Where the engine saves state. Implemented by `vdm-store` (SQLite) and by
//! [`MemPersist`] for tests.

use std::sync::Mutex;

use crate::types::DownloadState;

pub trait Persist: Send + Sync {
    /// Durably save the full state (metadata + segment table) in one transaction.
    /// Called only after the part file has been flushed (see crash-safety contract).
    fn save(&self, state: &DownloadState) -> Result<(), String>;
}

/// In-memory persistence that keeps every saved snapshot.
#[derive(Default)]
pub struct MemPersist {
    pub saves: Mutex<Vec<DownloadState>>,
}

impl MemPersist {
    pub fn last(&self) -> Option<DownloadState> {
        self.saves.lock().ok()?.last().cloned()
    }
    pub fn count(&self) -> usize {
        self.saves.lock().map(|v| v.len()).unwrap_or(0)
    }
}

impl Persist for MemPersist {
    fn save(&self, state: &DownloadState) -> Result<(), String> {
        self.saves
            .lock()
            .map_err(|e| e.to_string())?
            .push(state.clone());
        Ok(())
    }
}
