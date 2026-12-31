//! In-memory runtime state: active job, queue, and the transparent activity log.

use crate::cli::{self, CliCommand, CliRunResult, parse_progress};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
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
    pub last_success_at: Option<i64>,
}

pub fn log_file_path() -> PathBuf {
    cli::app_data_dir().join("logs").join("activity.log")
}

fn append_log_file(line: &str) {
    let path = log_file_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "{line}");
    }
}

pub fn log_line(rt: &Arc<Mutex<Runtime>>, kind: LogKind, text: impl Into<String>) {
    let text = text.into();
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

/// Run a read-only or setup command with full logging (command, env names,
/// working directory, and every output line).
pub async fn run_adhoc(cmd: &CliCommand, rt: Arc<Mutex<Runtime>>, title: &str) -> CliRunResult {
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
    let result = cli::run_streaming(cmd, move |line| {
        log_line(&rt_for_line, LogKind::Output, line);
    })
    .await;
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

    let rt_for_line = rt.clone();
    let result = cli::run_streaming_cancellable(cmd, move |line| {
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
        log_line(&rt_for_line, LogKind::Output, line);
    }, Some(cancel))
    .await;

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
