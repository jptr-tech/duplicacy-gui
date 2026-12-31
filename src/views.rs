//! Main pages: Stores, Tasks, Schedules, Restore, Settings.

use crate::app::{AppModel, Message};
use crate::cli;
use crate::config::{
    Schedule, Store, Task, describe_schedule, format_future, format_local_time, format_relative,
};
use crate::fl;
use crate::history::{RunRecord, RunStatus};
use crate::manage::ManageMessage;
use crate::restore::{LoadState, RestoreMessage, RestoreNode};
use crate::runtime;
use crate::store_form::Provider;
use cosmic::Element;
use cosmic::iced::alignment::{Horizontal, Vertical};
use cosmic::iced::{Alignment, Border, Color, Length, Pixels, Point, Rectangle, Size, mouse, widget::text_editor};
use cosmic::widget;
use std::f32::consts::{PI, TAU};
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

#[derive(Clone)]
struct HomeActivityDay {
    label: String,
    success: u32,
    failed: u32,
    cancelled: u32,
}

struct HomeActiveInfo {
    title: String,
    status_line: String,
    progress: Option<f32>,
    store_id: Option<String>,
}

struct HomeRunsChart {
    days: Vec<HomeActivityDay>,
}

impl<Message> cosmic::widget::canvas::Program<Message, cosmic::Theme, cosmic::Renderer>
    for HomeRunsChart
{
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<cosmic::widget::canvas::Geometry<cosmic::Renderer>> {
        let mut frame = cosmic::widget::canvas::Frame::new(renderer, bounds.size());
        let width = bounds.width.max(1.0);
        let height = bounds.height.max(1.0);
        if self.days.is_empty() {
            return vec![frame.into_geometry()];
        }
        let top = 8.0;
        let bottom = 8.0;
        let plot_height = (height - top - bottom).max(1.0);
        let baseline = height - bottom;
        let neutral: Color = theme.cosmic().palette.neutral_5.into();
        let baseline_color: Color = theme.cosmic().palette.neutral_6.into();
        frame.stroke(
            &cosmic::widget::canvas::Path::line(
                Point::new(0.0, baseline),
                Point::new(width, baseline),
            ),
            cosmic::widget::canvas::Stroke::default()
                .with_color(baseline_color)
                .with_width(1.0),
        );
        let max = self
            .days
            .iter()
            .map(|day| day.success + day.failed + day.cancelled)
            .max()
            .unwrap_or(0)
            .max(1) as f32;
        let success_color: Color = theme.cosmic().success.base.into();
        let failed_color: Color = theme.cosmic().destructive.base.into();
        let slot = width / self.days.len() as f32;
        let bar_width = (slot * 0.42).clamp(3.0, 18.0);
        for (index, day) in self.days.iter().enumerate() {
            let center_x = slot * (index as f32 + 0.5);
            let total = day.success + day.failed + day.cancelled;
            if total == 0 {
                frame.fill(
                    &cosmic::widget::canvas::Path::circle(
                        Point::new(center_x, baseline - 2.0),
                        1.5,
                    ),
                    neutral,
                );
                continue;
            }
            let mut y = baseline;
            for (count, color) in [
                (day.success, success_color),
                (day.failed, failed_color),
                (day.cancelled, neutral),
            ] {
                if count > 0 {
                    let bar_height =
                        ((count as f32 / max) * plot_height).max(3.0);
                    y -= bar_height;
                    frame.fill_rectangle(
                        Point::new(center_x - bar_width / 2.0, y),
                        Size::new(bar_width, bar_height),
                        color,
                    );
                }
            }
        }
        vec![frame.into_geometry()]
    }
}

fn run_status_color(status: RunStatus) -> Color {
    let theme = cosmic::theme::active();
    let cosmic = theme.cosmic();
    let color = match status {
        RunStatus::Success => cosmic.success.base,
        RunStatus::Failed => cosmic.destructive.base,
        RunStatus::Cancelled => cosmic.palette.neutral_5,
    };
    color.into()
}

fn run_status_label(status: RunStatus) -> String {
    match status {
        RunStatus::Success => fl!("home-runs-success"),
        RunStatus::Failed => fl!("home-runs-failed"),
        RunStatus::Cancelled => fl!("home-runs-cancelled"),
    }
}

fn home_activity_days(history: &[RunRecord]) -> Vec<HomeActivityDay> {
    use chrono::{Duration, Local, TimeZone};

    let today = Local::now().date_naive();
    let start = today - Duration::days(13);
    let mut counts: std::collections::BTreeMap<chrono::NaiveDate, (u32, u32, u32)> =
        std::collections::BTreeMap::new();
    for run in history {
        let Some(datetime) = Local.timestamp_opt(run.finished_at, 0).single() else {
            continue;
        };
        let date = datetime.date_naive();
        if date < start || date > today {
            continue;
        }
        let entry = counts.entry(date).or_default();
        match run.status {
            RunStatus::Success => entry.0 += 1,
            RunStatus::Failed => entry.1 += 1,
            RunStatus::Cancelled => entry.2 += 1,
        }
    }
    (0..14)
        .map(|offset| {
            let date = start + Duration::days(offset);
            let (success, failed, cancelled) = counts.get(&date).copied().unwrap_or_default();
            HomeActivityDay {
                label: date.format("%m/%d").to_string(),
                success,
                failed,
                cancelled,
            }
        })
        .collect()
}

fn home_base_errors(app: &AppModel, runtime_error: &Option<String>) -> Vec<(String, String)> {
    let mut errors = Vec::new();
    for task in &app.config.tasks {
        if let Some(error) = &task.setup_error {
            errors.push((
                format!("Task “{}” setup failed", task.name),
                error.clone(),
            ));
        }
    }
    for run in app
        .history
        .iter()
        .rev()
        .filter(|run| run.status == RunStatus::Failed)
        .take(4)
    {
        errors.push((
            format!("{} — {}", run.kind, run.title),
            run.detail.clone(),
        ));
    }
    for store in &app.config.stores {
        if let Some(LoadState::Error(error)) = app.usage.get(&store.id) {
            errors.push((format!("Storage usage — {}", store.name), error.clone()));
        }
    }
    if errors.is_empty() {
        if let Some(error) = runtime_error {
            errors.push(("Last job".to_string(), error.clone()));
        }
    }
    errors.truncate(5);
    errors
}

fn home_stat(label: String, value: String, detail: String) -> Element<'static, Message> {
    widget::container(
        widget::column::with_capacity(3)
            .spacing(2)
            .width(Length::Fill)
            .push(widget::text::caption(label))
            .push(widget::text::title2(value))
            .push(widget::text::caption(detail)),
    )
    .class(cosmic::theme::Container::Secondary)
    .padding(12)
    .width(Length::Fill)
    .into()
}

fn view_home_store<'a>(
    app: &'a AppModel,
    store: &'a Store,
    active_store_id: Option<&str>,
) -> Element<'a, Message> {
    let provider = Provider::from_id(&store.provider);
    let task_count = app
        .config
        .tasks
        .iter()
        .filter(|task| task.store_id == store.id)
        .count();
    let mut name_row = widget::row::with_capacity(2)
        .spacing(8)
        .align_y(Alignment::Center)
        .push(widget::text::title3(store.name.as_str()));
    if active_store_id == Some(store.id.as_str()) {
        name_row = name_row.push(badge(fl!("home-store-running")));
    }
    let info = widget::column::with_capacity(3)
        .spacing(2)
        .width(Length::Fill)
        .push(name_row)
        .push(widget::selectable_text::caption(store.url.as_str()).width(Length::Fill))
        .push(widget::text::caption(fl!(
            "home-store-tasks",
            count = task_count.to_string()
        )));

    let usage: Element<'a, Message> = match app.usage.get(&store.id) {
        Some(LoadState::Loaded(usage)) => {
            let mut detail = fl!(
                "home-store-chunks",
                chunks = usage.total_chunks.to_string()
            );
            if let Some(updated) = app.usage_updated_at.get(&store.id) {
                detail.push_str(" · ");
                detail.push_str(&fl!(
                    "usage-updated",
                    when = format_relative(*updated)
                ));
            }
            if app.usage_refreshing.contains(&store.id) {
                detail.push_str(" · ");
                detail.push_str(&fl!("home-store-refreshing"));
            }
            widget::column::with_capacity(2)
                .spacing(2)
                .align_x(Alignment::End)
                .push(widget::text::title3(cli::human_size(usage.total_chunk_bytes)))
                .push(widget::text::caption(detail))
                .into()
        }
        Some(LoadState::Error(_)) => widget::text::caption(fl!("home-store-usage-unavailable")).into(),
        Some(LoadState::Loading) | Some(LoadState::Idle) | None => {
            widget::text::caption(fl!("home-store-usage-loading")).into()
        }
    };

    widget::row::with_capacity(3)
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(
            widget::icon::from_name(provider_icon(provider))
                .size(24)
                .icon(),
        )
        .push(info)
        .push(usage)
        .into()
}

fn view_home_run(run: &RunRecord) -> Element<'_, Message> {
    let color = run_status_color(run.status);
    let title = restore_short_name(&run.title, 56);
    let detail = restore_short_name(&run.detail, 96);
    widget::row::with_capacity(4)
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(usage_color_swatch(color))
        .push(
            widget::column::with_capacity(2)
                .spacing(1)
                .width(Length::Fill)
                .push(widget::text::body(title))
                .push(widget::text::caption(detail)),
        )
        .push(
            widget::column::with_capacity(2)
                .spacing(1)
                .align_x(Alignment::End)
                .push(widget::text::caption(run_status_label(run.status)))
                .push(widget::text::caption(format!(
                    "{} · {}",
                    run.kind,
                    format_relative(run.finished_at)
                ))),
        )
        .into()
}

pub fn view_home(app: &AppModel) -> Element<'_, Message> {
    let (active_info, queued, runtime_error) = {
        let runtime = lock_runtime(app);
        let active = runtime.active.as_ref().map(|active| HomeActiveInfo {
            title: active.title.clone(),
            status_line: active.status_line.clone(),
            progress: active.progress,
            store_id: active.store_id.clone(),
        });
        (
            active,
            runtime.queue.len(),
            runtime.last_error.clone(),
        )
    };
    let errors = home_base_errors(app, &runtime_error);
    let total_used: u64 = app
        .config
        .stores
        .iter()
        .filter_map(|store| match app.usage.get(&store.id) {
            Some(LoadState::Loaded(usage)) => Some(usage.total_chunk_bytes),
            _ => None,
        })
        .sum();
    let cached_stores = app
        .config
        .stores
        .iter()
        .filter(|store| matches!(app.usage.get(&store.id), Some(LoadState::Loaded(_))))
        .count();
    let ready_tasks = app
        .config
        .tasks
        .iter()
        .filter(|task| !task.init_pending && task.setup_error.is_none())
        .count();
    let next_run = app
        .config
        .schedules
        .iter()
        .filter(|schedule| schedule.enabled)
        .filter_map(|schedule| schedule.next_run)
        .min();

    let mut content = widget::column::with_capacity(10).spacing(16);
    content = content.push(page_header(
        fl!("home-title"),
        fl!("home-caption"),
        Some(
            widget::button::standard(fl!("usage-refresh"))
                .on_press(Message::RefreshUsage)
                .into(),
        ),
    ));

    let (status_icon, status_title, status_caption) = if let Some(active) = &active_info {
        (
            "media-playback-start-symbolic",
            fl!("home-status-running"),
            format!("{} — {}", active.title, active.status_line),
        )
    } else if !errors.is_empty() {
        (
            "dialog-warning-symbolic",
            fl!("home-status-attention"),
            fl!("home-status-attention-caption", count = errors.len().to_string()),
        )
    } else if app.config.stores.is_empty() {
        (
            "go-home-symbolic",
            fl!("home-status-setup"),
            fl!("home-status-setup-caption"),
        )
    } else {
        let caption = if let Some(next) = next_run {
            format!(
                "{} {} ({})",
                fl!("home-status-next-run"),
                format_local_time(next),
                format_future(next)
            )
        } else {
            fl!("home-status-caught-up-caption")
        };
        (
            "emblem-ok-symbolic",
            fl!("home-status-caught-up"),
            caption,
        )
    };

    let mut hero = widget::column::with_capacity(6).spacing(12);
    let mut status_row = widget::row::with_capacity(4)
        .spacing(12)
        .align_y(Alignment::Center)
        .push(widget::icon::from_name(status_icon).size(32).icon())
        .push(
            widget::column::with_capacity(2)
                .spacing(2)
                .width(Length::Fill)
                .push(widget::text::title2(status_title))
                .push(widget::text::body(status_caption)),
        );
    if active_info.is_some() && queued > 0 {
        status_row = status_row.push(widget::text::caption(format!(
            "{queued} {}",
            fl!("home-queued")
        )));
    }
    hero = hero.push(status_row);
    if let Some(active) = &active_info {
        let bar: Element<_> = match active.progress {
            Some(progress) => widget::determinate_linear(progress).width(Length::Fill).into(),
            None => widget::indeterminate_linear().width(Length::Fill).into(),
        };
        hero = hero.push(bar);
    }
    let used_value = if cached_stores > 0 {
        cli::human_size(total_used)
    } else {
        "—".to_string()
    };
    hero = hero.push(
        widget::row::with_capacity(4)
            .spacing(10)
            .width(Length::Fill)
            .push(home_stat(
                fl!("home-stat-stores"),
                app.config.stores.len().to_string(),
                fl!("home-stat-stores-detail"),
            ))
            .push(home_stat(
                fl!("home-stat-tasks"),
                app.config.tasks.len().to_string(),
                fl!(
                    "home-stat-tasks-detail",
                    ready = ready_tasks.to_string()
                ),
            ))
            .push(home_stat(
                fl!("home-stat-used"),
                used_value,
                fl!(
                    "home-stat-used-detail",
                    count = cached_stores.to_string()
                ),
            ))
            .push({
                let (value, detail) = if let Some(next) = next_run {
                    let formatted = format_local_time(next);
                    let mut parts = formatted.split_whitespace();
                    let date = parts.next().unwrap_or_default().to_string();
                    let time = parts.next().unwrap_or_default().to_string();
                    (
                        time,
                        format!("{date} · {}", format_future(next)),
                    )
                } else {
                    (
                        fl!("home-stat-next-none"),
                        fl!("home-stat-next-detail-none"),
                    )
                };
                home_stat(fl!("home-stat-next"), value, detail)
            }),
    );
    content = content.push(card(hero));

    if !errors.is_empty() {
        let mut errors_col = widget::column::with_capacity(errors.len() * 2 + 1)
            .spacing(8)
            .push(widget::text::title3(fl!("home-errors-title")));
        for (title, detail) in &errors {
            errors_col = errors_col
                .push(widget::text::body(title.clone()))
                .push(error_box(detail.clone()));
        }
        content = content.push(card(errors_col));
    }

    let mut stores_col = widget::column::with_capacity(app.config.stores.len() * 2 + 1)
        .spacing(10)
        .push(
            widget::row::with_capacity(3)
                .spacing(10)
                .align_y(Alignment::Center)
                .push(
                    widget::text::title3(fl!("home-stores-title"))
                        .width(Length::Fill),
                )
                .push(widget::text::caption(fl!("home-stores-caption")))
                .push(
                    widget::button::text(fl!("home-open-stores"))
                        .on_press(Message::OpenPage(crate::app::Page::Stores)),
                ),
        );
    if app.config.stores.is_empty() {
        stores_col = stores_col.push(widget::text::caption(fl!("home-no-stores")));
    } else {
        let active_store_id = active_info
            .as_ref()
            .and_then(|active| active.store_id.as_deref());
        for (index, store) in app.config.stores.iter().enumerate() {
            if index > 0 {
                stores_col = stores_col.push(widget::divider::horizontal::light());
            }
            stores_col = stores_col.push(view_home_store(app, store, active_store_id));
        }
    }
    content = content.push(card(stores_col));

    let days = home_activity_days(&app.history);
    let runs_14: u32 = days
        .iter()
        .map(|day| day.success + day.failed + day.cancelled)
        .sum();
    let failed_14: u32 = days.iter().map(|day| day.failed).sum();
    let recent_summary: Element<'_, Message> = if runs_14 > 0 {
        widget::text::caption(fl!(
            "home-recent-summary",
            runs = runs_14.to_string(),
            failed = failed_14.to_string()
        ))
        .into()
    } else {
        widget::space::horizontal().into()
    };
    let mut runs_col = widget::column::with_capacity(8).spacing(10).push(
        widget::row::with_capacity(4)
            .spacing(10)
            .align_y(Alignment::Center)
            .push(
                widget::text::title3(fl!("home-recent-title"))
                    .width(Length::Fill),
            )
            .push(widget::text::caption(fl!("home-recent-caption")))
            .push(recent_summary)
            .push(
                widget::button::text(fl!("activity-title")).on_press(
                    Message::ToggleContextPage(crate::app::ContextPage::Activity),
                ),
            ),
    );
    if app.history.is_empty() {
        runs_col = runs_col.push(widget::text::caption(fl!("home-recent-empty")));
    } else {
        runs_col = runs_col.push(
            widget::Canvas::new(HomeRunsChart { days: days.clone() })
                .width(Length::Fill)
                .height(Length::Fixed(140.0)),
        );
        let mut labels = widget::row::with_capacity(days.len()).width(Length::Fill);
        for day in &days {
            labels = labels.push(
                widget::text::caption(day.label.clone())
                    .width(Length::FillPortion(1))
                    .align_x(Alignment::Center),
            );
        }
        runs_col = runs_col.push(labels);
        runs_col = runs_col.push(
            widget::row::with_capacity(6)
                .spacing(14)
                .align_y(Alignment::Center)
                .push(
                    widget::row::with_capacity(2)
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(usage_color_swatch(run_status_color(RunStatus::Success)))
                        .push(widget::text::caption(fl!("home-runs-success"))),
                )
                .push(
                    widget::row::with_capacity(2)
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(usage_color_swatch(run_status_color(RunStatus::Failed)))
                        .push(widget::text::caption(fl!("home-runs-failed"))),
                )
                .push(
                    widget::row::with_capacity(2)
                        .spacing(6)
                        .align_y(Alignment::Center)
                        .push(usage_color_swatch(run_status_color(RunStatus::Cancelled)))
                        .push(widget::text::caption(fl!("home-runs-cancelled"))),
                ),
        );
        runs_col = runs_col.push(widget::divider::horizontal::light());
        for (index, run) in app.history.iter().rev().take(8).enumerate() {
            if index > 0 {
                runs_col = runs_col.push(widget::divider::horizontal::light());
            }
            runs_col = runs_col.push(view_home_run(run));
        }
    }
    content = content.push(card(runs_col));

    content.into()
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
        content = content.push(view_usage_section(app));
        for store in &app.config.stores {
            content = content.push(view_store_card(app, store));
        }
        content = content.push(widget::text::caption(fl!("stores-footer-note")));
    }
    content.into()
}

const USAGE_PIE_COLORS: [[u8; 3]; 12] = [
    [64, 158, 255],
    [82, 196, 26],
    [250, 173, 20],
    [245, 34, 45],
    [114, 46, 209],
    [19, 194, 194],
    [250, 84, 28],
    [235, 47, 150],
    [38, 198, 218],
    [160, 217, 17],
    [114, 144, 240],
    [150, 115, 100],
];

fn usage_pie_color(index: usize) -> Color {
    let color = USAGE_PIE_COLORS[index % USAGE_PIE_COLORS.len()];
    Color::from_rgb8(color[0], color[1], color[2])
}

#[derive(Clone)]
struct UsagePieSlice {
    name: String,
    snapshot_id: String,
    value: u64,
    chunks: usize,
    revisions: usize,
    latest_revision: Option<u32>,
}

struct UsagePieChart {
    slices: Vec<UsagePieSlice>,
    total: u64,
}

impl UsagePieChart {
    fn pie_layout(width: f32, height: f32) -> (Point, f32) {
        let center = Point::new(width / 2.0, height / 2.0);
        let radius = ((width.min(height) / 2.0) - 16.0).max(12.0);
        (center, radius)
    }

    fn hovered_slice(&self, width: f32, height: f32, point: Point) -> Option<usize> {
        if self.total == 0 {
            return None;
        }
        let (center, radius) = Self::pie_layout(width, height);
        let dx = point.x - center.x;
        let dy = point.y - center.y;
        if dx * dx + dy * dy > radius * radius {
            return None;
        }
        let mut angle = dy.atan2(dx) + PI / 2.0;
        while angle < 0.0 {
            angle += TAU;
        }
        if angle >= TAU {
            angle -= TAU;
        }
        let fraction = angle / TAU;
        let mut accumulated = 0.0_f32;
        for (index, slice) in self.slices.iter().enumerate() {
            let share = slice.value as f32 / self.total as f32;
            if share <= 0.0 {
                continue;
            }
            if fraction >= accumulated && fraction < accumulated + share {
                return Some(index);
            }
            accumulated += share;
        }
        None
    }
}

fn pie_wedge(center: Point, radius: f32, start: f32, end: f32) -> cosmic::widget::canvas::Path {
    let segments = (((end - start).abs() * radius / 5.0).ceil() as usize).clamp(4, 120);
    cosmic::widget::canvas::Path::new(|builder| {
        builder.move_to(center);
        for step in 0..=segments {
            let fraction = step as f32 / segments as f32;
            let angle = start + (end - start) * fraction;
            builder.line_to(Point::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            ));
        }
        builder.close();
    })
}

impl<Message> cosmic::widget::canvas::Program<Message, cosmic::Theme, cosmic::Renderer>
    for UsagePieChart
{
    type State = ();

    fn update(
        &self,
        _state: &mut (),
        event: &cosmic::widget::canvas::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<cosmic::widget::canvas::Action<Message>> {
        match event {
            cosmic::widget::canvas::Event::Mouse(mouse::Event::CursorMoved { .. })
            | cosmic::widget::canvas::Event::Mouse(mouse::Event::CursorLeft) => {
                Some(cosmic::widget::canvas::Action::request_redraw())
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        _state: &(),
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        let hovered = cursor
            .position_in(bounds)
            .and_then(|point| self.hovered_slice(bounds.width, bounds.height, point))
            .is_some();
        if hovered {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _state: &(),
        renderer: &cosmic::Renderer,
        theme: &cosmic::Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<cosmic::widget::canvas::Geometry<cosmic::Renderer>> {
        let mut frame = cosmic::widget::canvas::Frame::new(renderer, bounds.size());
        let width = bounds.width.max(1.0);
        let height = bounds.height.max(1.0);
        let (center, radius) = Self::pie_layout(width, height);
        let local_cursor = cursor.position_in(bounds);
        let hovered = local_cursor.and_then(|point| self.hovered_slice(width, height, point));
        let separator: Color = theme.cosmic().background(false).base.into();

        if self.total == 0 {
            frame.fill(
                &cosmic::widget::canvas::Path::circle(center, radius),
                Color::from(theme.cosmic().palette.neutral_5),
            );
            return vec![frame.into_geometry()];
        }

        let mut start = -PI / 2.0;
        for (index, slice) in self.slices.iter().enumerate() {
            let span = slice.value as f32 / self.total as f32 * TAU;
            if span <= 0.0 {
                continue;
            }
            let slice_radius = if hovered == Some(index) {
                radius + 4.0
            } else {
                radius
            };
            let wedge = pie_wedge(center, slice_radius, start, start + span);
            frame.fill(&wedge, usage_pie_color(index));
            frame.stroke(
                &wedge,
                cosmic::widget::canvas::Stroke::default()
                    .with_color(separator)
                    .with_width(1.0),
            );
            start += span;
        }

        if let (Some(index), Some(point)) = (hovered, local_cursor) {
            let slice = &self.slices[index];
            let percent = if self.total > 0 {
                slice.value as f32 / self.total as f32 * 100.0
            } else {
                0.0
            };
            let mut lines = vec![
                restore_short_name(&slice.name, 32),
                format!("{} · {percent:.1}%", cli::human_size(slice.value)),
                format!(
                    "{} chunks · {} revisions",
                    slice.chunks, slice.revisions
                ),
            ];
            if slice.name != slice.snapshot_id {
                lines.insert(1, format!("Snapshot: {}", restore_short_name(&slice.snapshot_id, 28)));
            }
            if let Some(revision) = slice.latest_revision {
                lines.push(format!("Latest revision: {revision}"));
            }
            let tooltip_width = (width - 8.0).clamp(180.0, 238.0);
            let line_height = 16.0;
            let tooltip_height = lines.len() as f32 * line_height + 12.0;
            let x = (point.x + 14.0)
                .min(width - tooltip_width - 4.0)
                .max(4.0);
            let y = (point.y - tooltip_height / 2.0)
                .clamp(4.0, (height - tooltip_height - 4.0).max(4.0));
            let background: Color = theme.cosmic().background(false).base.into();
            let text_color: Color = theme.cosmic().background(false).on.into();
            let border_color: Color = usage_pie_color(index);
            let tooltip = cosmic::widget::canvas::Path::rounded_rectangle(
                Point::new(x, y),
                Size::new(tooltip_width, tooltip_height),
                6.0.into(),
            );
            frame.fill(&tooltip, background);
            frame.stroke(
                &tooltip,
                cosmic::widget::canvas::Stroke::default()
                    .with_color(border_color)
                    .with_width(1.5),
            );
            for (line_index, line) in lines.iter().enumerate() {
                frame.fill_text(cosmic::widget::canvas::Text {
                    content: line.clone(),
                    position: Point::new(x + 8.0, y + 6.0 + line_index as f32 * line_height),
                    color: text_color,
                    size: Pixels(12.0),
                    ..Default::default()
                });
            }
        }

        vec![frame.into_geometry()]
    }
}

fn usage_pie_slices(
    app: &AppModel,
    store: &Store,
    usage: &crate::usage::StoreUsage,
) -> Vec<UsagePieSlice> {
    usage
        .backups
        .iter()
        .map(|backup| {
            let task_name = app
                .config
                .tasks
                .iter()
                .find(|task| task.store_id == store.id && task.snapshot_id == backup.snapshot_id)
                .map(|task| task.name.clone());
            UsagePieSlice {
                name: task_name.unwrap_or_else(|| backup.snapshot_id.clone()),
                snapshot_id: backup.snapshot_id.clone(),
                value: backup.unique_chunk_bytes,
                chunks: backup.unique_chunks,
                revisions: backup.revisions.len(),
                latest_revision: backup.revisions.last().map(|revision| revision.revision),
            }
        })
        .collect()
}

fn usage_color_swatch(color: Color) -> Element<'static, Message> {
    widget::container("")
        .width(Length::Fixed(12.0))
        .height(Length::Fixed(12.0))
        .padding(0)
        .class(cosmic::theme::Container::custom(move |_| {
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(color)),
                border: cosmic::iced::Border {
                    radius: 3.0.into(),
                    ..Default::default()
                },
                ..Default::default()
            }
        }))
        .into()
}

fn view_usage_section(app: &AppModel) -> Element<'_, Message> {
    let header = widget::row::with_capacity(2)
        .spacing(12)
        .align_y(Alignment::Center)
        .push(
            widget::column::with_capacity(2)
                .spacing(2)
                .width(Length::Fill)
                .push(widget::text::title2(fl!("usage-section-title")))
                .push(widget::text::caption(fl!("usage-section-caption"))),
        )
        .push(
            widget::button::standard(fl!("usage-refresh"))
                .on_press(Message::RefreshUsage),
        );

    let mut body = widget::column::with_capacity(app.config.stores.len() * 2 + 2)
        .spacing(14)
        .push(header);
    for (index, store) in app.config.stores.iter().enumerate() {
        if index > 0 {
            body = body.push(widget::divider::horizontal::light());
        }
        body = body.push(view_store_usage(app, store));
    }
    body = body.push(widget::text::caption(fl!("usage-shared-note")));
    card(body)
}

fn view_store_usage<'a>(app: &'a AppModel, store: &'a Store) -> Element<'a, Message> {
    let mut column = widget::column::with_capacity(10)
        .spacing(10)
        .width(Length::Fill)
        .push(
            widget::row::with_capacity(2)
                .spacing(10)
                .align_y(Alignment::Center)
                .push(
                    widget::text::title3(store.name.as_str())
                        .width(Length::Fill),
                )
                .push(
                    widget::button::text(fl!("usage-refresh"))
                        .on_press(Message::RefreshStoreUsage(store.id.clone())),
                ),
        );

    match app.usage.get(&store.id) {
        None | Some(LoadState::Idle) | Some(LoadState::Loading) => {
            column = column.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(widget::indeterminate_circular())
                    .push(widget::text::caption(fl!("usage-loading"))),
            );
        }
        Some(LoadState::Error(error)) => {
            column = column.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(error_box(error.as_str()))
                    .push(
                        widget::button::standard(fl!("retry"))
                            .on_press(Message::RefreshStoreUsage(store.id.clone())),
                    ),
            );
        }
        Some(LoadState::Loaded(usage)) => {
            let mut status = String::new();
            if let Some(updated) = app.usage_updated_at.get(&store.id) {
                status.push_str(&fl!("usage-updated", when = format_relative(*updated)));
            }
            if app.usage_refreshing.contains(&store.id) {
                if !status.is_empty() {
                    status.push_str(" · ");
                }
                status.push_str(&fl!("usage-refreshing"));
            }
            if !status.is_empty() {
                column = column.push(widget::text::caption(status));
            }

            if usage.backups.is_empty() {
                column = column.push(widget::text::caption(fl!("usage-no-backups")));
            } else {
                column = column.push(
                    widget::row::with_capacity(2)
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(widget::text::heading(fl!("usage-by-backup")))
                        .push(widget::text::caption(fl!("usage-hover-hint"))),
                );
                let slices = usage_pie_slices(app, store, usage);
                let total: u64 = slices.iter().map(|slice| slice.value).sum();
                let chart = widget::Canvas::new(UsagePieChart {
                    slices: slices.clone(),
                    total,
                })
                .width(Length::Fixed(280.0))
                .height(Length::Fixed(240.0));

                let mut legend = widget::column::with_capacity(slices.len() + 1)
                    .spacing(8)
                    .width(Length::Fill);
                for (index, slice) in slices.iter().enumerate() {
                    let percent = if total > 0 {
                        slice.value as f32 / total as f32 * 100.0
                    } else {
                        0.0
                    };
                    let mut label = widget::column::with_capacity(2)
                        .spacing(1)
                        .width(Length::Fill)
                        .push(widget::text::body(restore_short_name(&slice.name, 42)));
                    if slice.name != slice.snapshot_id {
                        label = label.push(widget::text::caption(restore_short_name(
                            &slice.snapshot_id,
                            42,
                        )));
                    }
                    legend = legend.push(
                        widget::row::with_capacity(4)
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(usage_color_swatch(usage_pie_color(index)))
                            .push(label)
                            .push(
                                widget::column::with_capacity(2)
                                    .spacing(1)
                                    .align_x(Alignment::End)
                                    .push(widget::text::body(cli::human_size(slice.value)))
                                    .push(widget::text::caption(format!("{percent:.1}%"))),
                            ),
                    );
                }
                column = column.push(
                    widget::row::with_capacity(2)
                        .spacing(18)
                        .align_y(Alignment::Center)
                        .push(chart)
                        .push(legend),
                );
            }

            column = column.push(
                widget::container(
                    widget::row::with_capacity(2)
                        .spacing(12)
                        .align_y(Alignment::Center)
                        .push(
                            widget::column::with_capacity(2)
                                .spacing(2)
                                .width(Length::Fill)
                                .push(widget::text::caption(fl!("usage-total-used")))
                                .push(widget::text::title2(cli::human_size(
                                    usage.total_chunk_bytes,
                                ))),
                        )
                        .push(widget::text::caption(fl!(
                            "usage-total-used-detail",
                            chunks = usage.total_chunks.to_string(),
                            backups = usage.snapshot_count.to_string(),
                            revisions = usage.revision_count.to_string()
                        ))),
                )
                .class(cosmic::theme::Container::Secondary)
                .padding(12)
                .width(Length::Fill),
            );
        }
    }
    column.into()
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
                    widget::button::standard(fl!("manage-open"))
                        .on_press(Message::Manage(ManageMessage::Open(store.id.clone()))),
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

fn restore_selected_file_count(
    nodes: &[RestoreNode],
    selected: &std::collections::BTreeSet<String>,
    ancestor_selected: bool,
) -> usize {
    nodes
        .iter()
        .map(|node| {
            let effective = ancestor_selected || selected.contains(&node.path);
            if node.is_dir {
                restore_selected_file_count(&node.children, selected, effective)
            } else if effective {
                1
            } else {
                0
            }
        })
        .sum()
}

fn restore_path_selected(selected: &std::collections::BTreeSet<String>, path: &str) -> bool {
    if selected.contains(path) {
        return true;
    }
    for (index, byte) in path.bytes().enumerate() {
        if byte == b'/' && selected.contains(&path[..index]) {
            return true;
        }
    }
    false
}

fn restore_short_name(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        value.to_string()
    } else {
        let mut out: String = value.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn restore_tree_rows<'a>(
    nodes: &'a [RestoreNode],
    expanded: &'a std::collections::BTreeSet<String>,
    selected: &'a std::collections::BTreeSet<String>,
    ancestor_selected: bool,
    depth: usize,
) -> Element<'a, Message> {
    let mut column = widget::column::with_capacity(nodes.len())
        .spacing(2)
        .width(Length::Fill);
    for node in nodes {
        let effective = ancestor_selected || selected.contains(&node.path);
        let locked_by_parent =
            ancestor_selected && !selected.contains(&node.path);
        let mut row = widget::row::with_capacity(6)
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        if depth > 0 {
            row = row.push(
                widget::space::horizontal().width(Length::Fixed(depth as f32 * 14.0)),
            );
        }
        if node.is_dir {
            let is_expanded = expanded.contains(&node.path);
            row = row.push(
                widget::button::text(if is_expanded { "▾" } else { "▸" }).on_press(
                    Message::Restore(RestoreMessage::ToggleDir(node.path.clone())),
                ),
            );
        } else {
            row = row.push(widget::space::horizontal().width(Length::Fixed(22.0)));
        }
        let toggle = if locked_by_parent {
            None
        } else {
            Some(Message::Restore(RestoreMessage::ToggleEntry(
                node.path.clone(),
            )))
        };
        row = row.push(
            widget::Checkbox::new(effective).on_toggle_maybe(toggle.map(|message| {
                move |_| message.clone()
            })),
        );
        row = row.push(
            widget::icon::from_name(if node.is_dir {
                "folder-symbolic"
            } else {
                "text-x-generic-symbolic"
            })
            .size(18)
            .icon(),
        );
        let max_name_chars = 34usize.saturating_sub(depth * 2).max(12);
        row = row.push(
            widget::text::body(restore_short_name(&node.name, max_name_chars))
                .width(Length::Fill),
        );
        row = row.push(widget::text::caption(cli::human_size(node.size)));
        column = column.push(
            widget::container(row)
                .width(Length::Fill)
                .clip(true),
        );
        if node.is_dir && expanded.contains(&node.path) && !node.children.is_empty() {
            column = column.push(restore_tree_rows(
                &node.children,
                expanded,
                selected,
                effective,
                depth + 1,
            ));
        }
    }
    column.into()
}

fn view_restore_files(app: &AppModel) -> Element<'_, Message> {
    let mut body = widget::column::with_capacity(8).spacing(10);
    body = body.push(widget::text::title3(fl!("restore-files-title")));

    match &app.restore.tree {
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
        LoadState::Loaded(tree) => {
            let matching = tree.matching_files(&app.restore.filter);
            let selected_count = restore_selected_file_count(
                &tree.roots,
                &app.restore.selected_entries,
                false,
            );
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
                "{} files · {} · {selected_count} selected",
                tree.total_files,
                cli::human_size(tree.total_size)
            )));

            if app.restore.filter.trim().is_empty() {
                let rows = restore_tree_rows(
                    &tree.roots,
                    &app.restore.expanded_dirs,
                    &app.restore.selected_entries,
                    false,
                    0,
                );
                body = body.push(
                    widget::scrollable(rows)
                        .height(Length::Fixed(260.0))
                        .width(Length::Fill),
                );
            } else {
                let mut list =
                    widget::column::with_capacity(matching.len().min(500) + 1).spacing(2);
                for (path, size) in matching.iter().take(500) {
                    let path = path.to_string();
                    let selected_here = app.restore.selected_entries.contains(&path);
                    let effective =
                        restore_path_selected(&app.restore.selected_entries, &path);
                    let locked = effective && !selected_here;
                    let toggle = if locked {
                        None
                    } else {
                        Some(Message::Restore(RestoreMessage::ToggleEntry(path.clone())))
                    };
                    list = list.push(
                        widget::row::with_capacity(4)
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(
                                widget::Checkbox::new(effective).on_toggle_maybe(
                                    toggle.map(|message| move |_| message.clone()),
                                ),
                            )
                            .push(widget::text::monotext(path).width(Length::Fill))
                            .push(widget::text::caption(cli::human_size(*size))),
                    );
                }
                body = body.push(
                    widget::scrollable(list)
                        .height(Length::Fixed(260.0))
                        .width(Length::Fill),
                );
                if matching.len() > 500 {
                    body = body.push(widget::text::caption(format!(
                        "Showing the first 500 of {} matching files. Use the filter to narrow the list.",
                        matching.len()
                    )));
                }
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

pub fn view_store_manage(app: &AppModel) -> Element<'_, Message> {
    let state = &app.manage;
    let Some(store_id) = state.store_id.as_deref() else {
        return widget::text::body(fl!("manage-choose-backup")).into();
    };
    let Some(store) = app.config.store(store_id) else {
        return error_box(fl!("task-store-missing"));
    };

    let mut content = widget::column::with_capacity(12)
        .spacing(12)
        .width(Length::Fill)
        .push(widget::text::title3(store.name.as_str()))
        .push(widget::selectable_text::caption(store.url.as_str()).width(Length::Fill))
        .push(widget::text::caption(fl!("manage-caption")));

    match &state.backups {
        LoadState::Idle | LoadState::Loading => {
            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(widget::indeterminate_circular())
                    .push(widget::text::body(fl!("manage-loading-backups"))),
            );
            return content.into();
        }
        LoadState::Error(error) => {
            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(error_box(error.as_str()))
                    .push(
                        widget::button::standard(fl!("retry"))
                            .on_press(Message::Manage(ManageMessage::RefreshBackups)),
                    ),
            );
            return content.into();
        }
        LoadState::Loaded(ids) if ids.is_empty() => {
            content = content.push(widget::text::body(fl!("manage-no-backups")));
            return content.into();
        }
        LoadState::Loaded(ids) => {
            let selected = state
                .selected_backup
                .as_ref()
                .and_then(|selected| ids.iter().position(|id| id == selected));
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
            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(widget::text::body(fl!("manage-backups")).width(Length::Fill))
                    .push(
                        widget::dropdown(labels, selected, |index| {
                            Message::Manage(ManageMessage::SelectBackupIndex(index))
                        })
                        .width(Length::Fixed(380.0)),
                    ),
            );
        }
    }

    let Some(snapshot_id) = state.selected_backup.as_deref() else {
        return content.into();
    };

    content = content.push(widget::divider::horizontal::light());
    content = content.push(widget::text::heading(format!("Backup “{snapshot_id}”")));

    let mut revisions_ready = false;
    match &state.snapshots {
        LoadState::Idle | LoadState::Loading => {
            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(widget::indeterminate_circular())
                    .push(widget::text::body(fl!("manage-loading-revisions"))),
            );
        }
        LoadState::Error(error) => {
            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(error_box(error.as_str()))
                    .push(
                        widget::button::standard(fl!("retry")).on_press(Message::Manage(
                            ManageMessage::SelectBackup(snapshot_id.to_string()),
                        )),
                    ),
            );
        }
        LoadState::Loaded(snapshots) if snapshots.is_empty() => {
            revisions_ready = true;
            content = content.push(widget::text::body(fl!("manage-no-revisions")));
        }
        LoadState::Loaded(snapshots) => {
            revisions_ready = true;
            let latest = snapshots
                .iter()
                .map(|snapshot| snapshot.revision)
                .max()
                .unwrap_or(0);
            content = content.push(widget::text::caption(fl!(
                "manage-summary",
                count = snapshots.len().to_string(),
                latest = latest.to_string()
            )));
            let mut revisions: Vec<u32> = snapshots
                .iter()
                .map(|snapshot| snapshot.revision)
                .collect();
            revisions.sort_unstable();
            let list = revisions
                .iter()
                .rev()
                .take(8)
                .map(|revision| revision.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let list = if revisions.len() > 8 {
                format!("{list}, …")
            } else {
                list
            };
            content = content.push(widget::text::caption(fl!(
                "manage-revisions",
                list = list
            )));

            if let Some(LoadState::Loaded(usage)) = app.usage.get(&store.id) {
                if let Some(backup) = usage.backup(snapshot_id) {
                    content = content.push(widget::text::caption(fl!(
                        "manage-usage",
                        size = cli::human_size(backup.unique_chunk_bytes),
                        chunks = backup.unique_chunks.to_string()
                    )));
                }
            }
        }
    }

    if let Some(error) = &state.error {
        content = content.push(error_box(error.as_str()));
    }

    content = content
        .push(widget::divider::horizontal::light())
        .push(widget::text::heading(fl!("manage-prune-title")))
        .push(widget::text::caption(fl!("manage-prune-caption")))
        .push(
            widget::row::with_capacity(2)
                .spacing(8)
                .align_y(Alignment::Center)
                .push(
                    widget::text_input("30:365, 7:30, 1:1", state.keep.as_str())
                        .on_input(|value| Message::Manage(ManageMessage::SetKeep(value)))
                        .width(Length::Fill),
                )
                .push(
                    widget::button::suggested(fl!("task-prune"))
                        .on_press(Message::Manage(ManageMessage::Prune)),
                ),
        )
        .push(widget::divider::horizontal::light())
        .push(widget::text::heading(fl!("manage-delete-section")))
        .push(widget::text::caption(fl!("manage-delete-caption")))
        .push(
            widget::button::destructive(fl!("manage-delete-button")).on_press_maybe(
                revisions_ready.then(|| Message::Manage(ManageMessage::Delete)),
            ),
        );

    content.into()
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
        let mut active_row = widget::row::with_capacity(2)
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                widget::column::with_capacity(3)
                    .spacing(4)
                    .width(Length::Fill)
                    .push(widget::text::body(format!(
                        "{} — {}",
                        active.title, active.status_line
                    )))
                    .push(bar)
                    .push(widget::text::caption(format!(
                        "Running for {} s · {} queued",
                        (cli::now_epoch() - active.started_at).max(0),
                        runtime.queue.len()
                    ))),
            );
        if !active
            .cancel
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            let cancel_label = if active.kind == runtime::JobKind::Restore {
                fl!("restore-cancel")
            } else if active.task_id.is_some() {
                fl!("task-cancel")
            } else {
                fl!("cancel")
            };
            active_row = active_row.push(
                widget::button::destructive(cancel_label)
                    .height(Length::Fixed(24.0))
                    .padding([0, 10])
                    .on_press(Message::CancelActiveJob),
            );
        }
        column = column.push(active_row);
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
