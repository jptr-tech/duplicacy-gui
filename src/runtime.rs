//! In-memory runtime state: active job, queue, and the transparent activity log.

use crate::cli::{self, CliCommand, CliRunResult, parse_progress};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Backup,
    Prune { second_pass: bool },
    DeleteBackup { second_pass: bool },
    Check,
    Restore,
    InitTask,
}

#[derive(Clone, Debug)]
pub struct QueuedJob {
    pub title: String,
    pub kind: JobKind,
    pub task_id: Option<String>,
    pub store_id: Option<String>,
    pub scheduled: bool,
    pub cmd: CliCommand,
}

#[derive(Clone, Debug)]
pub struct ActiveJob {
    pub title: String,
    pub kind: JobKind,
    pub task_id: Option<String>,
    pub store_id: Option<String>,
    pub started_at: i64,
    pub status_line: String,
    pub progress: Option<f32>,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogKind {
    Command,
    Info,
    Output,
    Success,
    Error,
}

impl LogKind {
    pub fn label(self) -> &'static str {
        match self {
            LogKind::Command => "cmd",
            LogKind::Info => "info",
            LogKind::Output => "out",
            LogKind::Success => "ok",
            LogKind::Error => "err",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub at: String,
    pub text: String,
}

#[derive(Default)]
pub struct Runtime {
    pub active: Option<ActiveJob>,
    pub queue: VecDeque<QueuedJob>,
    pub log: Vec<LogEntry>,
    pub log_seq: u64,
    pub last_error: Option<String>,
    pub last_error_task_id: Option<String>,
    pub last_error_store_id: Option<String>,
    pub last_success_at: Option<i64>,
}

const MAX_LOG_FILE_BYTES: u64 = 10 * 1024 * 1024;
const MAX_LOG_ARCHIVES: usize = 2;
const MAX_LOG_LINE_CHARS: usize = 2000;

static LOG_FILE_LOCK: Mutex<()> = Mutex::new(());

pub fn log_file_path() -> PathBuf {
    cli::app_data_dir().join("logs").join("activity.log")
}

fn archived_log_path(path: &Path, index: usize) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(format!(".{index}"));
    path.with_file_name(name)
}

fn rotate_log_if_needed(path: &Path) {
    let size = match std::fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(_) => return,
    };
    if size < MAX_LOG_FILE_BYTES {
        return;
    }

    let _ = std::fs::remove_file(archived_log_path(path, MAX_LOG_ARCHIVES));
    for index in (1..MAX_LOG_ARCHIVES).rev() {
        let from = archived_log_path(path, index);
        let to = archived_log_path(path, index + 1);
        if from.exists() {
            let _ = std::fs::rename(from, to);
        }
    }
    let _ = std::fs::rename(path, archived_log_path(path, 1));
}

fn append_log_file_to(path: &Path, line: &str) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _guard = LOG_FILE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    rotate_log_if_needed(path);
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(file, "{line}");
    }
}

fn append_log_file(line: &str) {
    append_log_file_to(&log_file_path(), line);
}

fn truncate_log_text(text: &str) -> String {
    let mut chars = text.char_indices();
    if let Some((index, _)) = chars.nth(MAX_LOG_LINE_CHARS) {
        let omitted = text.chars().count() - MAX_LOG_LINE_CHARS;
        format!("{}… [{omitted} more chars]", &text[..index])
    } else {
        text.to_string()
    }
}

fn is_verbose_output(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("Packed ")
        || trimmed.contains(" is confirmed to exist")
        || trimmed.starts_with("All chunks referenced by snapshot ")
}

pub fn log_line(rt: &Arc<Mutex<Runtime>>, kind: LogKind, text: impl Into<String>) {
    let text = truncate_log_text(&text.into());
    let now = chrono::Local::now();
    let at = now.format("%H:%M:%S").to_string();
    if let Ok(mut runtime) = rt.lock() {
        runtime.log.push(LogEntry {
            at,
            text: text.clone(),
        });
        if runtime.log.len() > 5000 {
            let excess = runtime.log.len() - 4000;
            runtime.log.drain(0..excess);
        }
        runtime.log_seq = runtime.log_seq.wrapping_add(1);
    }
    append_log_file(&format!(
        "{} [{:>4}] {}",
        now.format("%Y-%m-%d %H:%M:%S"),
        kind.label(),
        text
    ));
    if kind == LogKind::Error {
        eprintln!("duplicacy-gui: {text}");
    }
}

/// Run a read-only or setup command, logging its command line, working
/// directory, and non-verbose output lines.
pub async fn run_adhoc(cmd: &CliCommand, rt: Arc<Mutex<Runtime>>, title: &str) -> CliRunResult {
    run_adhoc_inner(cmd, rt, title, true).await
}

/// Like [`run_adhoc`], but omits all output lines from the activity log, for
/// commands such as `duplicacy list -files` whose output can be very large.
pub async fn run_adhoc_quiet(
    cmd: &CliCommand,
    rt: Arc<Mutex<Runtime>>,
    title: &str,
) -> CliRunResult {
    run_adhoc_inner(cmd, rt, title, false).await
}

async fn run_adhoc_inner(
    cmd: &CliCommand,
    rt: Arc<Mutex<Runtime>>,
    title: &str,
    log_output: bool,
) -> CliRunResult {
    log_line(&rt, LogKind::Command, format!("$ {}", cmd.display()));
    if !cmd.env.is_empty() {
        log_line(
            &rt,
            LogKind::Info,
            format!("  credentials passed via env: {}", cmd.env_names().join(", ")),
        );
    }
    log_line(&rt, LogKind::Info, format!("  in: {}", cmd.cwd.display()));
    let rt_for_line = rt.clone();
    let omitted = Arc::new(AtomicUsize::new(0));
    let omitted_for_line = omitted.clone();
    let result = cli::run_streaming(cmd, move |line| {
        if !log_output || is_verbose_output(line) {
            omitted_for_line.fetch_add(1, Ordering::Relaxed);
        } else {
            log_line(&rt_for_line, LogKind::Output, line);
        }
    })
    .await;
    let omitted = if log_output {
        omitted.load(Ordering::Relaxed)
    } else {
        result.lines.len()
    };
    if omitted > 0 {
        let label = if log_output {
            "verbose output lines omitted"
        } else {
            "output lines not logged"
        };
        log_line(&rt, LogKind::Info, format!("  ({omitted} {label})"));
    }
    if result.success {
        log_line(&rt, LogKind::Success, format!("✓ {title}"));
    } else {
        log_line(
            &rt,
            LogKind::Error,
            format!(
                "✗ {title} failed (exit {})",
                result
                    .exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "?".into())
            ),
        );
    }
    result
}

pub fn make_active(job: &QueuedJob) -> ActiveJob {
    ActiveJob {
        title: job.title.clone(),
        kind: job.kind,
        task_id: job.task_id.clone(),
        store_id: job.store_id.clone(),
        started_at: cli::now_epoch(),
        status_line: "Starting…".to_string(),
        progress: None,
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[derive(Clone, Debug)]
pub struct JobOutcome {
    pub job: QueuedJob,
    pub success: bool,
    pub cancelled: bool,
    pub lines: Vec<String>,
    pub finished_at: i64,
}

/// Execute a queued job, streaming output into the shared runtime state.
pub async fn run_job(
    job: QueuedJob,
    rt: Arc<Mutex<Runtime>>,
    cancel: Arc<AtomicBool>,
) -> JobOutcome {
    let cmd = &job.cmd;
    log_line(&rt, LogKind::Command, format!("$ {}", cmd.display()));
    if !cmd.env.is_empty() {
        log_line(
            &rt,
            LogKind::Info,
            format!("  credentials passed via env: {}", cmd.env_names().join(", ")),
        );
    }
    log_line(&rt, LogKind::Info, format!("  in: {}", cmd.cwd.display()));

    let omitted = Arc::new(AtomicUsize::new(0));
    let result = if cmd.program.as_os_str() == cli::REMOVE_LOCAL_DIR_PROGRAM {
        let target = PathBuf::from(cmd.args.first().cloned().unwrap_or_default());
        let outcome = match std::fs::remove_dir(&target) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        };
        let (success, line) = match outcome {
            Ok(()) => (
                true,
                format!("Removed backup target directory {}", target.display()),
            ),
            Err(error) => (
                false,
                format!("Could not remove {}: {error}", target.display()),
            ),
        };
        if let Ok(mut runtime) = rt.lock() {
            if let Some(active) = runtime.active.as_mut() {
                active.status_line = line.clone();
            }
        }
        log_line(&rt, LogKind::Output, line.clone());
        CliRunResult {
            exit_code: Some(if success { 0 } else { 1 }),
            success,
            cancelled: false,
            lines: vec![line],
        }
    } else {
        let rt_for_line = rt.clone();
        let omitted_for_line = omitted.clone();
        cli::run_streaming_cancellable(cmd, move |line| {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                if let Ok(mut runtime) = rt_for_line.lock() {
                    if let Some(active) = runtime.active.as_mut() {
                        active.status_line = trimmed.to_string();
                        if let Some(progress) = parse_progress(trimmed) {
                            active.progress = Some(progress);
                        }
                    }
                }
            }
            if is_verbose_output(line) {
                omitted_for_line.fetch_add(1, Ordering::Relaxed);
            } else {
                log_line(&rt_for_line, LogKind::Output, line);
            }
        }, Some(cancel))
        .await
    };

    let omitted = omitted.load(Ordering::Relaxed);
    if omitted > 0 {
        log_line(
            &rt,
            LogKind::Info,
            format!("  ({omitted} verbose output lines omitted)"),
        );
    }

    let finished_at = cli::now_epoch();
    if result.cancelled {
        log_line(&rt, LogKind::Info, format!("■ {} cancelled", job.title));
    } else if result.success {
        log_line(&rt, LogKind::Success, format!("✓ {}", job.title));
    } else {
        let detail = result
            .lines
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "no output".to_string());
        log_line(
            &rt,
            LogKind::Error,
            format!(
                "✗ {} failed (exit {}): {}",
                job.title,
                result
                    .exit_code
                    .map(|code| code.to_string())
                    .unwrap_or_else(|| "?".into()),
                detail
            ),
        );
    }

    JobOutcome {
        job,
        success: result.success,
        cancelled: result.cancelled,
        lines: result.lines,
        finished_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_very_long_log_lines() {
        assert_eq!(truncate_log_text("short line"), "short line");
        let long = "x".repeat(MAX_LOG_LINE_CHARS + 5);
        let truncated = truncate_log_text(&long);
        assert!(truncated.ends_with("… [5 more chars]"));
    }

    #[test]
    fn filters_verbose_duplicacy_output() {
        assert!(is_verbose_output("Packed some/file (1234)"));
        assert!(is_verbose_output(
            "Chunk abcdef is confirmed to exist"
        ));
        assert!(is_verbose_output(
            "All chunks referenced by snapshot home at revision 1 exist"
        ));
        assert!(!is_verbose_output("Storage set to sftp://example/repo"));
    }

    #[test]
    fn rotates_log_at_limit_and_keeps_two_archives() {
        let dir = std::env::temp_dir().join(format!(
            "duplicacy-gui-log-test-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("activity.log");

        for marker in ["one", "two", "three"] {
            std::fs::write(&path, marker).unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_len(MAX_LOG_FILE_BYTES).unwrap();
            append_log_file_to(&path, marker);
        }

        assert!(std::fs::read_to_string(&path).unwrap().contains("three"));
        assert!(archived_log_path(&path, 1).exists());
        assert!(archived_log_path(&path, 2).exists());
        assert!(!archived_log_path(&path, 3).exists());
        assert!(std::fs::read_to_string(archived_log_path(&path, 2))
            .unwrap()
            .starts_with("two"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
