//! Persistent application configuration, stored as JSON under the XDG config dir.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_ID: &str = "tech.jptr.duplicacy-gui";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    pub onboarded: bool,
    pub stores: Vec<Store>,
    pub tasks: Vec<Task>,
    pub schedules: Vec<Schedule>,
    pub settings: AppSettings,
}

/// App-specific config directory inside this process's XDG_CONFIG_HOME.
/// Native builds resolve to ~/.config/tech.jptr.duplicacy-gui; Flatpak builds
/// resolve to ~/.var/app/tech.jptr.duplicacy-gui/config/tech.jptr.duplicacy-gui.
pub fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(APP_ID)
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

/// Load the app config, returning a default config and an error message when
/// the existing file could not be read or parsed.
pub fn load_config() -> (Config, Option<String>) {
    let path = config_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<Config>(&text) {
            Ok(config) => (config, None),
            Err(error) => (
                Config::default(),
                Some(format!("Could not parse {}: {error}", path.display())),
            ),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (Config::default(), None),
        Err(error) => (
            Config::default(),
            Some(format!("Could not read {}: {error}", path.display())),
        ),
    }
}

pub fn save_config_file(config: &Config) -> Result<(), String> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(config).map_err(|error| error.to_string())?;
    std::fs::write(&path, json).map_err(|error| format!("Could not write {}: {error}", path.display()))
}

impl Default for Config {
    fn default() -> Self {
        Self {
            onboarded: false,
            stores: Vec::new(),
            tasks: Vec::new(),
            schedules: Vec::new(),
            settings: AppSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Store {
    pub id: String,
    /// Friendly display name shown in the UI.
    pub name: String,
    /// Storage name used by Duplicacy (`.duplicacy/preferences`, env vars).
    pub storage_name: String,
    pub url: String,
    pub encrypted: bool,
    /// Provider preset id (used for icons and hints).
    pub provider: String,
    /// Credential key names stored in the secrets file for this store.
    pub credential_keys: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub name: String,
    pub store_id: String,
    pub repo_path: String,
    pub snapshot_id: String,
    pub tag: String,
    /// 0 means let Duplicacy choose.
    pub threads: u32,
    pub hash: bool,
    pub chunk_size: String,
    pub zstd: bool,
    /// Erasure coding shards as `data:parity`, e.g. `5:2`. Empty disables it.
    #[serde(default = "default_erasure_coding")]
    pub erasure_coding: String,
    pub imported: bool,
    pub init_pending: bool,
    pub setup_error: Option<String>,
    pub last_result: Option<BackupResult>,
}

pub fn default_erasure_coding() -> String {
    "5:1".to_string()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BackupResult {
    pub success: bool,
    pub revision: Option<u32>,
    pub finished_at: i64,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Frequency {
    Hourly,
    #[default]
    Daily,
    Weekly,
}

impl Frequency {
    pub const ALL: [Frequency; 3] = [Frequency::Hourly, Frequency::Daily, Frequency::Weekly];

    pub fn label(self) -> &'static str {
        match self {
            Frequency::Hourly => "Every hour",
            Frequency::Daily => "Daily",
            Frequency::Weekly => "Weekly",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Schedule {
    pub id: String,
    pub task_id: String,
    pub enabled: bool,
    pub frequency: Frequency,
    /// Local time in `HH:MM` format (used by Daily and Weekly).
    pub time: String,
    /// Weekday numbers, Monday = 1 .. Sunday = 7.
    pub weekdays: Vec<u8>,
    pub run_prune: bool,
    /// Retention rules in `interval:age` days, ordered oldest age first, e.g.
    /// `30:365, 7:30, 1:1` (monthly >1 year, weekly >1 month, daily >1 day).
    pub prune_keep: String,
    pub run_check: bool,
    pub check_files: bool,
    pub next_run: Option<i64>,
    pub last_run: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppSettings {
    pub start_at_login: bool,
    pub close_to_tray: bool,
    pub notifications: bool,
    /// Optional manual path to a `duplicacy` binary.
    pub cli_path: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            start_at_login: false,
            close_to_tray: true,
            notifications: true,
            cli_path: String::new(),
        }
    }
}

impl Config {
    pub fn store(&self, id: &str) -> Option<&Store> {
        self.stores.iter().find(|store| store.id == id)
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|task| task.id == id)
    }

    pub fn task_mut(&mut self, id: &str) -> Option<&mut Task> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }

    pub fn schedule(&self, id: &str) -> Option<&Schedule> {
        self.schedules.iter().find(|schedule| schedule.id == id)
    }
}

/// Uppercase a name and replace anything that is not ASCII alphanumeric with `_`.
pub fn sanitize_env_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// Turn a friendly store name into a Duplicacy storage name.
pub fn slug_storage_name(name: &str) -> String {
    let mut slug = String::new();
    let mut last_underscore = true;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
            last_underscore = false;
        } else if !last_underscore {
            slug.push('_');
            last_underscore = true;
        }
    }
    let slug = slug.trim_matches('_').to_string();
    if slug.is_empty() {
        "default".to_string()
    } else {
        slug
    }
}

/// Environment variables that pass a store's credentials to the Duplicacy CLI.
pub fn env_for_store(
    store: &Store,
    creds: &std::collections::BTreeMap<String, String>,
) -> Vec<(String, String)> {
    let prefix = if store.storage_name.is_empty() || store.storage_name == "default" {
        "DUPLICACY_".to_string()
    } else {
        format!("DUPLICACY_{}_", sanitize_env_name(&store.storage_name))
    };
    creds
        .iter()
        .filter(|(key, value)| !key.is_empty() && !value.is_empty())
        .map(|(key, value)| {
            (
                format!("{prefix}{}", sanitize_env_name(key)),
                value.clone(),
            )
        })
        .collect()
}

pub fn parse_keep_pairs(input: &str) -> Result<Vec<(u32, u32)>, String> {
    let mut pairs = Vec::new();
    let mut previous_age: Option<u32> = None;
    for part in input.split([',', ';', ' ']).map(str::trim).filter(|s| !s.is_empty()) {
        let (interval, age) = part
            .split_once(':')
            .ok_or_else(|| format!("`{part}` should look like interval:age, for example 30:365"))?;
        let interval: u32 = interval
            .trim()
            .parse()
            .map_err(|_| format!("`{part}` has an invalid interval"))?;
        let age: u32 = age
            .trim()
            .parse()
            .map_err(|_| format!("`{part}` has an invalid age"))?;
        if interval == 0 {
            return Err(format!("`{part}` needs an interval of at least 1 day"));
        }
        if age == 0 {
            return Err(format!("`{part}` needs an age of at least 1 day"));
        }
        if let Some(previous) = previous_age {
            if age >= previous {
                return Err(format!(
                    "`{part}`: rules must be ordered from oldest age to newest, e.g. 30:365, 7:30, 1:1"
                ));
            }
        }
        previous_age = Some(age);
        pairs.push((interval, age));
    }
    if pairs.is_empty() {
        return Err("Enter at least one retention rule, for example 30:365, 7:30, 1:1".into());
    }
    Ok(pairs)
}

pub fn parse_time(input: &str) -> Result<(u32, u32), String> {
    let (hour, minute) = input
        .trim()
        .split_once(':')
        .ok_or_else(|| "Use 24-hour time like 02:00".to_string())?;
    let hour: u32 = hour
        .trim()
        .parse()
        .map_err(|_| "Hour must be a number between 0 and 23".to_string())?;
    let minute: u32 = minute
        .trim()
        .parse()
        .map_err(|_| "Minute must be a number between 0 and 59".to_string())?;
    if hour > 23 || minute > 59 {
        return Err("Use 24-hour time like 02:00".into());
    }
    Ok((hour, minute))
}

pub fn weekday_label(day: u8) -> &'static str {
    match day {
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        6 => "Sat",
        7 => "Sun",
        _ => "?",
    }
}

pub fn describe_schedule(schedule: &Schedule) -> String {
    match schedule.frequency {
        Frequency::Hourly => "Every hour (on the hour)".to_string(),
        Frequency::Daily => format!("Daily at {}", schedule.time),
        Frequency::Weekly => {
            let days = if schedule.weekdays.is_empty() {
                "the same day each week".to_string()
            } else {
                schedule
                    .weekdays
                    .iter()
                    .map(|d| weekday_label(*d))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!("Weekly on {days} at {}", schedule.time)
        }
    }
}

/// Compute the next run time (epoch seconds, local timezone) for a schedule.
pub fn compute_next_run(schedule: &Schedule, now: chrono::DateTime<chrono::Local>) -> Option<i64> {
    use chrono::{Datelike, Duration, Local, NaiveTime, TimeZone, Timelike};

    if !schedule.enabled {
        return None;
    }

    match schedule.frequency {
        Frequency::Hourly => {
            let next = now
                .with_minute(0)?
                .with_second(0)?
                .with_nanosecond(0)?
                + Duration::hours(1);
            Some(next.timestamp())
        }
        Frequency::Daily | Frequency::Weekly => {
            let (hour, minute) = parse_time(&schedule.time).ok()?;
            let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
            let days: Vec<u8> = if schedule.frequency == Frequency::Weekly {
                if schedule.weekdays.is_empty() {
                    vec![now.weekday().number_from_monday() as u8]
                } else {
                    schedule.weekdays.clone()
                }
            } else {
                Vec::new()
            };

            for offset in 0..=8 {
                let date = (now + Duration::days(offset)).date_naive();
                if schedule.frequency == Frequency::Weekly {
                    let weekday = date.weekday().number_from_monday() as u8;
                    if !days.contains(&weekday) {
                        continue;
                    }
                }
                let naive = date.and_time(time);
                let Some(candidate) = Local
                    .from_local_datetime(&naive)
                    .single()
                    .or_else(|| Local.from_local_datetime(&naive).earliest())
                else {
                    continue;
                };
                if candidate > now {
                    return Some(candidate.timestamp());
                }
            }
            None
        }
    }
}

pub fn format_local_time(epoch: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_opt(epoch, 0).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
        None => "—".to_string(),
    }
}

pub fn format_relative(epoch: i64) -> String {
    let now = chrono::Local::now().timestamp();
    let diff = now - epoch;
    if diff < 0 {
        return format_local_time(epoch);
    }
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{} min ago", diff / 60)
    } else if diff < 86400 {
        format!("{} h ago", diff / 3600)
    } else {
        format!("{} d ago", diff / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_policies_must_be_ordered_oldest_first() {
        assert_eq!(
            parse_keep_pairs("30:365, 7:30, 1:1").unwrap(),
            vec![(30, 365), (7, 30), (1, 1)]
        );
        assert!(parse_keep_pairs("7:30, 1:180").is_err());
        assert!(parse_keep_pairs("30:365, 7:30, 1:30").is_err());
        assert!(parse_keep_pairs("7:0").is_err());
        assert!(parse_keep_pairs("0:30").is_err());
    }
}

pub fn format_future(epoch: i64) -> String {
    let now = chrono::Local::now().timestamp();
    let diff = epoch - now;
    if diff <= 0 {
        "due now".to_string()
    } else if diff < 60 {
        format!("in {} s", diff)
    } else if diff < 3600 {
        format!("in {} min", diff / 60)
    } else if diff < 86400 {
        format!("in {} h", diff / 3600)
    } else {
        format!("in {} d", diff / 86400)
    }
}
