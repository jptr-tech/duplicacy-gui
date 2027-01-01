//! Locating, downloading, and safely invoking the Duplicacy CLI.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command as TokioCommand;
use tokio::sync::mpsc::UnboundedSender;

pub const RELEASES_API: &str = "https://api.github.com/repos/gilbertchen/duplicacy/releases/latest";

/// Internal marker used by queued cleanup jobs that remove an empty local
/// backup-target directory without spawning a platform shell.
pub const REMOVE_LOCAL_DIR_PROGRAM: &str = "__duplicacy_gui_remove_local_dir__";

pub fn now_epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn is_flatpak() -> bool {
    Path::new("/.flatpak-info").is_file()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliSource {
    Managed,
    Configured,
    Path,
}

impl CliSource {
    pub fn label(self) -> &'static str {
        match self {
            CliSource::Managed => "Downloaded by Duplicacy GUI",
            CliSource::Configured => "Custom path",
            CliSource::Path => "Found in PATH",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCli {
    pub path: PathBuf,
    pub source: CliSource,
}

pub fn binary_name() -> &'static str {
    if cfg!(windows) {
        "duplicacy.exe"
    } else {
        "duplicacy"
    }
}

/// Directory where Duplicacy GUI keeps its own downloaded copy of the CLI.
pub fn managed_bin_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duplicacy-gui")
        .join("bin")
}

pub fn managed_bin_path() -> PathBuf {
    managed_bin_dir().join(binary_name())
}

pub fn app_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("duplicacy-gui")
}

/// A tiny, app-owned repository used for `duplicacy info` probes. Duplicacy's
/// SFTP backend needs a preference path to look up (and pin on first use) SSH
/// host keys; without one it refuses to connect with "Can't verify SSH host
/// since the preference path is not set".
pub fn probe_repo_dir() -> PathBuf {
    app_data_dir().join("probe")
}

fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|candidate| is_executable_file(candidate))
}

/// Resolve which Duplicacy binary to use, in priority order:
/// 1. the user-configured path,
/// 2. the copy downloaded by this app,
/// 3. `duplicacy` on PATH.
pub fn resolve_cli(configured: &str) -> Option<ResolvedCli> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        if is_executable_file(&path) {
            return Some(ResolvedCli {
                path,
                source: CliSource::Configured,
            });
        }
    }
    let managed = managed_bin_path();
    if is_executable_file(&managed) {
        return Some(ResolvedCli {
            path: managed,
            source: CliSource::Managed,
        });
    }
    find_in_path(binary_name()).map(|path| ResolvedCli {
        path,
        source: CliSource::Path,
    })
}

/// Ask the binary for its version by reading the usage banner.
pub async fn probe_version(path: &Path) -> Result<String, String> {
    let output = TokioCommand::new(path)
        .arg("-h")
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| format!("Could not run Duplicacy: {e}"))?;
    let text = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "VERSION:" {
            if let Some(version) = lines.next() {
                let version = version.trim().split_whitespace().next().unwrap_or("").to_string();
                if !version.is_empty() {
                    return Ok(version);
                }
            }
        }
    }
    Err("Could not read the Duplicacy version".into())
}

#[derive(Clone, Debug)]
pub struct ReleaseAsset {
    pub version: String,
    pub name: String,
    pub url: String,
}

fn platform_asset_parts() -> Result<(&'static str, &'static str), String> {
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else if cfg!(target_os = "macos") {
        "osx"
    } else if cfg!(windows) {
        "win"
    } else {
        return Err("Automatic download is not supported on this operating system.".to_string());
    };
    let arch = if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else if cfg!(target_arch = "x86") {
        "i386"
    } else if cfg!(target_arch = "arm") && os == "linux" {
        "arm"
    } else {
        return Err("Automatic download is not supported on this CPU architecture.".to_string());
    };
    Ok((os, arch))
}

pub fn asset_name(version: &str, os: &str, arch: &str) -> String {
    let suffix = if os == "win" { ".exe" } else { "" };
    format!("duplicacy_{os}_{arch}_{version}{suffix}")
}

pub async fn fetch_latest_release() -> Result<ReleaseAsset, String> {
    let (os, arch) = platform_asset_parts()?;
    let client = reqwest::Client::builder()
        .user_agent(format!("duplicacy-gui/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "GitHub responded with HTTP {}",
            response.status().as_u16()
        ));
    }
    let value: serde_json::Value = response
        .json()
        .await
        .map_err(|e| format!("Invalid response from GitHub: {e}"))?;
    let tag = value["tag_name"]
        .as_str()
        .ok_or_else(|| "GitHub response did not include a release tag".to_string())?
        .to_string();
    let version = tag.trim_start_matches('v').to_string();
    let expected = asset_name(&version, os, arch);
    let assets = value["assets"]
        .as_array()
        .ok_or_else(|| "GitHub response did not include any assets".to_string())?;
    let mut names = Vec::new();
    for asset in assets {
        let name = asset["name"].as_str().unwrap_or_default().to_string();
        names.push(name.clone());
        if name == expected {
            let url = asset["browser_download_url"]
                .as_str()
                .ok_or_else(|| "Release asset is missing a download URL".to_string())?
                .to_string();
            return Ok(ReleaseAsset {
                version,
                name,
                url,
            });
        }
    }
    Err(format!(
        "Release {tag} has no asset named {expected} (found: {})",
        names.join(", ")
    ))
}

/// Download the official Duplicacy release into the app's managed bin directory.
pub async fn download_and_install(asset: &ReleaseAsset) -> Result<PathBuf, String> {
    let client = reqwest::Client::builder()
        .user_agent(format!("duplicacy-gui/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(&asset.url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Download failed with HTTP {}",
            response.status().as_u16()
        ));
    }
    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if bytes.is_empty() {
        return Err("Downloaded file was empty".into());
    }
    let dir = managed_bin_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    let destination = managed_bin_path();
    let temp = dir.join(format!(".{}.download", binary_name()));
    std::fs::write(&temp, &bytes).map_err(|e| format!("Could not save download: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Could not make the download executable: {e}"))?;
    }
    if destination.exists() {
        std::fs::remove_file(&destination).map_err(|e| {
            format!(
                "Could not replace {} (is the Duplicacy CLI still running?): {e}",
                destination.display()
            )
        })?;
    }
    std::fs::rename(&temp, &destination)
        .map_err(|e| format!("Could not install download: {e}"))?;
    Ok(destination)
}

/// A fully-prepared Duplicacy invocation. Values in `env` are secrets and are
/// never included in logs or debug output.
#[derive(Clone)]
pub struct CliCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
}

impl std::fmt::Debug for CliCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CliCommand")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("cwd", &self.cwd)
            .field(
                "env",
                &self.env.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl CliCommand {
    pub fn display(&self) -> String {
        if self.program.as_os_str() == REMOVE_LOCAL_DIR_PROGRAM {
            let target = self.args.first().map(String::as_str).unwrap_or_default();
            return format!("rmdir \"{target}\"");
        }
        let program = self
            .program
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(binary_name());
        let mut out = String::from(program);
        for arg in &self.args {
            out.push(' ');
            if arg.contains(' ') {
                out.push('"');
                out.push_str(arg);
                out.push('"');
            } else {
                out.push_str(arg);
            }
        }
        out
    }

    pub fn env_names(&self) -> Vec<String> {
        self.env.iter().map(|(key, _)| key.clone()).collect()
    }
}

#[derive(Clone, Debug, Default)]
pub struct CliRunResult {
    pub exit_code: Option<i32>,
    pub success: bool,
    pub cancelled: bool,
    pub lines: Vec<String>,
}

impl CliRunResult {
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

}

async fn read_lines<R: tokio::io::AsyncRead + Unpin>(reader: R, tx: UnboundedSender<String>) {
    let mut lines = BufReader::new(reader).lines();
    loop {
        match lines.next_line().await {
            Ok(Some(line)) => {
                if tx.send(line).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(_) => break,
        }
    }
}

fn build_tokio_command(cmd: &CliCommand) -> TokioCommand {
    let mut command = TokioCommand::new(&cmd.program);
    command
        .args(&cmd.args)
        .current_dir(&cmd.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (key, value) in &cmd.env {
        command.env(key, value);
    }
    command
}

/// Run a command, streaming each output line to `on_line` as it arrives.
pub async fn run_streaming<F>(cmd: &CliCommand, on_line: F) -> CliRunResult
where
    F: FnMut(&str) + Send,
{
    run_streaming_cancellable(cmd, on_line, None).await
}

/// Run a command, streaming output until it finishes or `cancel` is set.
pub async fn run_streaming_cancellable<F>(
    cmd: &CliCommand,
    mut on_line: F,
    cancel: Option<Arc<AtomicBool>>,
) -> CliRunResult
where
    F: FnMut(&str) + Send,
{
    let mut command = build_tokio_command(cmd);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let message = format!("Could not start {}: {error}", cmd.program.display());
            on_line(&message);
            return CliRunResult {
                exit_code: None,
                success: false,
                cancelled: false,
                lines: vec![message],
            };
        }
    };

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let stdout_task = stdout.map(|out| {
        let tx = tx.clone();
        tokio::spawn(async move { read_lines(out, tx).await })
    });
    let stderr_task = stderr.map(|err| {
        let tx = tx.clone();
        tokio::spawn(async move { read_lines(err, tx).await })
    });
    drop(tx);

    let mut lines = Vec::new();
    let cancelled = if let Some(cancel) = cancel {
        let mut ticker = tokio::time::interval(Duration::from_millis(100));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut cancelled = false;
        loop {
            tokio::select! {
                maybe_line = rx.recv() => match maybe_line {
                    Some(line) => {
                        on_line(&line);
                        lines.push(line);
                    }
                    None => break,
                },
                _ = ticker.tick() => {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                        let _ = child.kill().await;
                        break;
                    }
                }
            }
        }
        cancelled
    } else {
        while let Some(line) = rx.recv().await {
            on_line(&line);
            lines.push(line);
        }
        false
    };

    if cancelled {
        if let Some(task) = stdout_task {
            task.abort();
        }
        if let Some(task) = stderr_task {
            task.abort();
        }
    } else {
        if let Some(task) = stdout_task {
            let _ = task.await;
        }
        if let Some(task) = stderr_task {
            let _ = task.await;
        }
    }

    let status = child.wait().await;
    let (exit_code, success) = match status {
        Ok(status) => (status.code(), status.success()),
        Err(_) => (None, false),
    };
    if cancelled {
        let message = "Cancelled by user".to_string();
        on_line(&message);
        lines.push(message);
    }
    CliRunResult {
        exit_code,
        success: success && !cancelled,
        cancelled,
        lines,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_streaming_command_kills_child() {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_task = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            cancel_task.store(true, Ordering::Relaxed);
        });
        let cmd = CliCommand {
            program: PathBuf::from("/bin/sleep"),
            args: vec!["5".to_string()],
            cwd: PathBuf::from("."),
            env: Vec::new(),
        };
        let start = std::time::Instant::now();
        let result = run_streaming_cancellable(&cmd, |_| {}, Some(cancel)).await;
        assert!(result.cancelled);
        assert!(!result.success);
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

// ---------------------------------------------------------------------------
// Output parsing
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct StorageInfo {
    pub initialized: bool,
    pub encrypted: bool,
    pub snapshot_ids: Vec<String>,
    pub error: Option<String>,
}

/// Parse `duplicacy info <url>` output.
pub fn parse_storage_info(result: &CliRunResult) -> StorageInfo {
    let text = result.text();
    let lower = text.to_lowercase();
    let mut info = StorageInfo {
        initialized: true,
        ..Default::default()
    };

    if lower.contains("has not been initialized") {
        info.initialized = false;
        return info;
    }

    for line in result.lines.iter().map(|line| line.trim()).filter(|line| !line.is_empty()) {
        let line_lower = line.to_lowercase();
        if line_lower.contains("encrypted with a password") {
            info.encrypted = true;
            continue;
        }
        // `info` lists snapshot directories even when the config could not be
        // read; for a brand-new storage this benign line is printed after the
        // "has not been initialized" line (handled above).
        if line_lower.starts_with("failed to list repository ids") {
            continue;
        }
        // When the config was decrypted successfully, the info command prints
        // the storage configuration before the snapshot IDs.
        if line_lower.starts_with("compression level:")
            || line_lower.starts_with("average chunk size:")
            || line_lower.starts_with("maximum chunk size:")
            || line_lower.starts_with("minimum chunk size:")
            || line_lower.starts_with("chunk seed:")
            || line_lower.starts_with("zstd compression is enabled")
            || line_lower.starts_with("hash key:")
            || line_lower.starts_with("id key:")
            || line_lower.starts_with("file chunks are encrypted")
            || line_lower.starts_with("metadata chunks are encrypted")
            || line_lower.starts_with("data shards:")
            || line_lower.starts_with("public key:")
            || line_lower.starts_with("rsa public key")
        {
            continue;
        }
        if line_lower.starts_with("failed")
            || line_lower.starts_with("invalid")
            || line_lower.starts_with("error")
            || line_lower.contains("must be at least")
            || line_lower.contains("is not found in keychain")
            || line_lower.contains("incorrect usage")
            || line_lower.contains("has an invalid")
        {
            info.error = Some(text.clone());
            info.initialized = false;
            info.snapshot_ids.clear();
            return info;
        }
        info.snapshot_ids.push(line.to_string());
    }

    if !result.success {
        info.error = Some(text);
        info.initialized = false;
        info.snapshot_ids.clear();
    }
    info
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub id: String,
    pub revision: u32,
    pub created: String,
    pub details: String,
}

/// Parse `duplicacy list` output.
pub fn parse_snapshots(lines: &[String]) -> Vec<Snapshot> {
    let mut snapshots = Vec::new();
    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() >= 8
            && tokens[0] == "Snapshot"
            && tokens[2] == "revision"
            && tokens[4] == "created"
            && tokens[5] == "at"
        {
            let Ok(revision) = tokens[3].parse::<u32>() else {
                continue;
            };
            let created = format!("{} {}", tokens[6], tokens[7]);
            let details = if tokens.len() > 8 {
                tokens[8..].join(" ")
            } else {
                String::new()
            };
            snapshots.push(Snapshot {
                id: tokens[1].to_string(),
                revision,
                created,
                details,
            });
        }
    }
    snapshots.sort_by(|a, b| b.revision.cmp(&a.revision));
    snapshots
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnapshotFile {
    pub size: u64,
    pub modified: String,
    pub path: String,
}

/// Parse `duplicacy list -r <n> -files` output.
pub fn parse_files(lines: &[String]) -> Vec<SnapshotFile> {
    let mut files = Vec::new();
    for line in lines {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 5 {
            continue;
        }
        let Ok(size) = tokens[0].parse::<u64>() else {
            continue;
        };
        let date = tokens[1];
        let time = tokens[2];
        let hash = tokens[3];
        if !date.contains('-') || !time.contains(':') || hash.len() < 16 {
            continue;
        }
        let path = tokens[4..].join(" ");
        if path.is_empty() {
            continue;
        }
        files.push(SnapshotFile {
            size,
            modified: format!("{date} {time}"),
            path,
        });
    }
    files
}

/// Extract the revision number from a successful backup's output.
pub fn parse_backup_revision(lines: &[String]) -> Option<u32> {
    for line in lines {
        if line.contains("Backup for ") && line.contains("completed") {
            if let Some((_, after)) = line.split_once(" at revision ") {
                if let Ok(revision) = after
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .parse::<u32>()
                {
                    return Some(revision);
                }
            }
        }
    }
    None
}

pub fn parse_progress(line: &str) -> Option<f32> {
    if !(line.contains("Uploaded chunk")
        || line.contains("Downloaded chunk")
        || line.contains("Uploaded ")
        || line.contains("Downloaded "))
    {
        return None;
    }
    let last = line.split_whitespace().last()?;
    let percent = last.strip_suffix('%')?.parse::<f32>().ok()?;
    Some((percent / 100.0).clamp(0.0, 1.0))
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}
