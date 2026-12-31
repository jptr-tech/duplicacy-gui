//! Persistent history of completed jobs for the Home page.

use serde::{Deserialize, Serialize};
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
