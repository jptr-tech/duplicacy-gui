//! Helpers for Duplicacy's `.duplicacy/filters` include/exclude patterns.
//!
//! The matching rules mirror Duplicacy's own wildcard matcher (`MatchPath` /
//! `matchPattern` in `duplicacy_utils.go`): patterns are anchored, `*` matches
//! any sequence of characters including `/`, `?` matches one character,
//! patterns ending in `/` apply to directories, `-` excludes, `+` includes,
//! the first matching pattern wins, and an include-only list acts as a
//! whitelist. Regex patterns (`i:` / `e:`) are preserved verbatim but not
//! evaluated for the tree preview.

/// Non-empty, non-comment pattern lines from a filters file.
pub fn pattern_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// Wildcard match with `*` (any run, including `/`) and `?` (one byte).
/// Operates directly on bytes without allocating, matching Duplicacy's Go
/// implementation (which works on bytes as well).
pub fn wildcard_match(text: &str, pattern: &str) -> bool {
    let text = text.as_bytes();
    let pattern = pattern.as_bytes();
    let (mut ti, mut pi) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_text = 0usize;

    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            ti += 1;
            pi += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            star_text = ti;
        } else if let Some(star_pi) = star {
            pi = star_pi + 1;
            star_text += 1;
            ti = star_text;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    pi == pattern.len()
}

/// Whether a path (relative to the backup root) is excluded by the patterns.
pub fn is_excluded(path: &str, is_dir: bool, patterns: &[String]) -> bool {
    // No patterns at all means no filtering: everything is included.
    // (Only an include-only list acts as a whitelist, not an empty list.)
    if patterns.is_empty() {
        return false;
    }
    let mut dir_target;
    let target: &str = if is_dir {
        dir_target = String::with_capacity(path.len() + 1);
        dir_target.push_str(path.trim_end_matches('/'));
        dir_target.push('/');
        dir_target.as_str()
    } else {
        path
    };
    let mut all_includes = true;
    for pattern in patterns {
        if let Some(rest) = pattern.strip_prefix('+') {
            if wildcard_match(target, rest) {
                return false;
            }
        } else if let Some(rest) = pattern.strip_prefix('-') {
            all_includes = false;
            if wildcard_match(target, rest) {
                return true;
            }
        } else if pattern.starts_with("i:") {
            // Regex include patterns are not evaluated here.
        } else if pattern.starts_with("e:") {
            all_includes = false;
        } else if pattern.starts_with('@') {
            // Included filter files are opaque here.
        } else if wildcard_match(target, pattern) {
            // Patterns without a prefix are treated as includes by Duplicacy.
            return false;
        }
    }
    all_includes
}

/// The exact exclude pattern for a tree entry.
pub fn exact_exclude(rel_path: &str, is_dir: bool) -> String {
    let clean = rel_path.trim_matches('/');
    if is_dir {
        format!("-{clean}/")
    } else {
        format!("-{clean}")
    }
}

/// The exact include pattern used to override a broader exclude rule.
pub fn exact_include(rel_path: &str, is_dir: bool) -> String {
    let clean = rel_path.trim_matches('/');
    if is_dir {
        format!("+{clean}/")
    } else {
        format!("+{clean}")
    }
}

fn join_lines(lines: &[String]) -> String {
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// Append preset patterns that are not already present.
pub fn append_patterns(text: &str, additions: &[&str]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for addition in additions {
        let target = addition.trim();
        if target.is_empty() || lines.iter().any(|line| line.trim() == target) {
            continue;
        }
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        lines.push(target.to_string());
    }
    join_lines(&lines)
}

/// The exact line for a tree entry, if the filters contain it.
pub fn has_exact_pattern(patterns: &[String], pattern: &str) -> bool {
    patterns.iter().any(|line| line == pattern)
}

fn insert_before_first_pattern(lines: &mut Vec<String>, line: String) {
    let index = lines
        .iter()
        .position(|existing| {
            let trimmed = existing.trim();
            !trimmed.is_empty() && !trimmed.starts_with('#')
        })
        .unwrap_or(lines.len());
    lines.insert(index, line);
}

/// Toggle the exclusion state of a tree entry. Returns the updated filters
/// text and whether the entry is excluded afterwards.
pub fn toggle_tree_entry(text: &str, rel_path: &str, is_dir: bool) -> (String, bool) {
    let exclude = exact_exclude(rel_path, is_dir);
    let include = exact_include(rel_path, is_dir);
    let patterns = pattern_lines(text);
    let excluded = is_excluded(rel_path, is_dir, &patterns);
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();

    if excluded {
        if lines.iter().any(|line| line.trim() == exclude) {
            lines.retain(|line| line.trim() != exclude);
        } else {
            lines.retain(|line| line.trim() != include);
            insert_before_first_pattern(&mut lines, include);
        }
    } else if lines.iter().any(|line| line.trim() == include) {
        lines.retain(|line| line.trim() != include);
        let remaining = pattern_lines(&join_lines(&lines));
        if !is_excluded(rel_path, is_dir, &remaining) {
            while lines.last().is_some_and(|line| line.trim().is_empty()) {
                lines.pop();
            }
            lines.push(exclude);
        }
    } else {
        while lines.last().is_some_and(|line| line.trim().is_empty()) {
            lines.pop();
        }
        lines.push(exclude);
    }

    let next = join_lines(&lines);
    let after = pattern_lines(&next);
    (next, is_excluded(rel_path, is_dir, &after))
}

/// Checks for common mistakes in a filter file.
/// Returns a machine-readable warning code.
pub fn warning_code(text: &str) -> Option<&'static str> {
    let patterns = pattern_lines(text);
    let mut has_pattern = false;
    let mut has_exclude = false;
    for pattern in &patterns {
        if pattern.starts_with('@') {
            continue;
        }
        has_pattern = true;
        if pattern.starts_with('-') || pattern.starts_with("e:") {
            has_exclude = true;
        }
        let prefixed = pattern.starts_with('+')
            || pattern.starts_with('-')
            || pattern.starts_with("i:")
            || pattern.starts_with("e:");
        if !prefixed {
            return Some("unspecified");
        }
    }
    if has_pattern && !has_exclude {
        return Some("whitelist");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcard_matches_like_duplicacy() {
        assert!(wildcard_match(".cache/", "*.cache/"));
        assert!(wildcard_match("sub/.cache/", "*.cache/"));
        assert!(wildcard_match("a/b/node_modules/", "*node_modules/"));
        assert!(!wildcard_match("keep.txt", "-*.cache/".trim_start_matches('-')));
        assert!(wildcard_match("sub/.cache/", "*"));
        assert!(wildcard_match("foo", "f?o"));
    }

    #[test]
    fn cache_directory_is_excluded() {
        let patterns = pattern_lines("-*.cache/\n-*.local/share/Trash/\n");
        assert!(is_excluded(".cache", true, &patterns));
        assert!(is_excluded("sub/.cache", true, &patterns));
        assert!(!is_excluded(".cache/a", false, &patterns));
        assert!(is_excluded(".local/share/Trash", true, &patterns));
        assert!(!is_excluded("keep.txt", false, &patterns));
    }

    #[test]
    fn tree_toggle_overrides_and_restores_pattern_excludes() {
        let (text, excluded) = toggle_tree_entry("", "docs", true);
        assert!(excluded);
        assert_eq!(text, "-docs/\n");

        let (text, excluded) = toggle_tree_entry(&text, "docs", true);
        assert!(!excluded);
        assert_eq!(text, "");

        let (text, excluded) = toggle_tree_entry("-*.cache/\n", ".cache", true);
        assert!(!excluded);
        assert_eq!(text, "+.cache/\n-*.cache/\n");

        let (text, excluded) = toggle_tree_entry(&text, ".cache", true);
        assert!(excluded);
        assert_eq!(text, "-*.cache/\n");
    }

    #[test]
    fn empty_patterns_include_everything() {
        let patterns = pattern_lines("# only a comment\n");
        assert!(!is_excluded(".cache", true, &patterns));
        assert!(!is_excluded("keep.txt", false, &patterns));
        assert!(!is_excluded("anything", false, &[]));
    }

    #[test]
    fn warning_codes() {
        assert_eq!(warning_code("# only comments\n"), None);
        assert_eq!(warning_code("-*.cache/\n"), None);
        assert_eq!(warning_code("foo\n"), Some("unspecified"));
        assert_eq!(warning_code("+keep.txt\n"), Some("whitelist"));
    }
}
