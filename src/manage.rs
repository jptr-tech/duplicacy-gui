//! Store management dialog state.

use crate::cli::Snapshot;
use crate::restore::LoadState;

#[derive(Clone, Debug)]
pub struct StoreManageState {
    pub store_id: Option<String>,
    pub backups: LoadState<Vec<String>>,
    pub selected_backup: Option<String>,
    pub snapshots: LoadState<Vec<Snapshot>>,
    pub keep: String,
    pub error: Option<String>,
}

impl Default for StoreManageState {
    fn default() -> Self {
        Self {
            store_id: None,
            backups: LoadState::Idle,
            selected_backup: None,
            snapshots: LoadState::Idle,
            keep: "30:365, 7:30, 1:1".to_string(),
            error: None,
        }
    }
}

impl StoreManageState {
    pub fn reset_for_store(&mut self, store_id: Option<String>) {
        self.store_id = store_id;
        self.backups = LoadState::Idle;
        self.selected_backup = None;
        self.snapshots = LoadState::Idle;
        self.error = None;
    }

    pub fn reset_backup(&mut self, snapshot_id: Option<String>) {
        self.selected_backup = snapshot_id;
        self.snapshots = LoadState::Idle;
        self.error = None;
    }
}

#[derive(Clone, Debug)]
pub enum ManageMessage {
    Open(String),
    RefreshBackups,
    SelectBackup(String),
    SelectBackupIndex(usize),
    SetKeep(String),
    Prune,
    Delete,
    BackupsLoaded {
        store_id: String,
        result: Result<Vec<String>, String>,
    },
    SnapshotsLoaded {
        store_id: String,
        snapshot_id: String,
        result: Result<Vec<Snapshot>, String>,
    },
}
