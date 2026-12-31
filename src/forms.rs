//! Task and schedule dialog forms.

use crate::config::{
    Frequency, Schedule, Store, Task, compute_next_run, parse_keep_pairs, parse_time,
    weekday_label,
};
use crate::fl;
use crate::views::error_box;
use cosmic::Element;
use cosmic::iced::Length;
use cosmic::widget;
use std::path::Path;

pub const CHUNK_SIZES: [&str; 5] = ["4M", "8M", "16M", "32M", "64M"];

#[derive(Clone, Debug)]
pub struct TaskForm {
    pub editing_id: Option<String>,
    pub name: String,
    pub store_idx: Option<usize>,
    pub repo_path: String,
    pub snapshot_id: String,
    pub snapshot_touched: bool,
    pub tag: String,
    pub threads: String,
    pub hash: bool,
    pub chunk_idx: usize,
    pub zstd: bool,
    pub erasure_coding: String,
    pub show_advanced: bool,
    pub error: Option<String>,
}

impl TaskForm {
    pub fn new(store_count: usize) -> Self {
        Self {
            editing_id: None,
            name: String::new(),
            store_idx: (store_count > 0).then_some(0),
            repo_path: String::new(),
            snapshot_id: String::new(),
            snapshot_touched: false,
            tag: String::new(),
            threads: String::new(),
            hash: false,
            chunk_idx: 0,
            zstd: false,
            erasure_coding: crate::config::default_erasure_coding(),
            show_advanced: false,
            error: None,
        }
    }

    pub fn for_edit(task: &Task, stores: &[Store]) -> Self {
        let store_idx = stores.iter().position(|store| store.id == task.store_id);
        let chunk_idx = CHUNK_SIZES
            .iter()
            .position(|size| *size == task.chunk_size)
            .unwrap_or(0);
        Self {
            editing_id: Some(task.id.clone()),
            name: task.name.clone(),
            store_idx,
            repo_path: task.repo_path.clone(),
            snapshot_id: task.snapshot_id.clone(),
            snapshot_touched: true,
            tag: task.tag.clone(),
            threads: if task.threads == 0 {
                String::new()
            } else {
                task.threads.to_string()
            },
            hash: task.hash,
            chunk_idx,
            zstd: task.zstd,
            erasure_coding: task.erasure_coding.clone(),
            show_advanced: false,
            error: None,
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing_id.is_some()
    }

    pub fn suggest_from_path(&mut self, stores: &[Store], existing: &[Task]) {
        let trimmed = self.repo_path.trim().trim_end_matches(['/', '\\']);
        if trimmed.is_empty() {
            return;
        }
        let path = Path::new(trimmed);
        let base = folder_label(path);
        if self.name.trim().is_empty() {
            self.name = base.clone();
        }
        if !self.snapshot_touched || self.snapshot_id.trim().is_empty() {
            let base_id = format!("{}-{base}", hostname_slug());
            self.snapshot_id = unique_snapshot_id(
                &base_id,
                self.store_idx,
                stores,
                existing,
                self.editing_id.as_deref(),
            );
            self.snapshot_touched = false;
        }
    }



    pub fn validate(
        &self,
        stores: &[Store],
        existing: &[Task],
    ) -> Result<Task, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give this task a name.".into());
        }
        let threads = if self.threads.trim().is_empty() {
            0
        } else {
            let parsed: u32 = self
                .threads
                .trim()
                .parse()
                .map_err(|_| "Threads must be a whole number (or leave it empty).".to_string())?;
            if parsed == 0 || parsed > 512 {
                return Err("Use between 1 and 512 threads, or leave it empty.".into());
            }
            parsed
        };

        let repo_path = self.repo_path.trim();
        if repo_path.is_empty() {
            return Err("Choose the folder you want to back up.".into());
        }
        let repo = Path::new(repo_path);
        if !repo.is_dir() {
            return Err(format!(
                "The folder `{repo_path}` does not exist. Create it first or choose another folder."
            ));
        }
        let snapshot_id = self.snapshot_id.trim();
        if snapshot_id.is_empty() {
            return Err("Enter a backup ID (snapshot ID).".into());
        }
        if !snapshot_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
        {
            return Err("The backup ID can only contain letters, numbers, dots, dashes, and underscores.".into());
        }

        let erasure_coding = self.erasure_coding.trim().to_string();
        if !erasure_coding.is_empty() {
            let valid = erasure_coding
                .split_once(':')
                .and_then(|(data, parity)| {
                    Some((data.trim().parse::<u32>().ok()?, parity.trim().parse::<u32>().ok()?))
                })
                .is_some_and(|(data, parity)| {
                    (1..=256).contains(&data) && parity >= 1 && parity <= data
                });
            if !valid {
                return Err(
                    "Erasure coding must be data:parity like 5:1 (1-256 data shards, parity between 1 and data)."
                        .into(),
                );
            }
        }

        if let Some(editing_id) = &self.editing_id {
            let original = existing
                .iter()
                .find(|task| &task.id == editing_id)
                .ok_or_else(|| "This task no longer exists.".to_string())?;
            if existing.iter().any(|task| {
                task.id != original.id
                    && task.store_id == original.store_id
                    && task.snapshot_id == snapshot_id
            }) {
                return Err(format!(
                    "Another task already uses the backup ID `{snapshot_id}` with this store."
                ));
            }
            let mut task = original.clone();
            task.name = name.to_string();
            task.repo_path = repo_path.to_string();
            task.snapshot_id = snapshot_id.to_string();
            task.tag = self.tag.trim().to_string();
            task.threads = threads;
            task.hash = self.hash;
            return Ok(task);
        }

        let store = self
            .store_idx
            .and_then(|index| stores.get(index))
            .ok_or_else(|| "Choose a store to back up to.".to_string())?;
        if existing.iter().any(|task| {
            task.store_id == store.id && task.snapshot_id == snapshot_id
        }) {
            return Err(format!(
                "Another task already uses the backup ID `{snapshot_id}` with this store."
            ));
        }

        Ok(Task {
            id: uuid::Uuid::new_v4().to_string(),
            name: name.to_string(),
            store_id: store.id.clone(),
            repo_path: repo_path.to_string(),
            snapshot_id: snapshot_id.to_string(),
            tag: self.tag.trim().to_string(),
            threads,
            hash: self.hash,
            chunk_size: CHUNK_SIZES[self.chunk_idx.min(CHUNK_SIZES.len() - 1)].to_string(),
            zstd: self.zstd,
            erasure_coding,
            imported: false,
            init_pending: true,
            setup_error: None,
            last_result: None,
        })
    }
}

fn id_segment(input: &str) -> String {
    let cleaned: String = input
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('-');
    if trimmed.is_empty() {
        "backup".to_string()
    } else {
        trimmed.to_string()
    }
}

fn hostname_slug() -> String {
    let raw = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    let short = raw.trim().split('.').next().unwrap_or("");
    id_segment(short)
}

fn folder_label(path: &Path) -> String {
    if let Some(home) = dirs::home_dir() {
        if path == home {
            return "home".to_string();
        }
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .map(id_segment)
        .unwrap_or_else(|| "backup".to_string())
}

fn unique_snapshot_id(
    base: &str,
    store_idx: Option<usize>,
    stores: &[Store],
    existing: &[Task],
    editing_id: Option<&str>,
) -> String {
    let store_id = store_idx
        .and_then(|index| stores.get(index))
        .map(|store| store.id.as_str());
    let is_used = |candidate: &str| {
        existing.iter().any(|task| {
            Some(task.id.as_str()) != editing_id
                && task.snapshot_id == candidate
                && match store_id {
                    Some(store_id) => task.store_id == store_id,
                    None => true,
                }
        })
    };
    if !is_used(base) {
        return base.to_string();
    }
    let mut suffix = 2u32;
    loop {
        let candidate = format!("{base}-{suffix}");
        if !is_used(&candidate) {
            return candidate;
        }
        suffix += 1;
    }
}

fn form_field<'a>(
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    input: impl Into<Element<'a, TaskFormMessage>>,
    helper: Option<&'a str>,
) -> Element<'a, TaskFormMessage> {
    let mut column = widget::column::with_capacity(2)
        .spacing(4)
        .push(widget::text::caption(label))
        .push(input);
    if let Some(helper) = helper {
        column = column.push(widget::text::caption(helper));
    }
    column.into()
}

pub fn view_task_form<'a>(form: &'a TaskForm, stores: &'a [Store]) -> Element<'a, TaskFormMessage> {
    use cosmic::iced::Alignment;
    let spacing = cosmic::theme::spacing();
    let editing = form.is_editing();
    let mut content = widget::column::with_capacity(16).spacing(12);

    if stores.is_empty() {
        content = content.push(error_box(fl!("task-no-stores")));
    }

    content = content.push(form_field(
        fl!("task-folder"),
        widget::row::with_capacity(2)
            .spacing(8)
            .push(
                widget::text_input("/home/you/Documents", form.repo_path.as_str())
                    .on_input(TaskFormMessage::SetRepo)
                    .width(Length::Fill),
            )
            .push(
                widget::button::standard(fl!("browse"))
                    .on_press(TaskFormMessage::BrowseRepo),
            ),
        None,
    ));

    content = content.push(form_field(
        fl!("task-name"),
        widget::text_input("home", form.name.as_str())
            .on_input(TaskFormMessage::SetName)
            .width(Length::Fill),
        None,
    ));

    content = content.push(
        widget::button::text(format!(
            "{} {}",
            if form.show_advanced { "▾" } else { "▸" },
            fl!("task-advanced")
        ))
        .on_press(TaskFormMessage::ToggleAdvanced),
    );

    if form.show_advanced {
        if editing {
            let store_name = form
                .store_idx
                .and_then(|idx| stores.get(idx))
                .map(|store| store.name.as_str())
                .unwrap_or("Unknown store");
            content = content.push(widget::text::caption(format!(
                "{}: {store_name}",
                fl!("task-store")
            )));
        } else {
            content = content.push(form_field(
                fl!("task-store"),
                widget::dropdown(
                    stores
                        .iter()
                        .map(|store| store.name.clone())
                        .collect::<Vec<_>>(),
                    form.store_idx,
                    TaskFormMessage::SetStore,
                )
                .width(Length::Fill),
                Some("The remote or local store this folder is backed up to."),
            ));
        }

        content = content.push(form_field(
            fl!("task-backup-id"),
            widget::text_input("hostname-folder", form.snapshot_id.as_str())
                .on_input(TaskFormMessage::SetSnapshot)
                .width(Length::Fill),
            Some("Auto-generated as hostname-folder from the selected folder. Customize it if needed."),
        ));

        if !editing {
            content = content.push(form_field(
                "Chunk size",
                widget::dropdown(
                    CHUNK_SIZES.to_vec(),
                    Some(form.chunk_idx.min(CHUNK_SIZES.len() - 1)),
                    TaskFormMessage::SetChunk,
                )
                .width(Length::Fill),
                Some("Average chunk size used for deduplication. 4M is a good default."),
            ));
            content = content.push(
                widget::settings::item::builder("Zstandard compression")
                    .description("Compress chunks with zstd before uploading. Requires Duplicacy 3.3 or newer.")
                    .control(widget::toggler(form.zstd).on_toggle(TaskFormMessage::SetZstd)),
            );

            let ec_enabled = !form.erasure_coding.trim().is_empty();
            content = content.push(
                widget::settings::item::builder("Erasure coding")
                    .description("Add parity shards so damaged chunks can be recovered. Enabled by default for fault tolerance.")
                    .control(
                        widget::toggler(ec_enabled)
                            .on_toggle(TaskFormMessage::SetErasureCodingEnabled),
                    ),
            );
            if ec_enabled {
                content = content.push(form_field(
                    "Erasure coding shards",
                    widget::text_input("5:1", form.erasure_coding.as_str())
                        .on_input(TaskFormMessage::SetErasureCoding)
                        .width(Length::Fill),
                    Some("data:parity shards. 5:1 (default) tolerates 1 damaged shard and uses ~20% extra space; 5:2 tolerates 2 (~40%), 8:2 uses ~25% for 2."),
                ));
            }
        }

        content = content.push(
            widget::settings::item::builder(fl!("task-hash"))
                .description("Detect changed files by content hash instead of size and timestamp.")
                .control(widget::toggler(form.hash).on_toggle(TaskFormMessage::SetHash)),
        );

        content = content.push(form_field(
            fl!("task-tag"),
            widget::text_input("Optional tag, e.g. daily", form.tag.as_str())
                .on_input(TaskFormMessage::SetTag)
                .width(Length::Fill),
            None,
        ));

        content = content.push(form_field(
            fl!("task-threads"),
            widget::text_input("Automatic", form.threads.as_str())
                .on_input(TaskFormMessage::SetThreads)
                .width(Length::Fill),
            None,
        ));
    }

    if let Some(error) = &form.error {
        content = content.push(error_box(error.as_str()));
    }

    let actions = widget::row::with_capacity(2)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(
            widget::button::suggested(if editing {
                fl!("save-changes")
            } else {
                fl!("task-create")
            })
            .on_press(TaskFormMessage::Submit),
        )
        .push(widget::button::standard(fl!("cancel")).on_press(TaskFormMessage::Cancel));
    content = content.push(actions);

    content.into()
}

#[derive(Clone, Debug)]
pub enum TaskFormMessage {
    SetName(String),
    SetStore(usize),
    SetRepo(String),
    BrowseRepo,
    SetSnapshot(String),
    SetTag(String),
    SetThreads(String),
    SetHash(bool),
    SetChunk(usize),
    SetZstd(bool),
    SetErasureCodingEnabled(bool),
    SetErasureCoding(String),
    ToggleAdvanced,
    Submit,
    Cancel,
}

#[derive(Clone, Debug)]
pub struct ScheduleForm {
    pub editing_id: Option<String>,
    pub task_idx: Option<usize>,
    pub frequency_idx: usize,
    pub time: String,
    pub weekdays: [bool; 7],
    pub enabled: bool,
    pub run_prune: bool,
    pub prune_keep: String,
    pub run_check: bool,
    pub check_files: bool,
    pub error: Option<String>,
}

impl ScheduleForm {
    pub fn new(task_count: usize) -> Self {
        Self {
            editing_id: None,
            task_idx: (task_count > 0).then_some(0),
            frequency_idx: 1,
            time: "02:00".to_string(),
            weekdays: [true; 7],
            enabled: true,
            run_prune: false,
            prune_keep: "30:365, 7:30, 1:1".to_string(),
            run_check: false,
            check_files: false,
            error: None,
        }
    }

    pub fn for_edit(schedule: &Schedule, tasks: &[Task]) -> Self {
        let task_idx = tasks.iter().position(|task| task.id == schedule.task_id);
        let frequency_idx = Frequency::ALL
            .iter()
            .position(|frequency| *frequency == schedule.frequency)
            .unwrap_or(1);
        let mut weekdays = [false; 7];
        for day in &schedule.weekdays {
            if (1..=7).contains(day) {
                weekdays[(*day - 1) as usize] = true;
            }
        }
        if schedule.weekdays.is_empty() {
            weekdays = [true; 7];
        }
        Self {
            editing_id: Some(schedule.id.clone()),
            task_idx,
            frequency_idx,
            time: schedule.time.clone(),
            weekdays,
            enabled: schedule.enabled,
            run_prune: schedule.run_prune,
            prune_keep: if schedule.prune_keep.is_empty() {
                "30:365, 7:30, 1:1".to_string()
            } else {
                schedule.prune_keep.clone()
            },
            run_check: schedule.run_check,
            check_files: schedule.check_files,
            error: None,
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing_id.is_some()
    }

    pub fn validate(
        &self,
        tasks: &[Task],
        existing: Option<&Schedule>,
    ) -> Result<Schedule, String> {
        let task = self
            .task_idx
            .and_then(|index| tasks.get(index))
            .ok_or_else(|| "Choose a task to schedule.".to_string())?;
        let frequency = Frequency::ALL
            .get(self.frequency_idx)
            .copied()
            .unwrap_or(Frequency::Daily);
        let time = if frequency == Frequency::Hourly {
            "00:00".to_string()
        } else {
            parse_time(&self.time)?;
            self.time.trim().to_string()
        };
        let weekdays = if frequency == Frequency::Weekly {
            let days: Vec<u8> = self
                .weekdays
                .iter()
                .enumerate()
                .filter_map(|(index, selected)| selected.then_some(index as u8 + 1))
                .collect();
            if days.is_empty() {
                return Err("Pick at least one day of the week.".into());
            }
            days
        } else {
            Vec::new()
        };
        let prune_keep = if self.run_prune {
            let pairs = parse_keep_pairs(&self.prune_keep)?;
            pairs
                .iter()
                .map(|(keep, days)| format!("{keep}:{days}"))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            String::new()
        };

        let mut schedule = Schedule {
            id: self
                .editing_id
                .clone()
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string()),
            task_id: task.id.clone(),
            enabled: self.enabled,
            frequency,
            time,
            weekdays,
            run_prune: self.run_prune,
            prune_keep,
            run_check: self.run_check,
            check_files: self.run_check && self.check_files,
            next_run: None,
            last_run: existing.and_then(|schedule| schedule.last_run),
        };
        schedule.next_run = compute_next_run(&schedule, chrono::Local::now());
        Ok(schedule)
    }
}

pub fn view_schedule_form<'a>(
    form: &'a ScheduleForm,
    tasks: &'a [Task],
) -> Element<'a, ScheduleFormMessage> {
    use cosmic::iced::Alignment;
    let spacing = cosmic::theme::spacing();
    let mut content = widget::column::with_capacity(16).spacing(12);

    if tasks.is_empty() {
        content = content.push(error_box(fl!("schedule-no-tasks")));
    }

    content = content.push(schedule_field(
        fl!("schedule-task"),
        widget::dropdown(
            tasks
                .iter()
                .map(|task| task.name.clone())
                .collect::<Vec<_>>(),
            form.task_idx,
            ScheduleFormMessage::SetTask,
        )
        .width(Length::Fill),
        None,
    ));

    content = content.push(schedule_field(
        fl!("schedule-frequency"),
        widget::dropdown(
            Frequency::ALL.iter().map(|f| f.label()).collect::<Vec<_>>(),
            Some(form.frequency_idx.min(Frequency::ALL.len() - 1)),
            ScheduleFormMessage::SetFrequency,
        )
        .width(Length::Fill),
        None,
    ));

    let frequency = Frequency::ALL
        .get(form.frequency_idx)
        .copied()
        .unwrap_or(Frequency::Daily);

    if frequency != Frequency::Hourly {
        content = content.push(schedule_field(
            fl!("schedule-time"),
            widget::text_input("02:00", form.time.as_str())
                .on_input(ScheduleFormMessage::SetTime)
                .width(Length::Fill),
            Some("Local time in 24-hour format (HH:MM)."),
        ));
    }

    if frequency == Frequency::Weekly {
        let mut days = widget::row::with_capacity(7).spacing(spacing.space_s);
        for (index, label) in (1u8..=7).map(weekday_label).enumerate() {
            let selected = form.weekdays[index];
            days = days.push(
                widget::Checkbox::new(selected)
                    .label(label)
                    .on_toggle(move |_| ScheduleFormMessage::ToggleWeekday(index)),
            );
        }
        content = content.push(widget::column::with_capacity(2).spacing(4).push(
            widget::text::caption(fl!("schedule-days")),
        ).push(days));
    }

    content = content.push(
        widget::settings::item::builder(fl!("schedule-enabled"))
            .description("Paused schedules are kept but will not run.")
            .control(widget::toggler(form.enabled).on_toggle(ScheduleFormMessage::SetEnabled)),
    );

    content = content.push(
        widget::settings::item::builder(fl!("schedule-backup"))
            .description("Run a backup of the selected task.")
            .control(widget::text::body(fl!("schedule-backup-always"))),
    );

    content = content.push(
        widget::settings::item::builder(fl!("schedule-run-prune"))
            .description("After backing up, remove old snapshots according to the retention rules below.")
            .control(widget::toggler(form.run_prune).on_toggle(ScheduleFormMessage::SetRunPrune)),
    );
    if form.run_prune {
        content = content.push(schedule_field(
            fl!("schedule-keep"),
            widget::text_input("30:365, 7:30, 1:1", form.prune_keep.as_str())
                .on_input(ScheduleFormMessage::SetPruneKeep)
                .width(Length::Fill),
            Some("Rules are interval:age in days, oldest age first, e.g. 30:365, 7:30, 1:1."),
        ));
    }

    content = content.push(
        widget::settings::item::builder(fl!("schedule-run-check"))
            .description("Verify the integrity of the backups after they finish.")
            .control(widget::toggler(form.run_check).on_toggle(ScheduleFormMessage::SetRunCheck)),
    );
    if form.run_check {
        content = content.push(
            widget::settings::item::builder(fl!("schedule-check-files"))
                .description("Also verify every file's content. Slower, but more thorough.")
                .control(
                    widget::toggler(form.check_files)
                        .on_toggle(ScheduleFormMessage::SetCheckFiles),
                ),
        );
    }

    if let Some(error) = &form.error {
        content = content.push(error_box(error.as_str()));
    }

    let actions = widget::row::with_capacity(2)
        .spacing(spacing.space_s)
        .align_y(Alignment::Center)
        .push(
            widget::button::suggested(if form.is_editing() {
                fl!("save-changes")
            } else {
                fl!("schedule-create")
            })
            .on_press(ScheduleFormMessage::Submit),
        )
        .push(widget::button::standard(fl!("cancel")).on_press(ScheduleFormMessage::Cancel));
    content = content.push(actions);
    content.into()
}

fn schedule_field<'a>(
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    input: impl Into<Element<'a, ScheduleFormMessage>>,
    helper: Option<&'a str>,
) -> Element<'a, ScheduleFormMessage> {
    let mut column = widget::column::with_capacity(2)
        .spacing(4)
        .push(widget::text::caption(label))
        .push(input);
    if let Some(helper) = helper {
        column = column.push(widget::text::caption(helper));
    }
    column.into()
}

#[derive(Clone, Debug)]
pub enum ScheduleFormMessage {
    SetTask(usize),
    SetFrequency(usize),
    SetTime(String),
    ToggleWeekday(usize),
    SetEnabled(bool),
    SetRunPrune(bool),
    SetPruneKeep(String),
    SetRunCheck(bool),
    SetCheckFiles(bool),
    Submit,
    Cancel,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_store() -> Store {
        Store {
            id: "store-1".into(),
            name: "Test".into(),
            storage_name: "test".into(),
            url: "/tmp/storage".into(),
            ..Default::default()
        }
    }

    #[test]
    fn home_folder_snapshot_id_uses_hostname_home() {
        let Some(home) = dirs::home_dir() else {
            return;
        };
        let stores = vec![test_store()];
        let mut form = TaskForm::new(1);
        form.repo_path = home.display().to_string();
        form.suggest_from_path(&stores, &[]);
        assert_eq!(form.name, "home");
        assert_eq!(form.snapshot_id, format!("{}-home", hostname_slug()));
    }

    #[test]
    fn regular_folder_name_is_slugified() {
        let stores = vec![test_store()];
        let mut form = TaskForm::new(1);
        form.repo_path = "/tmp/My Documents".into();
        form.suggest_from_path(&stores, &[]);
        assert_eq!(form.name, "my-documents");
        assert!(form.snapshot_id.ends_with("-my-documents"));
    }

    #[test]
    fn duplicate_folder_names_get_numeric_suffixes() {
        let stores = vec![test_store()];
        let base = format!("{}-test", hostname_slug());
        let existing = vec![Task {
            id: "t1".into(),
            store_id: "store-1".into(),
            snapshot_id: base.clone(),
            ..Default::default()
        }];
        let mut form = TaskForm::new(1);
        form.repo_path = "/tmp/a/test".into();
        form.suggest_from_path(&stores, &existing);
        assert_eq!(form.snapshot_id, format!("{base}-2"));

        let mut existing2 = existing.clone();
        existing2.push(Task {
            id: "t2".into(),
            store_id: "store-1".into(),
            snapshot_id: format!("{base}-2"),
            ..Default::default()
        });
        let mut form2 = TaskForm::new(1);
        form2.repo_path = "/tmp/b/test".into();
        form2.suggest_from_path(&stores, &existing2);
        assert_eq!(form2.snapshot_id, format!("{base}-3"));

        // Same folder name in a different store does not collide.
        let mut other_store = test_store();
        other_store.id = "store-2".into();
        let stores2 = vec![test_store(), other_store];
        let mut form3 = TaskForm::new(2);
        form3.store_idx = Some(1);
        form3.repo_path = "/tmp/a/test".into();
        form3.suggest_from_path(&stores2, &existing2);
        assert_eq!(form3.snapshot_id, base);
    }
}
