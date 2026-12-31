//! Restore panel state.

use crate::cli::{Snapshot, SnapshotFile};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub enum LoadState<T> {
    #[default]
    Idle,
    Loading,
    Loaded(T),
    Error(String),
}

#[derive(Clone, Debug)]
pub struct RestoreState {
    /// Store whose backups are being browsed.
    pub store_id: Option<String>,
    /// Backup IDs (snapshot IDs) that exist in the selected store.
    pub snapshot_ids: LoadState<Vec<String>>,
    /// Backup ID chosen from the store.
    pub snapshot_id: Option<String>,
    /// Revisions for the selected backup ID.
    pub snapshots: LoadState<Vec<Snapshot>>,
    pub selected_revision: Option<u32>,
    pub files: LoadState<Vec<SnapshotFile>>,
    pub filter: String,
    pub selected_files: BTreeSet<String>,
    pub destination: String,
    pub overwrite: bool,
    pub delete_extras: bool,
    pub ignore_owner: bool,
    pub threads: String,
    pub error: Option<String>,
}

impl Default for RestoreState {
    fn default() -> Self {
        Self {
            store_id: None,
            snapshot_ids: LoadState::Idle,
            snapshot_id: None,
            snapshots: LoadState::Idle,
            selected_revision: None,
            files: LoadState::Idle,
            filter: String::new(),
            selected_files: BTreeSet::new(),
            destination: String::new(),
            overwrite: false,
            delete_extras: false,
            ignore_owner: true,
            threads: String::new(),
            error: None,
        }
    }
}

impl RestoreState {
    pub fn reset_for_store(&mut self, store_id: Option<String>) {
        self.store_id = store_id;
        self.snapshot_ids = LoadState::Idle;
        self.reset_for_snapshot(None, String::new());
    }

    pub fn reset_for_snapshot(&mut self, snapshot_id: Option<String>, destination: String) {
        self.snapshot_id = snapshot_id;
        self.snapshots = LoadState::Idle;
        self.selected_revision = None;
        self.files = LoadState::Idle;
        self.filter.clear();
        self.selected_files.clear();
        self.destination = destination;
        self.error = None;
    }

    pub fn visible_files(&self) -> Vec<&SnapshotFile> {
        let filter = self.filter.trim().to_lowercase();
        match &self.files {
            LoadState::Loaded(files) => files
                .iter()
                .filter(|file| filter.is_empty() || file.path.to_lowercase().contains(&filter))
                .collect(),
            _ => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum RestoreMessage {
    SelectStore(String),
    SelectStoreIndex(usize),
    RefreshStoreBackups,
    SelectSnapshotId(String),
    SelectSnapshotIdIndex(usize),
    RefreshSnapshots,
    SelectRevision(u32),
    SelectRevisionIndex(usize),
    SetFilter(String),
    ToggleFile(String),
    SelectAllVisible,
    ClearFiles,
    SetDestination(String),
    BrowseDestination,
    SetOverwrite(bool),
    SetDelete(bool),
    SetIgnoreOwner(bool),
    SetThreads(String),
    StartRestore,
    StoreBackupsLoaded {
        store_id: String,
        result: Result<Vec<String>, String>,
    },
    SnapshotsLoaded {
        store_id: String,
        snapshot_id: String,
        result: Result<Vec<Snapshot>, String>,
    },
    FilesLoaded {
        store_id: String,
        snapshot_id: String,
        revision: u32,
        result: Result<Vec<SnapshotFile>, String>,
    },
}
