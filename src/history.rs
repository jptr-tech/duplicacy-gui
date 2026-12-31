//! Persistent history of completed jobs for the Home page.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

const MAX_RECORDS: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Success,
    Failed,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RunRecord {
    pub finished_at: i64,
    pub title: String,
    pub kind: String,
    pub status: RunStatus,
    pub detail: String,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub store_id: Option<String>,
}

pub fn history_path() -> PathBuf {
    crate::cli::app_data_dir().join("history.json")
}

pub fn load_history() -> Vec<RunRecord> {
    let path = history_path();
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut runs: Vec<RunRecord> = serde_json::from_str(&text).unwrap_or_default();
    runs.sort_by_key(|run| run.finished_at);
    if runs.len() > MAX_RECORDS {
        let excess = runs.len() - MAX_RECORDS;
        runs.drain(0..excess);
    }
    runs
}

pub fn save_history(runs: &[RunRecord]) -> Result<(), String> {
    let path = history_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(runs).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)
        .map_err(|error| format!("Could not write {}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, &path)
        .map_err(|error| format!("Could not replace {}: {error}", path.display()))
}

pub fn push_run(runs: &mut Vec<RunRecord>, record: RunRecord) {
    runs.push(record);
    if runs.len() > MAX_RECORDS {
        let excess = runs.len() - MAX_RECORDS;
        runs.drain(0..excess);
    }
}

fn quoted_names(title: &str) -> Vec<&str> {
    let mut names = Vec::new();
    let mut rest = title;
    while let Some(start) = rest.find('“') {
        rest = &rest[start + '“'.len_utf8()..];
        let Some(end) = rest.find('”') else {
            break;
        };
        names.push(&rest[..end]);
        rest = &rest[end + '”'.len_utf8()..];
    }
    names
}

fn is_orphan(
    run: &RunRecord,
    task_ids: &BTreeSet<String>,
    task_labels: &BTreeSet<String>,
    store_ids: &BTreeSet<String>,
    store_labels: &BTreeSet<String>,
) -> bool {
    if let Some(task_id) = &run.task_id {
        return !task_ids.contains(task_id);
    }
    if let Some(store_id) = &run.store_id {
        return !store_ids.contains(store_id);
    }
    // Legacy records written before task_id/store_id were stored: match the
    // quoted names in the title against current tasks and stores.
    let names = quoted_names(&run.title);
    if names.is_empty() {
        return false;
    }
    !names
        .iter()
        .any(|name| task_labels.contains(*name) || store_labels.contains(*name))
}

/// Remove records belonging to deleted tasks or stores. Returns true if any
/// records were removed.
pub fn prune_orphans(
    runs: &mut Vec<RunRecord>,
    task_ids: &BTreeSet<String>,
    task_labels: &BTreeSet<String>,
    store_ids: &BTreeSet<String>,
    store_labels: &BTreeSet<String>,
) -> bool {
    let before = runs.len();
    runs.retain(|run| {
        !is_orphan(
            run,
            task_ids,
            task_labels,
            store_ids,
            store_labels,
        )
    });
    runs.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(finished_at: i64) -> RunRecord {
        RunRecord {
            finished_at,
            title: format!("Run {finished_at}"),
            kind: "Backup".to_string(),
            status: RunStatus::Success,
            detail: "Completed".to_string(),
            task_id: None,
            store_id: None,
        }
    }

    #[test]
    fn prunes_records_for_deleted_tasks_and_legacy_titles() {
        let mut runs = vec![
            RunRecord {
                finished_at: 1,
                title: "Back up “testTOO”".into(),
                kind: "Backup".into(),
                status: RunStatus::Failed,
                detail: "No files".into(),
                task_id: None,
                store_id: None,
            },
            RunRecord {
                finished_at: 2,
                title: "Back up “home”".into(),
                kind: "Backup".into(),
                status: RunStatus::Success,
                detail: "Done".into(),
                task_id: None,
                store_id: None,
            },
            RunRecord {
                finished_at: 3,
                title: "Remove backup target “old” from “T630”".into(),
                kind: "Delete".into(),
                status: RunStatus::Success,
                detail: "Done".into(),
                task_id: None,
                store_id: None,
            },
            RunRecord {
                finished_at: 4,
                title: "Back up “deleted”".into(),
                kind: "Backup".into(),
                status: RunStatus::Failed,
                detail: "Failed".into(),
                task_id: Some("missing-task".into()),
                store_id: None,
            },
        ];
        let task_ids = BTreeSet::from(["home-id".to_string()]);
        let task_labels = BTreeSet::from(["home".to_string(), "1040g11-home".to_string()]);
        let store_ids = BTreeSet::from(["store-id".to_string()]);
        let store_labels = BTreeSet::from(["T630".to_string(), "t630".to_string()]);
        assert!(prune_orphans(
            &mut runs,
            &task_ids,
            &task_labels,
            &store_ids,
            &store_labels
        ));
        assert_eq!(runs.len(), 2);
        assert!(runs.iter().any(|run| run.title == "Back up “home”"));
        assert!(runs.iter().any(|run| run.title.contains("T630")));
    }

    #[test]
    fn history_keeps_most_recent_records() {
        let mut runs = Vec::new();
        for index in 0..(MAX_RECORDS + 5) {
            push_run(&mut runs, record(index as i64));
        }
        assert_eq!(runs.len(), MAX_RECORDS);
        assert_eq!(runs.first().unwrap().finished_at, 5);
        assert_eq!(
            runs.last().unwrap().finished_at,
            (MAX_RECORDS + 4) as i64
        );
    }
}
