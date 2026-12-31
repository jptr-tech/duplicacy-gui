//! Storage usage data parsed from `duplicacy check -tabular`.

use crate::config::Store;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

const USAGE_CACHE_SCHEMA: u32 = 1;
pub const REFRESH_INTERVAL_SECS: i64 = 24 * 60 * 60;

/// Whether cached usage should be refreshed automatically.
pub fn cache_is_stale(cached_at: Option<i64>, now: i64) -> bool {
    cached_at.is_none_or(|timestamp| now.saturating_sub(timestamp) >= REFRESH_INTERVAL_SECS)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionUsage {
    pub revision: u32,
    pub file_count: usize,
    pub file_bytes: u64,
    pub chunk_count: usize,
    pub chunk_bytes: u64,
    pub unique_chunk_count: usize,
    pub unique_chunk_bytes: u64,
    pub new_chunk_count: usize,
    pub new_chunk_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupUsage {
    pub snapshot_id: String,
    pub revisions: Vec<RevisionUsage>,
    pub total_chunks: usize,
    pub total_chunk_bytes: u64,
    pub unique_chunks: usize,
    pub unique_chunk_bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreUsage {
    pub snapshot_count: usize,
    pub revision_count: usize,
    pub total_chunk_bytes: u64,
    pub total_chunks: usize,
    pub backups: Vec<BackupUsage>,
}

impl StoreUsage {
    pub fn backup(&self, snapshot_id: &str) -> Option<&BackupUsage> {
        self.backups
            .iter()
            .find(|backup| backup.snapshot_id == snapshot_id)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedUsage {
    pub schema: u32,
    pub store_id: String,
    pub storage_name: String,
    pub url: String,
    pub cached_at: i64,
    pub usage: StoreUsage,
}

fn cache_dir() -> PathBuf {
    crate::cli::app_data_dir().join("cache").join("usage")
}

fn cache_file_path(store_id: &str) -> PathBuf {
    let safe: String = store_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let safe = if safe.is_empty() {
        "store".to_string()
    } else {
        safe
    };
    cache_dir().join(format!("{safe}.json"))
}

/// Load cached usage for a store if it matches the store's current storage
/// URL and storage name.
pub fn load_cached_usage(store: &Store) -> Option<CachedUsage> {
    let path = cache_file_path(&store.id);
    let text = std::fs::read_to_string(path).ok()?;
    let cached: CachedUsage = serde_json::from_str(&text).ok()?;
    if cached.schema != USAGE_CACHE_SCHEMA
        || cached.store_id != store.id
        || cached.storage_name != store.storage_name
        || cached.url != store.url
    {
        return None;
    }
    Some(cached)
}

/// Persist usage for a store next to the app's other data.
pub fn save_cached_usage(store: &Store, usage: &StoreUsage) -> Result<i64, String> {
    let cached_at = crate::cli::now_epoch();
    let cached = CachedUsage {
        schema: USAGE_CACHE_SCHEMA,
        store_id: store.id.clone(),
        storage_name: store.storage_name.clone(),
        url: store.url.clone(),
        cached_at,
        usage: usage.clone(),
    };
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    let path = cache_file_path(&store.id);
    let json = serde_json::to_string_pretty(&cached).map_err(|error| error.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)
        .map_err(|error| format!("Could not write {}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, &path)
        .map_err(|error| format!("Could not replace {}: {error}", path.display()))?;
    Ok(cached_at)
}

pub fn remove_cached_usage(store_id: &str) {
    let _ = std::fs::remove_file(cache_file_path(store_id));
}

/// Parse a size formatted by Duplicacy, such as `3,431K`, `1.25M`, or `0`.
pub fn parse_pretty_size(value: &str) -> Option<u64> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let token = value.split_whitespace().next()?;
    let cleaned: String = token.chars().filter(|c| *c != ',' && *c != '_').collect();
    if cleaned.is_empty() {
        return None;
    }
    let split = cleaned
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(cleaned.len());
    let (number, suffix) = cleaned.split_at(split);
    let number: f64 = number.parse().ok()?;
    let multiplier = match suffix.trim().to_ascii_lowercase().as_str() {
        "" | "b" | "byte" | "bytes" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" | "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((number * multiplier).round() as u64)
}

fn parse_count(value: &str) -> Option<usize> {
    value
        .trim()
        .replace(',', "")
        .parse::<usize>()
        .ok()
}

fn parse_total_line(line: &str, usage: &mut StoreUsage) -> bool {
    let Some(rest) = line.trim().strip_prefix("Total chunk size is ") else {
        return false;
    };
    let Some((size, chunks)) = rest.split_once(" in ") else {
        return false;
    };
    if let Some(bytes) = parse_pretty_size(size) {
        usage.total_chunk_bytes = bytes;
    }
    if let Some(count) = chunks
        .split_whitespace()
        .next()
        .and_then(parse_count)
    {
        usage.total_chunks = count;
    }
    true
}

fn parse_snapshot_line(line: &str, usage: &mut StoreUsage) -> bool {
    let trimmed = line.trim();
    let Some(rest) = trimmed.strip_prefix("Storage set to ") else {
        if let Some(rest) = trimmed.strip_suffix(" revisions") {
            if let Some((snapshots, revisions)) = rest.split_once(" snapshots and ") {
                if let (Some(snapshot_count), Some(revision_count)) =
                    (parse_count(snapshots), parse_count(revisions))
                {
                    usage.snapshot_count = snapshot_count;
                    usage.revision_count = revision_count;
                    return true;
                }
            }
        }
        return false;
    };
    let _ = rest;
    false
}

fn parse_table_row(line: &str) -> Option<(String, Option<u32>, usize, u64, usize, u64, usize, u64, usize, u64)> {
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() < 11 {
        return None;
    }
    let snapshot_id = parts[0].trim();
    let revision_token = parts[1].trim();
    if snapshot_id.is_empty() || revision_token == "rev" || snapshot_id == "snap" {
        return None;
    }
    let revision = if revision_token == "all" {
        None
    } else {
        Some(revision_token.parse::<u32>().ok()?)
    };
    let file_count = parse_count(parts[3].trim()).unwrap_or(0);
    let file_bytes = parse_pretty_size(parts[4].trim()).unwrap_or(0);
    let chunk_count = parse_count(parts[5].trim()).unwrap_or(0);
    let chunk_bytes = parse_pretty_size(parts[6].trim()).unwrap_or(0);
    let unique_chunk_count = parse_count(parts[7].trim()).unwrap_or(0);
    let unique_chunk_bytes = parse_pretty_size(parts[8].trim()).unwrap_or(0);
    let new_chunk_count = parse_count(parts[9].trim()).unwrap_or(0);
    let new_chunk_bytes = parse_pretty_size(parts[10].trim()).unwrap_or(0);
    Some((
        snapshot_id.to_string(),
        revision,
        file_count,
        file_bytes,
        chunk_count,
        chunk_bytes,
        unique_chunk_count,
        unique_chunk_bytes,
        new_chunk_count,
        new_chunk_bytes,
    ))
}

/// Parse the output of `duplicacy check -tabular -storage <name>`.
pub fn parse_store_usage(lines: &[String]) -> StoreUsage {
    let mut usage = StoreUsage::default();
    let mut backups: BTreeMap<String, BackupUsage> = BTreeMap::new();

    for line in lines {
        if parse_total_line(line, &mut usage) || parse_snapshot_line(line, &mut usage) {
            continue;
        }
        let Some((
            snapshot_id,
            revision,
            file_count,
            file_bytes,
            chunk_count,
            chunk_bytes,
            unique_chunk_count,
            unique_chunk_bytes,
            new_chunk_count,
            new_chunk_bytes,
        )) = parse_table_row(line)
        else {
            continue;
        };
        let backup = backups
            .entry(snapshot_id.clone())
            .or_insert_with(|| BackupUsage {
                snapshot_id,
                ..Default::default()
            });
        match revision {
            Some(revision) => backup.revisions.push(RevisionUsage {
                revision,
                file_count,
                file_bytes,
                chunk_count,
                chunk_bytes,
                unique_chunk_count,
                unique_chunk_bytes,
                new_chunk_count,
                new_chunk_bytes,
            }),
            None => {
                backup.total_chunks = chunk_count;
                backup.total_chunk_bytes = chunk_bytes;
                backup.unique_chunks = unique_chunk_count;
                backup.unique_chunk_bytes = unique_chunk_bytes;
            }
        }
    }

    let mut backups: Vec<BackupUsage> = backups
        .into_values()
        .filter(|backup| !backup.revisions.is_empty() || backup.unique_chunk_bytes > 0 || backup.unique_chunks > 0)
        .map(|mut backup| {
            backup.revisions.sort_by_key(|revision| revision.revision);
            if backup.total_chunks == 0 && backup.total_chunk_bytes == 0 {
                backup.total_chunks = backup
                    .revisions
                    .iter()
                    .map(|revision| revision.chunk_count)
                    .max()
                    .unwrap_or(0);
                backup.total_chunk_bytes = backup
                    .revisions
                    .iter()
                    .map(|revision| revision.chunk_bytes)
                    .max()
                    .unwrap_or(0);
            }
            if backup.unique_chunks == 0 && backup.unique_chunk_bytes == 0 {
                backup.unique_chunks = backup
                    .revisions
                    .iter()
                    .map(|revision| revision.chunk_count)
                    .max()
                    .unwrap_or(0);
                backup.unique_chunk_bytes = backup
                    .revisions
                    .iter()
                    .map(|revision| revision.chunk_bytes)
                    .max()
                    .unwrap_or(0);
            }
            backup
        })
        .collect();
    backups.sort_by(|a, b| {
        b.unique_chunk_bytes
            .cmp(&a.unique_chunk_bytes)
            .then_with(|| a.snapshot_id.cmp(&b.snapshot_id))
    });
    usage.snapshot_count = backups.len();
    usage.revision_count = backups
        .iter()
        .map(|backup| backup.revisions.len())
        .sum();
    usage.backups = backups;
    usage
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn cache_staleness_is_twenty_four_hours() {
        let now = 1_000_000;
        assert!(cache_is_stale(None, now));
        assert!(!cache_is_stale(Some(now - 23 * 60 * 60), now));
        assert!(cache_is_stale(Some(now - 24 * 60 * 60), now));
        assert!(cache_is_stale(Some(now - 25 * 60 * 60), now));
        assert!(!cache_is_stale(Some(now + 60), now));
    }

    #[test]
    fn parses_pretty_sizes() {
        assert_eq!(parse_pretty_size("0"), Some(0));
        assert_eq!(parse_pretty_size("351"), Some(351));
        assert_eq!(parse_pretty_size("393K"), Some(393 * 1024));
        assert_eq!(parse_pretty_size("3,431K"), Some(3431 * 1024));
        assert_eq!(parse_pretty_size("1.5M"), Some(1_572_864));
        assert_eq!(parse_pretty_size("292K bytes"), Some(292 * 1024));
    }

    #[test]
    fn parses_tabular_check_output() {
        let output = r#"Storage set to /tmp/store
Listing all chunks
2 snapshots and 3 revisions
Total chunk size is 393K in 12 chunks
All chunks referenced by snapshot snap-a at revision 1 exist

   snap | rev |                          | files |  bytes | chunks |  bytes | uniq |  bytes | new |  bytes |
 snap-a |   1 | @ 2026-12-31 00:06 -hash |     2 |  292K |      4 |  294K |    3 |   351 |   4 |  294K |
 snap-a |   2 | @ 2026-12-31 00:06       |     3 |  292K |      5 |  294K |    4 |   533 |   4 |   533 |
 snap-a | all |                          |       |        |      8 |  294K |    8 |  294K |     |        |

   snap | rev |                          | files |  bytes | chunks |  bytes | uniq |  bytes | new |  bytes |
 snap-b |   1 | @ 2026-12-31 00:06 -hash |     1 |   97K |      4 |   98K |    4 |   98K |   4 |   98K |
 snap-b | all |                          |       |        |      4 |   98K |    4 |   98K |     |        |"#;
        let usage = parse_store_usage(&lines(output));
        assert_eq!(usage.snapshot_count, 2);
        assert_eq!(usage.revision_count, 3);
        assert_eq!(usage.total_chunks, 12);
        assert_eq!(usage.total_chunk_bytes, 393 * 1024);
        assert_eq!(usage.backups.len(), 2);
        let snap_a = usage.backup("snap-a").unwrap();
        assert_eq!(snap_a.revisions.len(), 2);
        assert_eq!(snap_a.revisions[0].revision, 1);
        assert_eq!(snap_a.revisions[0].new_chunk_bytes, 294 * 1024);
        assert_eq!(snap_a.revisions[1].new_chunk_bytes, 533);
        assert_eq!(snap_a.unique_chunks, 8);
        assert_eq!(snap_a.unique_chunk_bytes, 294 * 1024);
        assert_eq!(snap_a.total_chunk_bytes, 294 * 1024);
    }

    #[test]
    fn cached_usage_round_trips() {
        let usage = parse_store_usage(&lines(
            "1 snapshots and 1 revisions\nTotal chunk size is 393K in 12 chunks\n snap-a | 1 | @ 2026-12-31 00:06 | 2 | 292K | 4 | 294K | 3 | 351 | 4 | 294K |\n snap-a | all | | | | 8 | 294K | 8 | 294K | | |",
        ));
        let cached = CachedUsage {
            schema: USAGE_CACHE_SCHEMA,
            store_id: "store-1".into(),
            storage_name: "default".into(),
            url: "/tmp/store".into(),
            cached_at: 123,
            usage: usage.clone(),
        };
        let json = serde_json::to_string(&cached).unwrap();
        let parsed: CachedUsage = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.usage, usage);
        assert_eq!(parsed.cached_at, 123);
    }

    #[test]
    fn parses_empty_store() {
        let usage = parse_store_usage(&lines(
            "Storage set to /tmp/store\nListing all chunks\n0 snapshots and 0 revisions\nTotal chunk size is 0 in 0 chunks\n",
        ));
        assert_eq!(usage.snapshot_count, 0);
        assert_eq!(usage.total_chunks, 0);
        assert_eq!(usage.total_chunk_bytes, 0);
        assert!(usage.backups.is_empty());
    }
}
