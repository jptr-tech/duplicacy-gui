//! Restore panel state and snapshot file tree.

use crate::cli::{Snapshot, SnapshotFile};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Default)]
pub enum LoadState<T> {
    #[default]
    Idle,
    Loading,
    Loaded(T),
    Error(String),
}

#[derive(Clone, Debug)]
pub struct RestoreNode {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub file_count: usize,
    pub children: Vec<RestoreNode>,
}

#[derive(Clone, Debug, Default)]
pub struct RestoreTree {
    pub roots: Vec<RestoreNode>,
    pub total_files: usize,
    pub total_size: u64,
}

struct BuildNode {
    name: String,
    path: String,
    is_dir: bool,
    size: u64,
    file_count: usize,
    children: BTreeMap<String, BuildNode>,
}

impl BuildNode {
    fn convert(self) -> RestoreNode {
        let mut children: Vec<RestoreNode> =
            self.children.into_values().map(BuildNode::convert).collect();
        children.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        RestoreNode {
            name: self.name,
            path: self.path,
            is_dir: self.is_dir,
            size: self.size,
            file_count: self.file_count,
            children,
        }
    }
}

impl RestoreTree {
    pub fn from_files(files: &[SnapshotFile]) -> Self {
        let mut root = BuildNode {
            name: String::new(),
            path: String::new(),
            is_dir: true,
            size: 0,
            file_count: 0,
            children: BTreeMap::new(),
        };

        for file in files {
            let segments: Vec<&str> = file
                .path
                .split('/')
                .filter(|segment| !segment.is_empty())
                .collect();
            if segments.is_empty() {
                continue;
            }
            let mut node = &mut root;
            let mut path = String::new();
            for (index, segment) in segments.iter().enumerate() {
                let is_leaf = index + 1 == segments.len();
                if !path.is_empty() {
                    path.push('/');
                }
                path.push_str(segment);
                node = node
                    .children
                    .entry((*segment).to_string())
                    .or_insert_with(|| BuildNode {
                        name: (*segment).to_string(),
                        path: path.clone(),
                        is_dir: !is_leaf,
                        size: 0,
                        file_count: 0,
                        children: BTreeMap::new(),
                    });
                node.size = node.size.saturating_add(file.size);
                node.file_count += 1;
            }
        }

        let mut roots: Vec<RestoreNode> = root
            .children
            .into_values()
            .map(BuildNode::convert)
            .collect();
        roots.sort_by(|a, b| {
            b.is_dir
                .cmp(&a.is_dir)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let total_files = roots.iter().map(|node| node.file_count).sum();
        let total_size = roots.iter().map(|node| node.size).sum();
        Self {
            roots,
            total_files,
            total_size,
        }
    }

    /// File paths matching a filter (all files when the filter is empty).
    pub fn matching_files(&self, filter: &str) -> Vec<(&str, u64)> {
        let needle = filter.trim().to_lowercase();
        let mut out = Vec::new();
        fn walk<'a>(
            nodes: &'a [RestoreNode],
            needle: &str,
            out: &mut Vec<(&'a str, u64)>,
        ) {
            for node in nodes {
                if node.is_dir {
                    walk(&node.children, needle, out);
                } else if needle.is_empty() || node.path.to_lowercase().contains(needle) {
                    out.push((node.path.as_str(), node.size));
                }
            }
        }
        walk(&self.roots, &needle, &mut out);
        out
    }

    fn node_all_selected(node: &RestoreNode, selected: &BTreeSet<String>) -> bool {
        if selected.contains(&node.path) {
            return true;
        }
        if node.is_dir {
            !node.children.is_empty()
                && node
                    .children
                    .iter()
                    .all(|child| Self::node_all_selected(child, selected))
        } else {
            false
        }
    }

    fn collect_patterns(node: &RestoreNode, selected: &BTreeSet<String>, out: &mut Vec<String>) {
        if selected.contains(&node.path) {
            if node.is_dir {
                out.push(format!("{}/*", node.path));
            } else {
                out.push(node.path.clone());
            }
            return;
        }
        if !node.is_dir {
            return;
        }
        if !node.children.is_empty()
            && node
                .children
                .iter()
                .all(|child| Self::node_all_selected(child, selected))
        {
            out.push(format!("{}/*", node.path));
            return;
        }
        for child in &node.children {
            Self::collect_patterns(child, selected, out);
        }
    }

    /// Convert selected tree entries into Duplicacy restore patterns. An empty
    /// result means "restore everything".
    pub fn patterns_for(&self, selected: &BTreeSet<String>) -> Vec<String> {
        if selected.is_empty() {
            return Vec::new();
        }
        if !self.roots.is_empty()
            && self
                .roots
                .iter()
                .all(|node| Self::node_all_selected(node, selected))
        {
            return Vec::new();
        }
        let mut patterns = Vec::new();
        for node in &self.roots {
            Self::collect_patterns(node, selected, &mut patterns);
        }
        patterns
    }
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
    pub tree: LoadState<RestoreTree>,
    pub expanded_dirs: BTreeSet<String>,
    /// Selected file or folder paths in the snapshot tree.
    pub selected_entries: BTreeSet<String>,
    pub filter: String,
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
            tree: LoadState::Idle,
            expanded_dirs: BTreeSet::new(),
            selected_entries: BTreeSet::new(),
            filter: String::new(),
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
        self.tree = LoadState::Idle;
        self.expanded_dirs.clear();
        self.selected_entries.clear();
        self.filter.clear();
        self.destination = destination;
        self.error = None;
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
    ToggleDir(String),
    ToggleEntry(String),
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
        result: Result<RestoreTree, String>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u64) -> SnapshotFile {
        SnapshotFile {
            size,
            modified: String::new(),
            path: path.to_string(),
        }
    }

    #[test]
    fn builds_tree_and_compresses_directory_patterns() {
        let tree = RestoreTree::from_files(&[
            file("a.txt", 1),
            file("sub/b.txt", 2),
            file("sub/deep/c.txt", 3),
            file("other/d.txt", 4),
        ]);
        assert_eq!(tree.total_files, 4);
        assert_eq!(tree.total_size, 10);
        let sub = tree.roots.iter().find(|n| n.name == "sub").unwrap();
        assert!(sub.is_dir);
        assert_eq!(sub.file_count, 2);
        assert_eq!(sub.size, 5);

        let mut selected = BTreeSet::new();
        selected.insert("sub".to_string());
        assert_eq!(tree.patterns_for(&selected), vec!["sub/*"]);

        selected.clear();
        selected.insert("sub/deep/c.txt".to_string());
        assert_eq!(tree.patterns_for(&selected), vec!["sub/deep/*"]);

        selected.clear();
        selected.insert("sub/b.txt".to_string());
        assert_eq!(tree.patterns_for(&selected), vec!["sub/b.txt"]);

        selected.clear();
        selected.insert("sub".to_string());
        selected.insert("other".to_string());
        selected.insert("a.txt".to_string());
        assert!(tree.patterns_for(&selected).is_empty()); // covers all files -> restore all
    }

    #[test]
    fn filter_matches_paths() {
        let tree = RestoreTree::from_files(&[file("a.txt", 1), file("sub/b.txt", 2)]);
        assert_eq!(tree.matching_files("").len(), 2);
        assert_eq!(tree.matching_files("sub").len(), 1);
        assert_eq!(tree.matching_files("sub")[0].0, "sub/b.txt");
    }
}
