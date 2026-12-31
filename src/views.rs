//! Main pages: Stores, Tasks, Schedules, Restore, Settings.

use crate::app::{AppModel, Message};
use crate::cli;
use crate::config::{
    Schedule, Store, Task, describe_schedule, format_future, format_local_time, format_relative,
};
use crate::fl;
use crate::restore::{LoadState, RestoreMessage};
use crate::runtime;
use crate::store_form::Provider;
use cosmic::Element;
use cosmic::iced::alignment::{Horizontal, Vertical};
use cosmic::iced::{Alignment, Border, Length, widget::text_editor};
use cosmic::widget;
use std::sync::MutexGuard;

fn lock_runtime(app: &AppModel) -> MutexGuard<'_, crate::runtime::Runtime> {
    app.runtime.lock().unwrap_or_else(|poison| poison.into_inner())
}

pub fn provider_icon(provider: Provider) -> &'static str {
    match provider {
        Provider::Local => "drive-harddisk-symbolic",
        Provider::Sftp | Provider::WebDav | Provider::Samba => "network-server-symbolic",
        Provider::S3 | Provider::S3Compat | Provider::Wasabi | Provider::B2 | Provider::Storj => {
            "folder-remote-symbolic"
        }
        Provider::Dropbox | Provider::GDrive | Provider::OneDrive => "folder-cloud-symbolic",
        Provider::Custom => "folder-remote-symbolic",
    }
}

/// A warning-styled box whose text can be selected and copied.
pub fn error_box<'a, Message: Clone + 'static>(
    text: impl Into<std::borrow::Cow<'a, str>> + 'a,
) -> Element<'a, Message> {
    widget::container(
        widget::selectable_text(text)
            .width(Length::Fill)
            .size(14),
    )
    .class(cosmic::theme::Container::custom(
        cosmic::widget::warning_container,
    ))
    .padding(10)
    .width(Length::Fill)
    .into()
}

pub fn editor_style(theme: &cosmic::Theme, status: text_editor::Status) -> text_editor::Style {
    use cosmic::{theme::TextInput, widget::text_input::StyleSheet};

    let appearance = match status {
        text_editor::Status::Active => theme.active(&TextInput::Default),
        text_editor::Status::Hovered => theme.hovered(&TextInput::Default),
        text_editor::Status::Focused { .. } => theme.focused(&TextInput::Default),
        text_editor::Status::Disabled => theme.disabled(&TextInput::Default),
    };

    text_editor::Style {
        background: appearance.background,
        border: Border {
            color: appearance.border_color,
            width: appearance.border_width,
            radius: appearance.border_radius,
        },
        value: appearance
            .text_color
            .unwrap_or_else(|| theme.current_container().on.into()),
        placeholder: appearance.placeholder_color,
        selection: appearance.selected_fill,
    }
}

pub fn card<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    widget::container(content)
        .class(cosmic::theme::Container::Card)
        .padding(16)
        .width(Length::Fill)
        .into()
}

pub fn page_header(
    title: impl Into<std::borrow::Cow<'static, str>> + 'static,
    caption: impl Into<std::borrow::Cow<'static, str>> + 'static,
    action: Option<Element<'static, Message>>,
) -> Element<'static, Message> {
    let text_column = widget::column::with_capacity(2)
        .spacing(4)
        .push(widget::text::title1(title))
        .push(widget::text::body(caption))
        .width(Length::Fill);
    let mut row = widget::row::with_capacity(2)
        .spacing(16)
        .align_y(Alignment::Center)
        .push(text_column);
    if let Some(action) = action {
        row = row.push(action);
    }
    row.into()
}

fn empty_state(
    icon_name: &'static str,
    title: impl Into<std::borrow::Cow<'static, str>> + 'static,
    body: impl Into<std::borrow::Cow<'static, str>> + 'static,
    action: Option<Element<'static, Message>>,
) -> Element<'static, Message> {
    let mut content = widget::column::with_capacity(4)
        .spacing(10)
        .align_x(Alignment::Center)
        .width(Length::Fill)
        .push(widget::icon::from_name(icon_name).size(40).icon())
        .push(widget::text::title3(title))
        .push(
            widget::text::body(body)
                .align_x(Alignment::Center)
                .width(Length::Fill),
        );
    if let Some(action) = action {
        content = content.push(action);
    }
    widget::container(content)
        .class(cosmic::theme::Container::Card)
        .padding(32)
        .width(Length::Fill)
        .into()
}

fn badge<'a>(text: impl Into<std::borrow::Cow<'a, str>> + 'a) -> Element<'a, Message> {
    widget::container(widget::text::caption(text))
        .class(cosmic::theme::Container::Secondary)
        .padding([2, 8])
        .into()
}

pub fn view_stores(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8).spacing(16);
    content = content.push(page_header(
        fl!("stores-title"),
        fl!("stores-caption"),
        Some(
            widget::button::suggested(fl!("stores-add"))
                .on_press(Message::AddStore)
                .into(),
        ),
    ));

    if app.config.stores.is_empty() {
        content = content.push(empty_state(
            "drive-harddisk-symbolic",
            fl!("stores-empty-title"),
            fl!("stores-empty-body"),
            Some(
                widget::button::suggested(fl!("stores-add"))
                    .on_press(Message::AddStore)
                    .into(),
            ),
        ));
    } else {
        for store in &app.config.stores {
            content = content.push(view_store_card(app, store));
        }
        content = content.push(widget::text::caption(fl!("stores-footer-note")));
    }
    content.into()
}

fn view_store_card<'a>(app: &'a AppModel, store: &'a Store) -> Element<'a, Message> {
    let provider = Provider::from_id(&store.provider);
    let task_count = app
        .config
        .tasks
        .iter()
        .filter(|task| task.store_id == store.id)
        .count();

    let mut badges = widget::row::with_capacity(4).spacing(8).align_y(Alignment::Center);
    badges = badges.push(badge(provider.label()));
    badges = badges.push(badge(if store.encrypted {
        fl!("store-encrypted")
    } else {
        fl!("store-unencrypted")
    }));
    badges = badges.push(widget::text::caption(format!(
        "env: {}",
        store.storage_name
    )));

    let credentials = if store.credential_keys.is_empty() {
        fl!("store-no-credentials")
    } else {
        format!(
            "{}: {}",
            fl!("store-saved-credentials"),
            store.credential_keys.join(", ")
        )
    };

    let body = widget::column::with_capacity(6)
        .spacing(8)
        .push(
            widget::row::with_capacity(4)
                .spacing(12)
                .align_y(Alignment::Center)
                .push(widget::icon::from_name(provider_icon(provider)).size(28).icon())
                .push(
                    widget::column::with_capacity(2)
                        .spacing(2)
                        .width(Length::Fill)
                        .push(widget::text::title3(store.name.as_str()))
                        .push(
                            widget::selectable_text::caption(store.url.as_str())
                                .width(Length::Fill),
                        ),
                )
                .push(
                    widget::button::standard(fl!("edit"))
                        .on_press(Message::EditStore(store.id.clone())),
                )
                .push(
                    widget::button::destructive(fl!("remove"))
                        .on_press(Message::RemoveStore(store.id.clone())),
                ),
        )
        .push(badges)
        .push(widget::text::caption(credentials))
        .push(widget::text::caption(format!(
            "{} task(s) use this store",
            task_count
        )));
    card(body)
}

fn task_runtime_info(app: &AppModel, task_id: &str) -> (Option<(String, String, Option<f32>)>, bool) {
    let runtime = lock_runtime(app);
    let active = runtime.active.as_ref().and_then(|active| {
        (active.task_id.as_deref() == Some(task_id)).then(|| {
            (
                active.title.clone(),
                active.status_line.clone(),
                active.progress,
            )
        })
    });
    let queued = runtime
        .queue
        .iter()
        .any(|job| job.task_id.as_deref() == Some(task_id));
    (active, queued)
}

pub fn view_tasks(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8).spacing(16);
    content = content.push(page_header(
        fl!("tasks-title"),
        fl!("tasks-caption"),
        Some(
            widget::button::suggested(fl!("tasks-new"))
                .on_press(Message::NewTask)
                .into(),
        ),
    ));

    if app.config.stores.is_empty() {
        content = content.push(empty_state(
            "drive-harddisk-symbolic",
            fl!("tasks-need-store-title"),
            fl!("tasks-need-store-body"),
            Some(
                widget::button::suggested(fl!("stores-add"))
                    .on_press(Message::AddStore)
                    .into(),
            ),
        ));
        return content.into();
    }

    if app.config.tasks.is_empty() {
        content = content.push(empty_state(
            "document-save-symbolic",
            fl!("tasks-empty-title"),
            fl!("tasks-empty-body"),
            Some(
                widget::button::suggested(fl!("tasks-new"))
                    .on_press(Message::NewTask)
                    .into(),
            ),
        ));
        return content.into();
    }

    for task in &app.config.tasks {
        content = content.push(view_task_card(app, task));
    }
    content.into()
}

fn view_task_card<'a>(app: &'a AppModel, task: &'a Task) -> Element<'a, Message> {
    let store_name = app
        .config
        .store(&task.store_id)
        .map(|store| store.name.as_str())
        .unwrap_or("Missing store");
    let schedule = app
        .config
        .schedules
        .iter()
        .find(|schedule| schedule.task_id == task.id);
    let (active, queued) = task_runtime_info(app, &task.id);

    let mut body = widget::column::with_capacity(8).spacing(8);

    body = body.push(
        widget::row::with_capacity(3)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(
                widget::column::with_capacity(2)
                    .spacing(2)
                    .width(Length::Fill)
                    .push(widget::text::title3(task.name.as_str()))
                    .push(widget::text::caption(format!(
                        "{} · {} · {}",
                        store_name, task.repo_path, task.snapshot_id
                    ))),
            )
            .push(badge(if task.imported {
                fl!("task-imported")
            } else {
                fl!("task-managed")
            })),
    );

    if let Some(schedule) = schedule {
        body = body.push(widget::text::caption(format!(
            "Scheduled: {} · {}",
            describe_schedule(schedule),
            schedule
                .next_run
                .map(|next| format!("next {}", format_local_time(next)))
                .unwrap_or_else(|| "paused".to_string())
        )));
    }

    // Live / last status
    if let Some((title, line, progress)) = active {
        body = body.push(
            widget::row::with_capacity(3)
                .spacing(10)
                .align_y(Alignment::Center)
                .push(widget::indeterminate_circular())
                .push(
                    widget::text::body(format!("{title} — {line}"))
                        .width(Length::Fill),
                ),
        );
        let bar: Element<_> = match progress {
            Some(progress) => widget::determinate_linear(progress).into(),
            None => widget::indeterminate_linear().into(),
        };
        body = body.push(bar);
    } else if queued {
        body = body.push(widget::text::caption(fl!("task-queued")));
    } else if task.init_pending {
        body = body.push(widget::text::caption(fl!("task-setting-up")));
    } else if let Some(error) = &task.setup_error {
        body = body.push(
            widget::row::with_capacity(2)
                .spacing(10)
                .align_y(Alignment::Center)
                .push(error_box(format!("Setup failed: {error}")))
                .push(
                    widget::button::standard(fl!("task-retry-setup"))
                        .on_press(Message::RetryTaskSetup(task.id.clone())),
                ),
        );
    } else if let Some(result) = &task.last_result {
        if result.success {
            let revision = result
                .revision
                .map(|revision| format!("revision {revision}"))
                .unwrap_or_default();
            body = body.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(widget::icon::from_name("emblem-ok-symbolic").size(18).icon())
                    .push(widget::text::body(format!(
                        "Last backup succeeded {} ({})",
                        format_relative(result.finished_at),
                        revision
                    ))),
            );
        } else {
            body = body.push(error_box(format!(
                "Last backup failed {}: {}",
                format_relative(result.finished_at),
                result.summary
            )));
        }
    } else {
        body = body.push(widget::text::caption(fl!("task-no-backups")));
    }

    let mut actions = widget::row::with_capacity(8)
        .spacing(8)
        .align_y(Alignment::Center);
    let ready = !task.init_pending && task.setup_error.is_none();
    let backup_button = widget::button::suggested(fl!("task-backup-now"));
    actions = actions.push(if ready {
        backup_button.on_press(Message::BackupTask(task.id.clone()))
    } else {
        backup_button
    });
    let check_button = widget::button::standard(fl!("task-check"));
    actions = actions.push(if ready {
        check_button.on_press(Message::CheckTask(task.id.clone()))
    } else {
        check_button
    });
    let prune_button = widget::button::standard(fl!("task-prune"));
    actions = actions.push(if ready {
        prune_button.on_press(Message::PruneTask(task.id.clone()))
    } else {
        prune_button
    });
    let excludes_button = widget::button::standard(fl!("task-excludes"));
    actions = actions.push(if ready {
        excludes_button.on_press(Message::EditFilters(task.id.clone()))
    } else {
        excludes_button
    });
    actions = actions
        .push(widget::space::horizontal())
        .push(
            widget::button::text(fl!("edit"))
                .on_press(Message::EditTask(task.id.clone())),
        )
        .push(
            widget::button::text(fl!("remove"))
                .on_press(Message::RemoveTask(task.id.clone())),
        );
    body = body.push(actions);
    card(body)
}

pub fn view_schedules(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8).spacing(16);
    content = content.push(page_header(
        fl!("schedules-title"),
        fl!("schedules-caption"),
        Some(
            widget::button::suggested(fl!("schedules-new"))
                .on_press(Message::NewSchedule)
                .into(),
        ),
    ));

    if app.config.tasks.is_empty() {
        content = content.push(empty_state(
            "appointment-new-symbolic",
            fl!("schedules-need-task-title"),
            fl!("schedules-need-task-body"),
            None,
        ));
        return content.into();
    }
    if app.config.schedules.is_empty() {
        content = content.push(empty_state(
            "appointment-new-symbolic",
            fl!("schedules-empty-title"),
            fl!("schedules-empty-body"),
            Some(
                widget::button::suggested(fl!("schedules-new"))
                    .on_press(Message::NewSchedule)
                    .into(),
            ),
        ));
        return content.into();
    }

    for schedule in &app.config.schedules {
        content = content.push(view_schedule_card(app, schedule));
    }
    content = content.push(widget::text::caption(fl!("schedules-footer-note")));
    content.into()
}

fn view_schedule_card<'a>(app: &'a AppModel, schedule: &'a Schedule) -> Element<'a, Message> {
    let task = app.config.task(&schedule.task_id);
    let task_name = task
        .map(|task| task.name.as_str())
        .unwrap_or("Missing task");

    let mut actions_summary = vec!["Backup".to_string()];
    if schedule.run_prune {
        actions_summary.push(format!("Prune ({})", schedule.prune_keep));
    }
    if schedule.run_check {
        actions_summary.push(if schedule.check_files {
            "Check files".to_string()
        } else {
            "Check".to_string()
        });
    }

    let next = match schedule.next_run {
        Some(next) if schedule.enabled => format!(
            "Next run: {} ({})",
            format_local_time(next),
            format_future(next)
        ),
        _ => "Paused".to_string(),
    };
    let last = schedule
        .last_run
        .map(|last| format!(" · last run {}", format_local_time(last)))
        .unwrap_or_default();

    let body = widget::column::with_capacity(6)
        .spacing(8)
        .push(
            widget::row::with_capacity(3)
                .spacing(12)
                .align_y(Alignment::Center)
                .push(
                    widget::column::with_capacity(2)
                        .spacing(2)
                        .width(Length::Fill)
                        .push(widget::text::title3(format!(
                            "{} — {}",
                            task_name,
                            describe_schedule(schedule)
                        )))
                        .push(widget::text::caption(format!(
                            "{} · {}{}",
                            actions_summary.join(" → "),
                            next,
                            last
                        ))),
                )
                .push(
                    widget::toggler(schedule.enabled).on_toggle({
                        let id = schedule.id.clone();
                        move |value| Message::ToggleScheduleEnabled(id.clone(), value)
                    }),
                ),
        )
        .push(
            widget::row::with_capacity(4)
                .spacing(8)
                .align_y(Alignment::Center)
                .push(
                    widget::button::suggested(fl!("schedules-run-now"))
                        .on_press(Message::RunScheduleNow(schedule.id.clone())),
                )
                .push(
                    widget::button::standard(fl!("edit"))
                        .on_press(Message::EditSchedule(schedule.id.clone())),
                )
                .push(widget::space::horizontal())
                .push(
                    widget::button::text(fl!("remove"))
                        .on_press(Message::RemoveSchedule(schedule.id.clone())),
                ),
        );
    card(body)
}

pub fn view_restore(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8).spacing(16);
    content = content.push(page_header(
        fl!("restore-title"),
        fl!("restore-caption"),
        None,
    ));

    if app.config.stores.is_empty() {
        content = content.push(empty_state(
            "document-revert-symbolic",
            fl!("restore-no-stores-title"),
            fl!("restore-no-stores-body"),
            None,
        ));
        return content.into();
    }

    let selected_store_idx = app
        .restore
        .store_id
        .as_deref()
        .and_then(|id| app.config.stores.iter().position(|store| store.id == id));

    let mut selector_card = widget::column::with_capacity(6).spacing(8);
    selector_card = selector_card.push(
        widget::row::with_capacity(2)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::text::caption(fl!("restore-store")).width(Length::Fill))
            .push(
                widget::dropdown(
                    app.config
                        .stores
                        .iter()
                        .map(|store| store.name.clone())
                        .collect::<Vec<_>>(),
                    selected_store_idx,
                    |index| Message::Restore(RestoreMessage::SelectStoreIndex(index)),
                )
                .width(Length::Fixed(320.0)),
            ),
    );

    if let Some(store) = selected_store_idx.map(|index| &app.config.stores[index]) {
        match &app.restore.snapshot_ids {
            LoadState::Idle | LoadState::Loading => {
                selector_card = selector_card.push(
                    widget::row::with_capacity(2)
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(widget::indeterminate_circular())
                        .push(widget::text::body(fl!("restore-loading-backups"))),
                );
            }
            LoadState::Error(error) => {
                selector_card = selector_card.push(
                    widget::row::with_capacity(2)
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(error_box(error.as_str()))
                        .push(
                            widget::button::standard(fl!("retry")).on_press(Message::Restore(
                                RestoreMessage::RefreshStoreBackups,
                            )),
                        ),
                );
            }
            LoadState::Loaded(ids) if ids.is_empty() => {
                selector_card = selector_card
                    .push(widget::text::caption(fl!("restore-no-backups")));
            }
            LoadState::Loaded(ids) => {
                let labels: Vec<String> = ids
                    .iter()
                    .map(|id| {
                        if let Some(task) = app
                            .config
                            .tasks
                            .iter()
                            .find(|task| task.store_id == store.id && task.snapshot_id == *id)
                        {
                            if task.name != *id {
                                format!("{id} — {}", task.name)
                            } else {
                                id.clone()
                            }
                        } else {
                            id.clone()
                        }
                    })
                    .collect();
                let selected = app
                    .restore
                    .snapshot_id
                    .as_ref()
                    .and_then(|selected| ids.iter().position(|id| id == selected));
                selector_card = selector_card
                    .push(
                        widget::row::with_capacity(2)
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .push(widget::text::caption(fl!("restore-backup")).width(Length::Fill))
                            .push(
                                widget::dropdown(labels, selected, |index| {
                                    Message::Restore(RestoreMessage::SelectSnapshotIdIndex(index))
                                })
                                .width(Length::Fixed(420.0)),
                            ),
                    )
                    .push(widget::text::caption(fl!("restore-backup-hint")));
            }
        }

        if app.restore.snapshot_id.is_some() {
            match &app.restore.snapshots {
                LoadState::Idle | LoadState::Loading => {
                    selector_card = selector_card.push(
                        widget::row::with_capacity(2)
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(widget::indeterminate_circular())
                            .push(widget::text::body(fl!("restore-loading-snapshots"))),
                    );
                }
                LoadState::Error(error) => {
                    selector_card = selector_card.push(
                        widget::row::with_capacity(2)
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(error_box(error.as_str()))
                            .push(
                                widget::button::standard(fl!("retry")).on_press(
                                    Message::Restore(RestoreMessage::RefreshSnapshots),
                                ),
                            ),
                    );
                }
                LoadState::Loaded(snapshots) if snapshots.is_empty() => {
                    selector_card = selector_card.push(widget::text::caption(fl!(
                        "restore-no-snapshots"
                    )));
                }
                LoadState::Loaded(snapshots) => {
                    let selected = app.restore.selected_revision.and_then(|revision| {
                        snapshots
                            .iter()
                            .position(|snapshot| snapshot.revision == revision)
                    });
                    let labels: Vec<String> = snapshots
                        .iter()
                        .map(|snapshot| {
                            let mut label =
                                format!("Revision {} · {}", snapshot.revision, snapshot.created);
                            if !snapshot.details.is_empty() {
                                label.push_str(" · ");
                                label.push_str(&snapshot.details);
                            }
                            label
                        })
                        .collect();
                    selector_card = selector_card.push(
                        widget::row::with_capacity(2)
                            .spacing(12)
                            .align_y(Alignment::Center)
                            .push(
                                widget::text::caption(fl!("restore-snapshot"))
                                    .width(Length::Fill),
                            )
                            .push(
                                widget::dropdown(labels, selected, |index| {
                                    Message::Restore(RestoreMessage::SelectRevisionIndex(index))
                                })
                                .width(Length::Fixed(420.0)),
                            ),
                    );
                }
            }
        }
    }
    content = content.push(card(selector_card));

    if app.restore.snapshot_id.is_some() && app.restore.selected_revision.is_some() {
        content = content.push(view_restore_files(app));
        content = content.push(view_restore_destination(app));
    }

    content.into()
}

fn view_restore_files(app: &AppModel) -> Element<'_, Message> {
    let mut body = widget::column::with_capacity(8).spacing(10);
    body = body.push(widget::text::title3(fl!("restore-files-title")));

    match &app.restore.files {
        LoadState::Idle | LoadState::Loading => {
            body = body.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(widget::indeterminate_circular())
                    .push(widget::text::body(fl!("restore-loading-files"))),
            );
        }
        LoadState::Error(error) => {
            body = body.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(error_box(error.as_str()))
                    .push(
                        widget::button::standard(fl!("retry"))
                            .on_press(Message::Restore(RestoreMessage::RefreshSnapshots)),
                    ),
            );
        }
        LoadState::Loaded(files) => {
            let visible = app.restore.visible_files();
            let total_size: u64 = files.iter().map(|file| file.size).sum();
            body = body.push(
                widget::row::with_capacity(4)
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(
                        widget::text_input(
                            fl!("restore-filter-placeholder"),
                            app.restore.filter.as_str(),
                        )
                        .on_input(|value| Message::Restore(RestoreMessage::SetFilter(value)))
                        .width(Length::Fill),
                    )
                    .push(
                        widget::button::standard(fl!("restore-select-all"))
                            .on_press(Message::Restore(RestoreMessage::SelectAllVisible)),
                    )
                    .push(
                        widget::button::standard(fl!("restore-clear-selection"))
                            .on_press(Message::Restore(RestoreMessage::ClearFiles)),
                    ),
            );
            body = body.push(widget::text::caption(format!(
                "{} files · {} · {} selected",
                files.len(),
                cli::human_size(total_size),
                app.restore.selected_files.len()
            )));

            let mut list = widget::column::with_capacity(visible.len().min(500) + 1).spacing(4);
            for file in visible.iter().take(500) {
                let path = file.path.clone();
                let selected = app.restore.selected_files.contains(&path);
                list = list.push(
                    widget::row::with_capacity(4)
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(
                            widget::Checkbox::new(selected).on_toggle({
                                let path = path.clone();
                                move |_| Message::Restore(RestoreMessage::ToggleFile(path.clone()))
                            }),
                        )
                        .push(widget::text::monotext(path).width(Length::Fill))
                        .push(widget::text::caption(cli::human_size(file.size))),
                );
            }
            body = body.push(
                widget::scrollable(list)
                    .height(Length::Fixed(240.0))
                    .width(Length::Fill),
            );
            if visible.len() > 500 {
                body = body.push(widget::text::caption(format!(
                    "Showing the first 500 of {} matching files. Use the filter to narrow the list.",
                    visible.len()
                )));
            }
            body = body.push(widget::text::caption(fl!("restore-all-note")));
        }
    }
    card(body)
}

fn view_restore_destination(app: &AppModel) -> Element<'_, Message> {
    let spacing = cosmic::theme::spacing();
    let mut body = widget::column::with_capacity(10).spacing(10);
    body = body.push(widget::text::title3(fl!("restore-destination-title")));

    body = body.push(
        widget::row::with_capacity(2)
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                widget::text_input(
                    fl!("restore-destination-placeholder"),
                    app.restore.destination.as_str(),
                )
                .on_input(|value| Message::Restore(RestoreMessage::SetDestination(value)))
                .width(Length::Fill),
            )
            .push(
                widget::button::standard(fl!("browse"))
                    .on_press(Message::Restore(RestoreMessage::BrowseDestination)),
            ),
    );

    body = body.push(widget::text::caption(fl!("restore-destination-note")));

    body = body.push(
        widget::settings::item::builder(fl!("restore-overwrite"))
            .description(fl!("restore-overwrite-description"))
            .control(
                widget::toggler(app.restore.overwrite)
                    .on_toggle(|value| Message::Restore(RestoreMessage::SetOverwrite(value))),
            ),
    );
    body = body.push(
        widget::settings::item::builder(fl!("restore-delete"))
            .description(fl!("restore-delete-description"))
            .control(
                widget::toggler(app.restore.delete_extras)
                    .on_toggle(|value| Message::Restore(RestoreMessage::SetDelete(value))),
            ),
    );
    body = body.push(
        widget::settings::item::builder(fl!("restore-ignore-owner"))
            .description(fl!("restore-ignore-owner-description"))
            .control(
                widget::toggler(app.restore.ignore_owner)
                    .on_toggle(|value| Message::Restore(RestoreMessage::SetIgnoreOwner(value))),
            ),
    );
    body = body.push(
        widget::row::with_capacity(2)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::text::body(fl!("restore-threads")).width(Length::Fill))
            .push(
                widget::text_input("Automatic", app.restore.threads.as_str())
                    .on_input(|value| Message::Restore(RestoreMessage::SetThreads(value)))
                    .width(Length::Fixed(140.0)),
            ),
    );

    if let Some(error) = &app.restore.error {
        body = body.push(error_box(error.as_str()));
    }

    body = body.push(
        widget::row::with_capacity(2)
            .spacing(spacing.space_s)
            .align_y(Alignment::Center)
            .push(
                widget::button::suggested(fl!("restore-start"))
                    .on_press(Message::Restore(RestoreMessage::StartRestore)),
            )
            .push(widget::text::caption(fl!("restore-jobs-note"))),
    );
    card(body)
}

pub fn view_settings(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8).spacing(16);
    content = content.push(page_header(
        fl!("settings-title"),
        fl!("settings-caption"),
        None,
    ));

    // ---- Duplicacy CLI ----
    let mut cli_section = widget::settings::section().title(fl!("settings-cli-section"));
    let cli_status: Element<_> = match &app.cli.resolved {
        Some(resolved) => {
            let version = match (&app.cli.version, &app.cli.version_error) {
                (Some(version), _) => format!("Duplicacy CLI {version}"),
                (None, Some(error)) => format!("Duplicacy CLI (version check failed: {error})"),
                (None, None) => "Duplicacy CLI (checking version…)".to_string(),
            };
            widget::column::with_capacity(2)
                .spacing(2)
                .push(widget::text::body(version))
                .push(widget::text::caption(format!(
                    "{} — {}",
                    resolved.path.display(),
                    resolved.source.label()
                )))
                .width(Length::Fill)
                .into()
        }
        None => widget::text::body(fl!("settings-cli-missing")).into(),
    };
    cli_section = cli_section.add(
        widget::settings::item::builder(fl!("settings-cli-status"))
            .description(fl!("settings-cli-status-description"))
            .flex_control(cli_status),
    );
    let mut download_controls = widget::row::with_capacity(2)
        .spacing(10)
        .align_y(Alignment::Center);
    if app.cli_downloading {
        download_controls = download_controls
            .push(widget::indeterminate_circular())
            .push(widget::text::caption(fl!("settings-cli-downloading")));
    } else {
        download_controls = download_controls.push(
            widget::button::suggested(if app.cli.resolved.is_some() {
                fl!("settings-cli-update")
            } else {
                fl!("settings-cli-download")
            })
            .on_press(Message::DownloadCli),
        );
    }
    cli_section = cli_section.add(
        widget::settings::item::builder(fl!("settings-cli-download"))
            .description(fl!("settings-cli-download-description"))
            .control(download_controls),
    );
    if let Some(error) = &app.cli_download_error {
        cli_section = cli_section.add(error_box(error.as_str()));
    }
    cli_section = cli_section.add(
        widget::settings::item::builder(fl!("settings-cli-path"))
            .description(fl!("settings-cli-path-description"))
            .flex_control(
                widget::row::with_capacity(3)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(
                        widget::text_input(
                            fl!("settings-cli-path-placeholder"),
                            app.cli_path_input.as_str(),
                        )
                        .on_input(Message::SetCliPathInput)
                        .width(Length::Fill),
                    )
                    .push(
                        widget::button::standard(fl!("save"))
                            .on_press(Message::SaveCliPath),
                    )
                    .push(
                        widget::button::text(fl!("clear"))
                            .on_press(Message::ClearCliPath),
                    ),
            ),
    );
    content = content.push(cli_section);

    // ---- Startup & background ----
    let mut startup = widget::settings::section().title(fl!("settings-startup-section"));
    startup = startup.add(
        widget::settings::item::builder(fl!("settings-start-at-login"))
            .description(fl!("settings-start-at-login-description"))
            .control(
                widget::toggler(app.config.settings.start_at_login)
                    .on_toggle(Message::SetStartAtLogin),
            ),
    );
    if cfg!(target_os = "linux") {
        startup = startup.add(
            widget::settings::item::builder(fl!("settings-close-to-tray"))
                .description(fl!("settings-close-to-tray-description"))
                .control(
                    widget::toggler(app.config.settings.close_to_tray)
                        .on_toggle(Message::SetCloseToTray),
                ),
        );
    }
    startup = startup.add(
        widget::settings::item::builder(fl!("settings-notifications"))
            .description(fl!("settings-notifications-description"))
            .control(
                widget::toggler(app.config.settings.notifications)
                    .on_toggle(Message::SetNotifications),
            ),
    );
    content = content.push(startup);

    // ---- Data & transparency ----
    let mut data = widget::settings::section().title(fl!("settings-data-section"));
    data = data.add(
        widget::settings::item::builder(fl!("settings-secrets-file"))
            .description(crate::secrets::secrets_path_display())
            .control(
                widget::button::standard(fl!("settings-open-folder")).on_press(
                    Message::OpenPath(
                        crate::secrets::secrets_path()
                            .parent()
                            .map(|path| path.display().to_string())
                            .unwrap_or_default(),
                    ),
                ),
            ),
    );
    data = data.add(
        widget::settings::item::builder(fl!("settings-activity-log"))
            .description(runtime::log_file_path().display().to_string())
            .control(
                widget::button::standard(fl!("settings-open-log"))
                    .on_press(Message::OpenActivityLog),
            ),
    );
    data = data.add(
        widget::settings::item::builder(fl!("settings-host-keys"))
            .description(fl!("settings-host-keys-description"))
            .control(
                widget::button::standard(fl!("settings-reset-host-keys"))
                    .on_press(Message::ResetHostKeys),
            ),
    );
    data = data.add(
        widget::settings::item::builder(fl!("settings-setup-wizard"))
            .description(fl!("settings-setup-wizard-description"))
            .control(
                widget::button::standard(fl!("settings-open-wizard"))
                    .on_press(Message::OpenWelcome),
            ),
    );
    content = content.push(data);

    // ---- About ----
    let about = widget::settings::section().title(fl!("about")).add(
        widget::row::with_capacity(3)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::icon(widget::icon::from_svg_bytes(crate::welcome::LOGO_SVG)).size(48))
            .push(
                widget::column::with_capacity(2)
                    .spacing(2)
                    .width(Length::Fill)
                    .push(widget::text::body(fl!("app-title")))
                    .push(widget::text::caption(format!(
                        "Version {} · A COSMIC GUI for the Duplicacy backup CLI",
                        env!("CARGO_PKG_VERSION")
                    ))),
            )
            .push(
                widget::button::standard(fl!("about"))
                    .on_press(Message::ToggleContextPage(crate::app::ContextPage::About)),
            ),
    );
    content = content.push(about);

    content.into()
}

pub fn view_activity(app: &AppModel) -> Element<'_, Message> {
    let runtime = lock_runtime(app);
    let mut column = widget::column::with_capacity(runtime.log.len().min(500) + 4)
        .spacing(6)
        .width(Length::Fill);

    if let Some(active) = &runtime.active {
        let bar: Element<'_, Message> = match active.progress {
            Some(progress) => widget::determinate_linear(progress).into(),
            None => widget::indeterminate_linear().into(),
        };
        column = column.push(
            widget::column::with_capacity(3)
                .spacing(4)
                .push(widget::text::body(format!(
                    "{} — {}",
                    active.title, active.status_line
                )))
                .push(bar)
                .push(widget::text::caption(format!(
                    "Running for {} s · {} queued",
                    (cli::now_epoch() - active.started_at).max(0),
                    runtime.queue.len()
                ))));
        column = column.push(widget::divider::horizontal::light());
    }

    if runtime.log.is_empty() {
        column = column.push(widget::text::caption(fl!("activity-empty")));
    } else {
        for entry in runtime.log.iter().rev().take(500) {
            let text = widget::selectable_text::monotext(format!("{}  {}", entry.at, entry.text))
                .size(12.0)
                .width(Length::Fill);
            column = column.push(widget::container(text).width(Length::Fill));
        }
    }

    let header = widget::row::with_capacity(3)
        .spacing(8)
        .align_y(Alignment::Center)
        .push(
            widget::column::with_capacity(2)
                .spacing(2)
                .width(Length::Fill)
                .push(widget::text::body(fl!("activity-title")))
                .push(widget::text::caption(fl!("activity-caption"))),
        )
        .push(
            widget::button::standard(fl!("settings-open-log"))
                .on_press(Message::OpenActivityLog),
        );

    let content = widget::column::with_capacity(2)
        .spacing(12)
        .width(Length::Fill)
        .push(header)
        .push(widget::divider::horizontal::light())
        .push(widget::scrollable(column).height(Length::Fill));

    widget::container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Horizontal::Left)
        .align_y(Vertical::Top)
        .into()
}
