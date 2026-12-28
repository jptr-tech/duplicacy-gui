//! Application model, messages, and update logic.

use crate::autostart;
use crate::cli::{self, CliCommand, ResolvedCli};
use crate::config::{
    APP_ID, BackupResult, Config, Schedule, Store, Task as ConfigTask, compute_next_run,
    describe_schedule, env_for_store, format_future, format_local_time, parse_keep_pairs,
    slug_storage_name,
};
use crate::fl;
use crate::forms::{self, ScheduleForm, ScheduleFormMessage, TaskForm, TaskFormMessage};
use crate::restore::{LoadState, RestoreMessage, RestoreState};
use crate::runtime::{self, JobKind, JobOutcome, LogKind, QueuedJob, Runtime};
use crate::secrets::Secrets;
use crate::store_form::{
    Provider, StoreCandidate, StoreForm, StoreFormMessage, StoreFormStep,
};
use crate::tray::{self, StatusKind, TrayState, TrayTask};
use crate::views;
use crate::welcome::{self, Welcome, WelcomeMessage, WelcomeStep};
use cosmic::Application;
use cosmic::app::Task;
use cosmic::cosmic_config::{self, CosmicConfigEntry};
use cosmic::iced::{Alignment, Length, Subscription, window};
use cosmic::prelude::*;
use cosmic::widget::{self, about::About, icon, menu, nav_bar};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct Flags {
    pub background: bool,
}

impl cosmic::app::CosmicFlags for Flags {
    type SubCommand = String;
    type Args = Vec<String>;

    fn action(&self) -> Option<&Self::SubCommand> {
        None
    }

    fn args(&self) -> Vec<&str> {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Stores,
    Tasks,
    Schedules,
    Restore,
    Settings,
}

impl Page {
    const fn position(self) -> u16 {
        match self {
            Page::Stores => 0,
            Page::Tasks => 1,
            Page::Schedules => 2,
            Page::Restore => 3,
            Page::Settings => 4,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Page::Stores => "Stores",
            Page::Tasks => "Tasks",
            Page::Schedules => "Schedules",
            Page::Restore => "Restore",
            Page::Settings => "Settings",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextPage {
    Activity,
    About,
}

impl ContextPage {
    fn title(self) -> String {
        match self {
            ContextPage::Activity => fl!("activity-title"),
            ContextPage::About => fl!("about"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    Open(ContextPage),
    Quit,
}

impl menu::Action for MenuAction {
    type Message = Message;

    fn message(&self) -> Message {
        match self {
            MenuAction::Open(page) => Message::ToggleContextPage(*page),
            MenuAction::Quit => Message::ExitRequested,
        }
    }
}

#[derive(Clone, Debug)]
pub enum FolderTarget {
    StoreUrl,
    TaskRepo,
    RestoreDest,
    ImportDest(String),
}

#[derive(Clone, Debug)]
pub enum ConfirmAction {
    RemoveStore(String),
    RemoveTask(String),
    RemoveSchedule(String),
}

#[derive(Clone, Debug)]
pub enum DialogState {
    None,
    StoreForm,
    TaskForm,
    ScheduleForm,
    Prune {
        task_id: String,
    },
    Confirm {
        title: String,
        body: String,
        confirm_label: String,
        destructive: bool,
        action: ConfirmAction,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreFormContext {
    Dialog,
    Welcome,
}

#[derive(Clone, Debug, Default)]
pub struct CliState {
    pub resolved: Option<ResolvedCli>,
    pub version: Option<String>,
    pub version_error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct StoreVerifyOutcome {
    pub candidate: Option<StoreCandidate>,
    pub info: cli::StorageInfo,
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    MenuSurface(cosmic::surface::Action<Message>),
    WindowOpened,
    WindowClosed(window::Id),
    WindowCloseRequested(window::Id),
    WindowFocused(window::Id),
    CloseWindow,
    ExitRequested,
    Tray(tray::Event),
    LaunchUrl(String),
    OpenPath(String),
    OpenActivityLog,
    ToggleContextPage(ContextPage),
    CloseContext,
    CloseToast(widget::ToastId),
    // Welcome
    Welcome(WelcomeMessage),
    // CLI
    SetCliPathInput(String),
    SaveCliPath,
    ClearCliPath,
    DownloadCli,
    CliDownloaded(Result<String, String>),
    CliVersionChecked {
        path: PathBuf,
        result: Result<String, String>,
    },
    // Stores
    StoreForm(StoreFormMessage),
    StoreFormVerified(Box<StoreVerifyOutcome>),
    AddStore,
    EditStore(String),
    RemoveStore(String),
    // Tasks
    TaskForm(TaskFormMessage),
    NewTask,
    EditTask(String),
    RemoveTask(String),
    RetryTaskSetup(String),
    BackupTask(String),
    CheckTask(String),
    PruneTask(String),
    PruneKeepInput(String),
    ConfirmPrune,
    // Schedules
    ScheduleForm(ScheduleFormMessage),
    NewSchedule,
    EditSchedule(String),
    RemoveSchedule(String),
    ToggleScheduleEnabled(String, bool),
    RunScheduleNow(String),
    // Restore
    Restore(RestoreMessage),
    // Settings
    SetStartAtLogin(bool),
    StartAtLoginApplied(Result<(), String>),
    SetCloseToTray(bool),
    SetNotifications(bool),
    OpenWelcome,
    // Misc
    FolderPicked {
        target: FolderTarget,
        path: Option<PathBuf>,
    },
    ConfirmYes,
    CancelDialog,
    // Jobs & config
    JobDone(Box<JobOutcome>),
}

pub struct AppModel {
    pub(crate) core: cosmic::Core,
    about: About,
    nav: nav_bar::Model,
    pub(crate) config: Config,
    config_handler: Option<cosmic_config::Config>,
    secrets: Secrets,
    pub(crate) runtime: Arc<Mutex<Runtime>>,
    pub(crate) cli: CliState,
    pub(crate) cli_path_input: String,
    pub(crate) cli_downloading: bool,
    pub(crate) cli_download_error: Option<String>,
    dialog: DialogState,
    pub(crate) store_form: StoreForm,
    store_form_context: StoreFormContext,
    task_form: TaskForm,
    schedule_form: ScheduleForm,
    prune_keep: String,
    prune_error: Option<String>,
    pub(crate) restore: RestoreState,
    pub(crate) welcome: Welcome,
    context_page: ContextPage,
    toasts: widget::Toasts<Message>,
    last_tray: Option<TrayState>,
}

impl cosmic::Application for AppModel {
    type Executor = cosmic::executor::Default;
    type Flags = Flags;
    type Message = Message;

    const APP_ID: &'static str = APP_ID;

    fn core(&self) -> &cosmic::Core {
        &self.core
    }

    fn core_mut(&mut self) -> &mut cosmic::Core {
        &mut self.core
    }

    fn init(core: cosmic::Core, flags: Flags) -> (Self, Task<Message>) {
        let config_handler = cosmic_config::Config::new(Self::APP_ID, Config::VERSION).ok();
        let config = match config_handler.as_ref().map(Config::get_entry) {
            Some(Ok(config)) => config,
            Some(Err((_, config))) => config,
            None => Config::default(),
        };
        let secrets = Secrets::load();
        let cli_path_input = config.settings.cli_path.clone();
        let welcome = Welcome {
            active: !config.onboarded,
            step: WelcomeStep::Intro,
            start_at_login: true,
        };

        let mut nav = nav_bar::Model::default();
        nav.insert()
            .text(fl!("nav-stores"))
            .data::<Page>(Page::Stores)
            .icon(icon::from_name("drive-harddisk-symbolic"));
        nav.insert()
            .text(fl!("nav-tasks"))
            .data::<Page>(Page::Tasks)
            .icon(icon::from_name("document-save-symbolic"));
        nav.insert()
            .text(fl!("nav-schedules"))
            .data::<Page>(Page::Schedules)
            .icon(icon::from_name("appointment-new-symbolic"));
        nav.insert()
            .text(fl!("nav-restore"))
            .data::<Page>(Page::Restore)
            .icon(icon::from_name("document-revert-symbolic"));
        nav.insert()
            .text(fl!("nav-settings"))
            .data::<Page>(Page::Settings)
            .icon(icon::from_name("emblem-system-symbolic"));
        let initial_page = if config.stores.is_empty() {
            Page::Stores
        } else {
            Page::Tasks
        };
        nav.activate_position(initial_page.position());

        let about = About::default()
            .name(fl!("app-title"))
            .comments(fl!("about-description"))
            .icon(widget::icon::from_svg_bytes(welcome::LOGO_SVG))
            .version(env!("CARGO_PKG_VERSION"))
            .license(env!("CARGO_PKG_LICENSE"))
            .links([
                ("Duplicacy", "https://duplicacy.com/"),
                (
                    "Duplicacy CLI releases",
                    "https://github.com/gilbertchen/duplicacy/releases",
                ),
            ]);

        let mut app = Self {
            core,
            about,
            nav,
            config,
            config_handler,
            secrets,
            runtime: Arc::new(Mutex::new(Runtime::default())),
            cli: CliState::default(),
            cli_path_input,
            cli_downloading: false,
            cli_download_error: None,
            dialog: DialogState::None,
            store_form: StoreForm::new(),
            store_form_context: StoreFormContext::Dialog,
            task_form: TaskForm::new(0),
            schedule_form: ScheduleForm::new(0),
            prune_keep: "7:30, 1:180".to_string(),
            prune_error: None,
            restore: RestoreState::default(),
            welcome,
            context_page: ContextPage::Activity,
            toasts: widget::Toasts::new(Message::CloseToast),
            last_tray: None,
        };

        let cli_check = app.refresh_cli();
        let open = if flags.background {
            Task::none()
        } else {
            app.open_window()
        };
        let title = app.update_title();
        (app, Task::batch([open, cli_check, title]))
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        (!self.welcome.active).then_some(&self.nav)
    }

    fn on_nav_select(&mut self, id: nav_bar::Id) -> Task<Message> {
        self.nav.activate(id);
        self.update_title()
    }

    fn header_start(&self) -> Vec<Element<'_, Message>> {
        if self.welcome.active {
            return Vec::new();
        }
        let menu_bar = menu::bar(vec![menu::Tree::with_children(
            Element::from(widget::tooltip(
                widget::button::icon(icon::from_name("open-menu-symbolic"))
                    .padding([4, 12])
                    .class(cosmic::theme::Button::MenuRoot),
                widget::text(fl!("app-menu")),
                widget::tooltip::Position::Bottom,
            )),
            menu::items(
                &HashMap::new(),
                vec![
                    menu::Item::Button(
                        fl!("activity-title"),
                        None,
                        MenuAction::Open(ContextPage::Activity),
                    ),
                    menu::Item::Button(
                        fl!("about"),
                        None,
                        MenuAction::Open(ContextPage::About),
                    ),
                    menu::Item::Button(fl!("quit"), None, MenuAction::Quit),
                ],
            ),
        )])
        .item_width(menu::ItemWidth::Uniform(240))
        .window_id_maybe(self.core.main_window_id())
        .on_surface_action(Message::MenuSurface);
        vec![menu_bar.into()]
    }

    fn header_end(&self) -> Vec<Element<'_, Message>> {
        let (symbol, text) = self.status_header();
        vec![
            widget::button::standard(format!("{symbol} {text}"))
                .on_press(Message::ToggleContextPage(ContextPage::Activity))
                .into(),
        ]
    }

    fn footer(&self) -> Option<Element<'_, Message>> {
        let runtime = self.lock_runtime();
        let active = runtime.active.as_ref()?;
        let progress: Element<_> = match active.progress {
            Some(progress) => widget::determinate_linear(progress)
                .width(Length::Fixed(140.0))
                .into(),
            None => widget::indeterminate_linear()
                .width(Length::Fixed(140.0))
                .into(),
        };
        let queued = runtime.queue.len();
        let mut row = widget::row::with_capacity(4)
            .spacing(12)
            .align_y(Alignment::Center)
            .push(widget::text::caption(format!(
                "{} — {}",
                active.title, active.status_line
            )))
            .push(widget::space::horizontal())
            .push(progress);
        if queued > 0 {
            row = row.push(widget::text::caption(format!("{queued} queued")));
        }
        Some(widget::container(row).padding([0, 16]).into())
    }

    fn context_drawer(&self) -> widget::ContextDrawer<'_, Self::Message> {
        let content: Element<_> = match self.context_page {
            ContextPage::Activity => views::view_activity(self),
            ContextPage::About => {
                widget::about(&self.about, |url| Message::LaunchUrl(url.to_string()))
            }
        };
        widget::context_drawer(content, Message::CloseContext).title(self.context_page.title())
    }

    fn dialog(&self) -> Option<Element<'_, Message>> {
        match &self.dialog {
            DialogState::None => None,
            DialogState::StoreForm => {
                let title = if self.store_form.is_editing() {
                    fl!("store-edit-title")
                } else {
                    fl!("store-add-title")
                };
                let height = match &self.store_form.step {
                    StoreFormStep::Details => 560.0,
                    StoreFormStep::Import { snapshot_ids, .. } => {
                        (220.0 + snapshot_ids.len() as f32 * 48.0).clamp(300.0, 560.0)
                    }
                };
                Some(
                    widget::dialog()
                        .title(title)
                        .icon(widget::icon(widget::icon::from_svg_bytes(welcome::LOGO_SVG)).size(32))
                        .width(Length::Fixed(620.0))
                        .control(
                            widget::scrollable(
                                crate::store_form::view(&self.store_form)
                                    .map(Message::StoreForm),
                            )
                            .height(Length::Fixed(height)),
                        )
                        .into(),
                )
            }
            DialogState::TaskForm => Some(
                widget::dialog()
                    .title(if self.task_form.is_editing() {
                        fl!("task-edit-title")
                    } else {
                        fl!("task-add-title")
                    })
                    .width(Length::Fixed(620.0))
                    .control(
                        widget::scrollable(
                            forms::view_task_form(&self.task_form, &self.config.stores)
                                .map(Message::TaskForm),
                        )
                        .height(Length::Fixed(520.0)),
                    )
                    .into(),
            ),
            DialogState::ScheduleForm => Some(
                widget::dialog()
                    .title(if self.schedule_form.is_editing() {
                        fl!("schedule-edit-title")
                    } else {
                        fl!("schedule-add-title")
                    })
                    .width(Length::Fixed(600.0))
                    .control(
                        widget::scrollable(
                            forms::view_schedule_form(&self.schedule_form, &self.config.tasks)
                                .map(Message::ScheduleForm),
                        )
                        .height(Length::Fixed(540.0)),
                    )
                    .into(),
            ),
            DialogState::Prune { task_id } => {
                let task_name = self
                    .config
                    .task(task_id)
                    .map(|task| task.name.as_str())
                    .unwrap_or("task");
                let mut content = widget::column::with_capacity(4)
                    .spacing(10)
                    .push(widget::text::body(format!(
                        "Prune snapshots for “{task_name}” with a retention policy."
                    )))
                    .push(
                        widget::text_input("7:30, 1:180", self.prune_keep.as_str())
                            .on_input(Message::PruneKeepInput)
                            .width(Length::Fill),
                    )
                    .push(widget::text::caption(
                        "Rules like 7:30 keep one snapshot every 7 days for snapshots older than 30 days. A second pass removes unreferenced chunks afterwards.",
                    ));
                if let Some(error) = &self.prune_error {
                    content = content.push(widget::warning(error.as_str()));
                }
                Some(
                    widget::dialog()
                        .title(fl!("prune-title"))
                        .width(Length::Fixed(520.0))
                        .control(content)
                        .secondary_action(
                            widget::button::standard(fl!("cancel"))
                                .on_press(Message::CancelDialog),
                        )
                        .primary_action(
                            widget::button::suggested(fl!("task-prune"))
                                .on_press(Message::ConfirmPrune),
                        )
                        .into(),
                )
            }
            DialogState::Confirm {
                title,
                body,
                confirm_label,
                destructive,
                ..
            } => {
                let primary = if *destructive {
                    widget::button::destructive(confirm_label.as_str())
                } else {
                    widget::button::suggested(confirm_label.as_str())
                };
                Some(
                    widget::dialog()
                        .title(title.as_str())
                        .width(Length::Fixed(460.0))
                        .control(widget::text::body(body.as_str()))
                        .secondary_action(
                            widget::button::standard(fl!("cancel"))
                                .on_press(Message::CancelDialog),
                        )
                        .primary_action(primary.on_press(Message::ConfirmYes))
                        .into(),
                )
            }
        }
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            cosmic::iced::time::every(Duration::from_millis(500)).map(|_| Message::Tick),
            tray::subscription().map(Message::Tray),
            cosmic::iced::window::close_requests().map(Message::WindowCloseRequested),
            cosmic::iced::event::listen_with(|event, _, id| {
                matches!(event, cosmic::iced::Event::Window(window::Event::Focused))
                    .then_some(Message::WindowFocused(id))
            }),
        ])
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        self.core
            .main_window_is(id)
            .then_some(Message::WindowClosed(id))
    }

    #[cfg(target_os = "linux")]
    fn dbus_activation(&mut self, _message: cosmic::dbus_activation::Message) -> Task<Message> {
        self.open_window()
    }

    fn view(&self) -> Element<'_, Message> {
        if self.welcome.active {
            return welcome::view(self);
        }
        let page = self
            .nav
            .active_data::<Page>()
            .copied()
            .unwrap_or(Page::Tasks);
        let content: Element<_> = match page {
            Page::Stores => views::view_stores(self),
            Page::Tasks => views::view_tasks(self),
            Page::Schedules => views::view_schedules(self),
            Page::Restore => views::view_restore(self),
            Page::Settings => views::view_settings(self),
        };
        let centered = widget::container(
            widget::container(content)
                .width(Length::Fill)
                .max_width(940.0),
        )
        .width(Length::Fill)
        .align_x(cosmic::iced::alignment::Horizontal::Center);
        let scroll = widget::scrollable(widget::container(centered).padding([20, 24]))
            .height(Length::Fill)
            .width(Length::Fill);
        if self.core.show_context() {
            scroll.into()
        } else {
            widget::toaster(&self.toasts, scroll).into()
        }
    }

    fn update(&mut self, message: Self::Message) -> Task<Message> {
        let task = match message {
            Message::Tick => self.on_tick(),
            Message::MenuSurface(action) => {
                return cosmic::task::message(cosmic::Action::Surface(action));
            }
            Message::WindowOpened => {
                if let Some(id) = self.core.main_window_id() {
                    return self.set_window_title(self.window_title(), id);
                }
                Task::none()
            }
            Message::WindowFocused(id) => {
                let _ = id;
                Task::none()
            }
            Message::WindowCloseRequested(id) => {
                if self.core.main_window_is(id) {
                    return self.update(Message::CloseWindow);
                }
                Task::none()
            }
            Message::CloseWindow => {
                if let Some(id) = self.core.main_window_id() {
                    return window::close(id);
                }
                Task::none()
            }
            Message::WindowClosed(id) => {
                if self.core.main_window_is(id) {
                    self.core.set_main_window_id(None);
                    if self.exit_on_close() {
                        return cosmic::iced::exit();
                    }
                }
                Task::none()
            }
            Message::ExitRequested => {
                return cosmic::iced::exit();
            }
            Message::Tray(event) => match event {
                tray::Event::Open => return self.open_window(),
                tray::Event::Quit => return self.update(Message::ExitRequested),
                tray::Event::Backup(task_id) => {
                    return self.update(Message::BackupTask(task_id));
                }
            },
            Message::LaunchUrl(url) => {
                let _ = open::that_detached(url);
                Task::none()
            }
            Message::OpenPath(path) => {
                if !path.is_empty() {
                    let _ = open::that_detached(path);
                }
                Task::none()
            }
            Message::OpenActivityLog => {
                let path = runtime::log_file_path();
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&path);
                let _ = open::that_detached(path);
                Task::none()
            }
            Message::ToggleContextPage(page) => {
                if self.core.show_context() && self.context_page == page {
                    self.set_show_context(false);
                } else {
                    self.context_page = page;
                    self.set_show_context(true);
                }
                Task::none()
            }
            Message::CloseContext => {
                self.set_show_context(false);
                Task::none()
            }
            Message::CloseToast(id) => {
                self.toasts.remove(id);
                Task::none()
            }
            // ---------- Welcome ----------
            Message::Welcome(message) => return self.update_welcome(message),
            // ---------- CLI ----------
            Message::SetCliPathInput(value) => {
                self.cli_path_input = value;
                Task::none()
            }
            Message::SaveCliPath => return self.save_cli_path(),
            Message::ClearCliPath => {
                self.cli_path_input.clear();
                self.config.settings.cli_path.clear();
                let save = self.save_config_toast();
                let check = self.refresh_cli();
                return Task::batch([save, check]);
            }
            Message::DownloadCli => return self.download_cli(),
            Message::CliDownloaded(result) => {
                self.cli_downloading = false;
                match result {
                    Ok(version) => {
                        self.cli_download_error = None;
                        let check = self.refresh_cli();
                        let toast = self.toast(fl!("cli-download-success", version = version.as_str()));
                        return Task::batch([check, toast]);
                    }
                    Err(error) => {
                        self.cli_download_error = Some(error.clone());
                        return self.toast(fl!("cli-download-failed", error = error.as_str()));
                    }
                }
            }
            Message::CliVersionChecked { path, result } => {
                if self
                    .cli
                    .resolved
                    .as_ref()
                    .is_some_and(|resolved| resolved.path == path)
                {
                    match result {
                        Ok(version) => {
                            self.cli.version = Some(version);
                            self.cli.version_error = None;
                        }
                        Err(error) => {
                            self.cli.version = None;
                            self.cli.version_error = Some(error);
                        }
                    }
                }
                Task::none()
            }
            // ---------- Stores ----------
            Message::StoreForm(message) => return self.update_store_form(message),
            Message::StoreFormVerified(outcome) => {
                return self.on_store_verified(*outcome);
            }
            Message::AddStore => {
                self.store_form = StoreForm::new();
                self.store_form_context = StoreFormContext::Dialog;
                self.dialog = DialogState::StoreForm;
                Task::none()
            }
            Message::EditStore(id) => {
                if let Some(store) = self.config.store(&id) {
                    self.store_form = StoreForm::for_edit(store);
                    self.store_form_context = StoreFormContext::Dialog;
                    self.dialog = DialogState::StoreForm;
                }
                Task::none()
            }
            Message::RemoveStore(id) => {
                let name = self
                    .config
                    .store(&id)
                    .map(|store| store.name.clone())
                    .unwrap_or_default();
                let used_by = self
                    .config
                    .tasks
                    .iter()
                    .filter(|task| task.store_id == id)
                    .count();
                let body = if used_by > 0 {
                    format!(
                        "“{name}” is still used by {used_by} task(s). Remove those tasks first. Backups already stored in the store are never deleted by Duplicacy GUI."
                    )
                } else {
                    format!(
                        "Remove “{name}” from Duplicacy GUI? The backups in the store itself are not touched, and you can add the store again later."
                    )
                };
                self.dialog = DialogState::Confirm {
                    title: fl!("store-remove-title"),
                    body,
                    confirm_label: fl!("remove"),
                    destructive: true,
                    action: ConfirmAction::RemoveStore(id),
                };
                Task::none()
            }
            // ---------- Tasks ----------
            Message::TaskForm(message) => return self.update_task_form(message),
            Message::NewTask => {
                if self.config.stores.is_empty() {
                    return self.toast(fl!("tasks-need-store-toast"));
                }
                self.task_form = TaskForm::new(self.config.stores.len());
                self.dialog = DialogState::TaskForm;
                Task::none()
            }
            Message::EditTask(id) => {
                if let Some(task) = self.config.task(&id) {
                    self.task_form = TaskForm::for_edit(task, &self.config.stores);
                    self.dialog = DialogState::TaskForm;
                }
                Task::none()
            }
            Message::RemoveTask(id) => {
                let name = self
                    .config
                    .task(&id)
                    .map(|task| task.name.clone())
                    .unwrap_or_default();
                let schedules = self
                    .config
                    .schedules
                    .iter()
                    .filter(|schedule| schedule.task_id == id)
                    .count();
                let body = format!(
                    "Remove the task “{name}” from Duplicacy GUI? {}The .duplicacy folder in the repo and all backups in the store are left untouched.",
                    if schedules > 0 {
                        format!("Its {schedules} schedule(s) will also be removed. ")
                    } else {
                        String::new()
                    }
                );
                self.dialog = DialogState::Confirm {
                    title: fl!("task-remove-title"),
                    body,
                    confirm_label: fl!("remove"),
                    destructive: true,
                    action: ConfirmAction::RemoveTask(id),
                };
                Task::none()
            }
            Message::RetryTaskSetup(id) => return self.retry_task_setup(&id),
            Message::BackupTask(id) => return self.start_backup(&id),
            Message::CheckTask(id) => return self.start_check(&id, false),
            Message::PruneTask(id) => {
                let default_keep = self
                    .config
                    .schedules
                    .iter()
                    .find(|schedule| schedule.task_id == id && schedule.run_prune)
                    .map(|schedule| schedule.prune_keep.clone())
                    .filter(|keep| !keep.is_empty())
                    .unwrap_or_else(|| "7:30, 1:180".to_string());
                self.prune_keep = default_keep;
                self.prune_error = None;
                self.dialog = DialogState::Prune { task_id: id };
                Task::none()
            }
            Message::PruneKeepInput(value) => {
                self.prune_keep = value;
                Task::none()
            }
            Message::ConfirmPrune => {
                if let DialogState::Prune { task_id } = self.dialog.clone() {
                    match self.jobs_prune(&task_id, &self.prune_keep) {
                        Ok(jobs) => {
                            self.dialog = DialogState::None;
                            self.prune_error = None;
                            let enqueue = self.enqueue_jobs(jobs);
                            let toast = self.toast(fl!("prune-queued"));
                            return Task::batch([enqueue, toast]);
                        }
                        Err(error) => self.prune_error = Some(error),
                    }
                }
                Task::none()
            }
            // ---------- Schedules ----------
            Message::ScheduleForm(message) => return self.update_schedule_form(message),
            Message::NewSchedule => {
                if self.config.tasks.is_empty() {
                    return self.toast(fl!("schedules-need-task-toast"));
                }
                self.schedule_form = ScheduleForm::new(self.config.tasks.len());
                self.dialog = DialogState::ScheduleForm;
                Task::none()
            }
            Message::EditSchedule(id) => {
                if let Some(schedule) = self.config.schedule(&id) {
                    self.schedule_form = ScheduleForm::for_edit(schedule, &self.config.tasks);
                    self.dialog = DialogState::ScheduleForm;
                }
                Task::none()
            }
            Message::RemoveSchedule(id) => {
                let task_name = self
                    .config
                    .schedule(&id)
                    .and_then(|schedule| self.config.task(&schedule.task_id))
                    .map(|task| task.name.clone())
                    .unwrap_or_default();
                self.dialog = DialogState::Confirm {
                    title: fl!("schedule-remove-title"),
                    body: format!(
                        "Remove the schedule for “{task_name}”? Existing backups and snapshots are not affected."
                    ),
                    confirm_label: fl!("remove"),
                    destructive: true,
                    action: ConfirmAction::RemoveSchedule(id),
                };
                Task::none()
            }
            Message::ToggleScheduleEnabled(id, enabled) => {
                let now = chrono::Local::now();
                let mut changed = false;
                if let Some(schedule) = self
                    .config
                    .schedules
                    .iter_mut()
                    .find(|schedule| schedule.id == id)
                {
                    schedule.enabled = enabled;
                    schedule.next_run = compute_next_run(schedule, now);
                    changed = true;
                }
                if changed {
                    return self.save_config_toast();
                }
                Task::none()
            }
            Message::RunScheduleNow(id) => return self.run_schedule_now(&id),
            // ---------- Restore ----------
            Message::Restore(message) => return self.update_restore(message),
            // ---------- Settings ----------
            Message::SetStartAtLogin(enabled) => {
                self.config.settings.start_at_login = enabled;
                let save = self.save_config_toast();
                let apply = cosmic::task::future(async move {
                    Message::StartAtLoginApplied(autostart::apply(enabled).await)
                });
                return Task::batch([save, apply]);
            }
            Message::StartAtLoginApplied(result) => {
                if let Err(error) = result {
                    self.config.settings.start_at_login = false;
                    let save = self.save_config_toast();
                    let toast = self.toast(fl!("start-at-login-failed", error = error.as_str()));
                    return Task::batch([save, toast]);
                }
                Task::none()
            }
            Message::SetCloseToTray(enabled) => {
                self.config.settings.close_to_tray = enabled;
                return self.save_config_toast();
            }
            Message::SetNotifications(enabled) => {
                self.config.settings.notifications = enabled;
                return self.save_config_toast();
            }
            Message::OpenWelcome => {
                self.welcome.active = true;
                self.welcome.step = WelcomeStep::Intro;
                self.welcome.start_at_login = self.config.settings.start_at_login;
                self.store_form = StoreForm::new();
                self.dialog = DialogState::None;
                return self.update_title();
            }
            // ---------- Misc ----------
            Message::FolderPicked { target, path } => {
                if let Some(path) = path {
                    let value = path.display().to_string();
                    match target {
                        FolderTarget::StoreUrl => {
                            self.store_form.url = value;
                        }
                        FolderTarget::TaskRepo => {
                            self.task_form.repo_path = value;
                            self.task_form.suggest_from_path();
                        }
                        FolderTarget::RestoreDest => {
                            self.restore.destination = value;
                        }
                        FolderTarget::ImportDest(id) => {
                            self.store_form.set_import_destination(&id, value);
                        }
                    }
                }
                Task::none()
            }
            Message::ConfirmYes => {
                let dialog = std::mem::replace(&mut self.dialog, DialogState::None);
                if let DialogState::Confirm { action, .. } = dialog {
                    return self.confirm_action(action);
                }
                Task::none()
            }
            Message::CancelDialog => {
                self.dialog = DialogState::None;
                self.prune_error = None;
                Task::none()
            }
            Message::JobDone(outcome) => return self.on_job_done(*outcome),
        };
        task
    }
}

impl AppModel {
    fn lock_runtime(&self) -> std::sync::MutexGuard<'_, Runtime> {
        self.runtime
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn toast(&mut self, message: impl Into<String>) -> Task<Message> {
        self.toasts
            .push(widget::Toast::new(message))
            .map(cosmic::action::app)
    }

    fn save_config(&mut self) -> Result<(), String> {
        if let Some(handler) = &self.config_handler {
            self.config
                .write_entry(handler)
                .map_err(|error| error.to_string())
        } else {
            Ok(())
        }
    }

    fn save_config_toast(&mut self) -> Task<Message> {
        match self.save_config() {
            Ok(()) => Task::none(),
            Err(error) => self.toast(format!("Could not save settings: {error}")),
        }
    }

    fn notify(&self, title: &str, body: &str) {
        if !self.config.settings.notifications {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            let _ = notify_rust::Notification::new()
                .summary(title)
                .body(body)
                .icon("tech.jptr.duplicacy-gui")
                .appname("Duplicacy GUI")
                .show();
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (title, body);
        }
    }

    fn exit_on_close(&self) -> bool {
        if cfg!(target_os = "linux") {
            !self.config.settings.close_to_tray
        } else {
            true
        }
    }

    fn window_title(&self) -> String {
        if self.welcome.active {
            return format!("{} — {}", fl!("app-title"), fl!("welcome-title"));
        }
        let page = self
            .nav
            .active_data::<Page>()
            .map(|page| page.title())
            .unwrap_or("Tasks");
        format!("{} — {}", fl!("app-title"), page)
    }

    fn update_title(&mut self) -> Task<Message> {
        let title = self.window_title();
        if let Some(id) = self.core.main_window_id() {
            return self.set_window_title(title, id);
        }
        Task::none()
    }

    fn open_window(&mut self) -> Task<Message> {
        if let Some(id) = self.core.main_window_id() {
            return window::gain_focus(id);
        }
        let settings = window::Settings {
            size: cosmic::iced::Size::new(1100.0, 780.0),
            min_size: Some(cosmic::iced::Size::new(720.0, 520.0)),
            decorations: false,
            transparent: true,
            exit_on_close_request: false,
            #[cfg(target_os = "linux")]
            platform_specific: window::settings::PlatformSpecific {
                application_id: APP_ID.to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (id, open) = window::open(settings);
        self.core.set_main_window_id(Some(id));
        Task::batch([
            open.map(|_| Message::WindowOpened.into()),
            self.update_title(),
        ])
    }

    fn refresh_cli(&mut self) -> Task<Message> {
        let resolved = cli::resolve_cli(&self.config.settings.cli_path);
        self.cli = CliState {
            resolved: resolved.clone(),
            version: None,
            version_error: None,
        };
        match resolved {
            Some(resolved) => {
                let path = resolved.path.clone();
                cosmic::task::future(async move {
                    let result = cli::probe_version(&path).await;
                    Message::CliVersionChecked { path, result }
                })
            }
            None => Task::none(),
        }
    }

    fn save_cli_path(&mut self) -> Task<Message> {
        let path = self.cli_path_input.trim().to_string();
        if path.is_empty() {
            return self.update(Message::ClearCliPath);
        }
        let path_buf = PathBuf::from(&path);
        if !path_buf.is_file() {
            return self.toast(fl!("settings-cli-path-missing"));
        }
        self.config.settings.cli_path = path;
        let save = self.save_config_toast();
        let check = self.refresh_cli();
        Task::batch([save, check])
    }

    fn download_cli(&mut self) -> Task<Message> {
        if self.cli_downloading {
            return Task::none();
        }
        self.cli_downloading = true;
        self.cli_download_error = None;
        let rt = self.runtime.clone();
        cosmic::task::future(async move {
            runtime::log_line(
                &rt,
                LogKind::Info,
                "Downloading the latest Duplicacy CLI release from GitHub…",
            );
            let result = async {
                let asset = cli::fetch_latest_release().await?;
                runtime::log_line(
                    &rt,
                    LogKind::Info,
                    format!("Fetching {} from GitHub", asset.name),
                );
                let path = cli::download_and_install(&asset).await?;
                let version = cli::probe_version(&path).await?;
                let _ = version;
                runtime::log_line(
                    &rt,
                    LogKind::Success,
                    format!("✓ Installed Duplicacy CLI {} at {}", asset.version, path.display()),
                );
                Ok(version)
            }
            .await;
            if let Err(error) = &result {
                runtime::log_line(&rt, LogKind::Error, format!("✗ CLI download failed: {error}"));
            }
            Message::CliDownloaded(result)
        })
    }

    fn status_header(&self) -> (&'static str, String) {
        let runtime = self.lock_runtime();
        if let Some(active) = &runtime.active {
            return ("◌", active.title.clone());
        }
        if runtime.last_error.is_some() {
            return ("⚠", fl!("status-error"));
        }
        if self.config.stores.is_empty() || !self.config.onboarded {
            return ("○", fl!("status-setup"));
        }
        ("●", fl!("status-idle"))
    }

    fn build_tray_state(&self) -> TrayState {
        let runtime = self.lock_runtime();
        let tasks: Vec<TrayTask> = self
            .config
            .tasks
            .iter()
            .filter(|task| !task.init_pending && task.setup_error.is_none())
            .map(|task| TrayTask {
                id: task.id.clone(),
                name: task.name.clone(),
            })
            .collect();

        if let Some(active) = &runtime.active {
            let kind_label = match active.kind {
                JobKind::Backup => "Backing up",
                JobKind::Prune { .. } => "Pruning",
                JobKind::Check => "Checking",
                JobKind::Restore => "Restoring",
                JobKind::InitTask => "Setting up",
            };
            return TrayState {
                status: StatusKind::Busy,
                status_text: format!("{kind_label}: {}", active.title),
                detail: truncate(&active.status_line, 120),
                tasks,
            };
        }
        if let Some(error) = &runtime.last_error {
            return TrayState {
                status: StatusKind::Error,
                status_text: "Last job failed".to_string(),
                detail: truncate(error, 160),
                tasks,
            };
        }
        if self.config.stores.is_empty() || !self.config.onboarded {
            return TrayState {
                status: StatusKind::Setup,
                status_text: "Not set up yet".to_string(),
                detail: "Add a store to start backing up".to_string(),
                tasks,
            };
        }
        let next = self
            .config
            .schedules
            .iter()
            .filter(|schedule| schedule.enabled)
            .filter_map(|schedule| schedule.next_run)
            .min();
        let detail = match next {
            Some(next) => format!(
                "Next run: {} ({})",
                format_local_time(next),
                format_future(next)
            ),
            None if self.config.tasks.is_empty() => "No backup tasks yet".to_string(),
            None => "No schedules configured".to_string(),
        };
        TrayState {
            status: StatusKind::Idle,
            status_text: "Idle — ready".to_string(),
            detail,
            tasks,
        }
    }

    fn on_tick(&mut self) -> Task<Message> {
        // Update the tray indicator if the summary changed.
        let tray_state = self.build_tray_state();
        if self.last_tray.as_ref() != Some(&tray_state) {
            tray::set_state(tray_state.clone());
            self.last_tray = Some(tray_state);
        }

        // Run any schedules that are due.
        let now = chrono::Local::now();
        let now_epoch = now.timestamp();
        let due_ids: Vec<String> = self
            .config
            .schedules
            .iter()
            .filter(|schedule| {
                schedule.enabled && schedule.next_run.is_some_and(|next| next <= now_epoch)
            })
            .map(|schedule| schedule.id.clone())
            .collect();

        if due_ids.is_empty() {
            return Task::none();
        }
        if self.cli.resolved.is_none() {
            return Task::none();
        }

        let mut jobs = Vec::new();
        let mut changed = false;
        for id in due_ids {
            let Some(schedule) = self.config.schedule(&id).cloned() else {
                continue;
            };
            match self.schedule_chain_jobs(&schedule) {
                Ok(mut chain) => {
                    jobs.append(&mut chain);
                }
                Err(error) => {
                    runtime::log_line(
                        &self.runtime,
                        LogKind::Error,
                        format!("✗ Schedule “{}” could not start: {error}", describe_schedule(&schedule)),
                    );
                }
            }
            if let Some(schedule) = self
                .config
                .schedules
                .iter_mut()
                .find(|schedule| schedule.id == id)
            {
                schedule.last_run = Some(now_epoch);
                schedule.next_run = compute_next_run(schedule, now);
                changed = true;
            }
        }
        let save = if changed {
            self.save_config_toast()
        } else {
            Task::none()
        };
        let enqueue = self.enqueue_jobs(jobs);
        Task::batch([save, enqueue])
    }

    // ------------------------------------------------------------------
    // Welcome
    // ------------------------------------------------------------------

    fn update_welcome(&mut self, message: WelcomeMessage) -> Task<Message> {
        match message {
            WelcomeMessage::Start => {
                self.welcome.step = WelcomeStep::Store;
                self.welcome.active = true;
                self.store_form = StoreForm::new();
                self.store_form_context = StoreFormContext::Welcome;
                return self.update_title();
            }
            WelcomeMessage::ToggleAutostart(value) => {
                self.welcome.start_at_login = value;
            }
            WelcomeMessage::Finish => {
                let want_autostart = self.welcome.start_at_login;
                self.config.settings.start_at_login = want_autostart;
                self.config.onboarded = true;
                self.welcome.active = false;
                let page = if self.config.tasks.is_empty() {
                    Page::Stores
                } else {
                    Page::Tasks
                };
                self.nav.activate_position(page.position());
                let save = self.save_config_toast();
                let title = self.update_title();
                let apply = cosmic::task::future(async move {
                    Message::StartAtLoginApplied(autostart::apply(want_autostart).await)
                });
                return Task::batch([save, title, apply]);
            }
        }
        Task::none()
    }

    // ------------------------------------------------------------------
    // Store form
    // ------------------------------------------------------------------

    fn update_store_form(&mut self, message: StoreFormMessage) -> Task<Message> {
        let task = match message {
            StoreFormMessage::SetProvider(index) => {
                if let Some(provider) = Provider::ALL.get(index) {
                    self.store_form.provider = *provider;
                    self.store_form.error = None;
                    self.store_form.allow_save_anyway = false;
                    let keys: Vec<String> = provider
                        .cred_fields()
                        .iter()
                        .map(|field| field.key.to_string())
                        .collect();
                    self.store_form
                        .cred_values
                        .retain(|key, _| keys.contains(key));
                }
                Task::none()
            }
            StoreFormMessage::SetName(value) => {
                self.store_form.name = value;
                if !self.store_form.storage_name_touched {
                    self.store_form.storage_name = slug_storage_name(&self.store_form.name);
                }
                Task::none()
            }
            StoreFormMessage::SetStorageName(value) => {
                self.store_form.storage_name = value;
                self.store_form.storage_name_touched = true;
                Task::none()
            }
            StoreFormMessage::SetUrl(value) => {
                self.store_form.url = value;
                Task::none()
            }
            StoreFormMessage::SetCred(key, value) => {
                self.store_form.cred_values.insert(key, value);
                Task::none()
            }
            StoreFormMessage::SetEncrypted(value) => {
                self.store_form.encrypted = value;
                if !value {
                    self.store_form.password.clear();
                    self.store_form.password_confirm.clear();
                }
                Task::none()
            }
            StoreFormMessage::SetPassword(value) => {
                self.store_form.password = value;
                Task::none()
            }
            StoreFormMessage::SetPasswordConfirm(value) => {
                self.store_form.password_confirm = value;
                Task::none()
            }
            StoreFormMessage::BrowseUrl => {
                Self::pick_folder(FolderTarget::StoreUrl, fl!("store-choose-folder"))
            }
            StoreFormMessage::Verify | StoreFormMessage::SaveAnyway => {
                if self.store_form.verifying {
                    return Task::none();
                }
                let existing_stores = self.config.stores.clone();
                let existing_secrets = self
                    .store_form
                    .editing_id
                    .as_ref()
                    .map(|id| self.secrets.get(id))
                    .unwrap_or_default();
                let candidate = match self.store_form.validate(&existing_stores, &existing_secrets) {
                    Ok(candidate) => candidate,
                    Err(error) => {
                        self.store_form.error = Some(error);
                        self.store_form.allow_save_anyway = false;
                        return Task::none();
                    }
                };
                if matches!(message, StoreFormMessage::SaveAnyway) {
                    return self.commit_store(candidate, None);
                }
                let Some(resolved) = &self.cli.resolved else {
                    self.store_form.error = Some(fl!("store-need-cli"));
                    return Task::none();
                };
                if candidate.store.provider == Provider::Local.id() {
                    if let Err(error) = std::fs::create_dir_all(&candidate.store.url) {
                        self.store_form.error = Some(format!(
                            "Could not create {}: {error}",
                            candidate.store.url
                        ));
                        return Task::none();
                    }
                }
                self.store_form.verifying = true;
                self.store_form.error = None;
                self.store_form.allow_save_anyway = false;
                let program = resolved.path.clone();
                let rt = self.runtime.clone();
                cosmic::task::future(async move {
                    let cmd = CliCommand {
                        program,
                        args: vec![
                            "-background".to_string(),
                            "info".to_string(),
                            "-storage-name".to_string(),
                            candidate.store.storage_name.clone(),
                            candidate.store.url.clone(),
                        ],
                        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                        env: env_for_store(&candidate.store, &candidate.creds),
                    };
                    let result = runtime::run_adhoc(&cmd, rt, "Verify store").await;
                    let info = cli::parse_storage_info(&result);
                    Message::StoreFormVerified(Box::new(StoreVerifyOutcome {
                        candidate: Some(candidate),
                        info,
                        error: None,
                    }))
                })
            }
            StoreFormMessage::Cancel => {
                self.store_form = StoreForm::new();
                if self.store_form_context == StoreFormContext::Welcome {
                    self.welcome.step = WelcomeStep::Intro;
                } else {
                    self.dialog = DialogState::None;
                }
                return self.update_title();
            }
            StoreFormMessage::ImportToggle(id) => {
                self.store_form.toggle_import(&id);
                Task::none()
            }
            StoreFormMessage::ImportDestination(id, value) => {
                self.store_form.set_import_destination(&id, value);
                Task::none()
            }
            StoreFormMessage::ImportBrowse(id) => Self::pick_folder(
                FolderTarget::ImportDest(id),
                fl!("store-import-choose-folder"),
            ),
            StoreFormMessage::ImportConfirm => {
                match self.store_form.selected_imports() {
                    Ok((candidate, imports)) => return self.commit_store(candidate, Some(imports)),
                    Err(error) => self.store_form.error = Some(error),
                }
                Task::none()
            }
            StoreFormMessage::ImportSkip => {
                if let StoreFormStep::Import { candidate, .. } = &self.store_form.step {
                    let candidate = candidate.clone();
                    return self.commit_store(candidate, None);
                }
                Task::none()
            }
            StoreFormMessage::ImportBack => {
                self.store_form.step = StoreFormStep::Details;
                self.store_form.error = None;
                self.store_form.allow_save_anyway = false;
                Task::none()
            }
        };
        task
    }

    fn on_store_verified(&mut self, outcome: StoreVerifyOutcome) -> Task<Message> {
        self.store_form.verifying = false;
        if let Some(error) = outcome.error {
            self.store_form.error = Some(error);
            self.store_form.allow_save_anyway = false;
            return Task::none();
        }
        if let Some(error) = &outcome.info.error {
            self.store_form.error = Some(tail_text(error, 8));
            self.store_form.allow_save_anyway = outcome.candidate.is_some();
            return Task::none();
        }
        let Some(mut candidate) = outcome.candidate else {
            return Task::none();
        };
        let info = &outcome.info;
        if info.initialized {
            candidate.store.encrypted = info.encrypted;
            if !info.encrypted {
                candidate.creds.remove("password");
                candidate
                    .store
                    .credential_keys
                    .retain(|key| key != "password");
            }
            runtime::log_line(
                &self.runtime,
                LogKind::Info,
                if info.encrypted {
                    "Store verified: existing encrypted Duplicacy storage"
                } else {
                    "Store verified: existing unencrypted Duplicacy storage"
                },
            );
        } else {
            runtime::log_line(
                &self.runtime,
                LogKind::Info,
                "Store verified: new storage, it will be initialized when the first task is created",
            );
        }
        if info.initialized && info.has_snapshots() {
            self.store_form.enter_import(candidate, info.snapshot_ids.clone());
            Task::none()
        } else {
            self.commit_store(candidate, None)
        }
    }

    fn commit_store(
        &mut self,
        candidate: StoreCandidate,
        imports: Option<Vec<(String, String)>>,
    ) -> Task<Message> {
        let context = self.store_form_context;
        let editing = self.config.store(&candidate.store.id).is_some();
        self.secrets.set(&candidate.store.id, candidate.creds.clone());
        if let Err(error) = self.secrets.save() {
            self.store_form.error = Some(format!("Could not save credentials: {error}"));
            return Task::none();
        }
        if let Some(existing) = self
            .config
            .stores
            .iter_mut()
            .find(|store| store.id == candidate.store.id)
        {
            *existing = candidate.store.clone();
        } else {
            self.config.stores.push(candidate.store.clone());
        }
        let store_id = candidate.store.id.clone();
        let mut new_tasks = Vec::new();
        let mut errors = Vec::new();
        if let Some(imports) = imports {
            for (snapshot_id, destination) in imports {
                let path = PathBuf::from(destination.trim());
                if let Err(error) = std::fs::create_dir_all(&path) {
                    errors.push(format!("Could not create {}: {error}", path.display()));
                    continue;
                }
                let task = ConfigTask {
                    id: uuid::Uuid::new_v4().to_string(),
                    name: snapshot_id.clone(),
                    store_id: store_id.clone(),
                    repo_path: path.display().to_string(),
                    snapshot_id,
                    tag: String::new(),
                    threads: 0,
                    hash: false,
                    chunk_size: "4M".to_string(),
                    zstd: false,
                    imported: true,
                    init_pending: true,
                    setup_error: None,
                    last_result: None,
                };
                new_tasks.push(task.id.clone());
                self.config.tasks.push(task);
            }
        }
        self.store_form = StoreForm::new();
        self.dialog = DialogState::None;
        if context == StoreFormContext::Welcome {
            self.welcome.step = WelcomeStep::Autostart;
        }
        let mut tasks = Vec::new();
        if let Err(error) = self.save_config() {
            tasks.push(self.toast(format!("Could not save settings: {error}")));
        }
        for id in &new_tasks {
            tasks.push(self.start_or_queue_init(id));
        }
        if errors.is_empty() {
            tasks.push(self.toast(if editing {
                fl!("store-updated-toast")
            } else {
                fl!("store-added-toast")
            }));
        } else {
            for error in errors {
                tasks.push(self.toast(error));
            }
        }
        if !self.welcome.active {
            tasks.push(self.update_title());
        }
        Task::batch(tasks)
    }

    // ------------------------------------------------------------------
    // Tasks
    // ------------------------------------------------------------------

    fn update_task_form(&mut self, message: TaskFormMessage) -> Task<Message> {
        match message {
            TaskFormMessage::SetName(value) => self.task_form.name = value,
            TaskFormMessage::SetStore(index) => self.task_form.store_idx = Some(index),
            TaskFormMessage::SetRepo(value) => {
                self.task_form.repo_path = value;
                self.task_form.suggest_from_path();
            }
            TaskFormMessage::BrowseRepo => {
                return Self::pick_folder(FolderTarget::TaskRepo, fl!("task-choose-folder"));
            }
            TaskFormMessage::SetSnapshot(value) => {
                self.task_form.snapshot_id = value;
                self.task_form.snapshot_touched = true;
            }
            TaskFormMessage::SetTag(value) => self.task_form.tag = value,
            TaskFormMessage::SetThreads(value) => self.task_form.threads = value,
            TaskFormMessage::SetHash(value) => self.task_form.hash = value,
            TaskFormMessage::SetChunk(index) => self.task_form.chunk_idx = index,
            TaskFormMessage::SetZstd(value) => self.task_form.zstd = value,
            TaskFormMessage::Submit => {
                let task = match self
                    .task_form
                    .validate(&self.config.stores, &self.config.tasks)
                {
                    Ok(task) => task,
                    Err(error) => {
                        self.task_form.error = Some(error);
                        return Task::none();
                    }
                };
                let editing = self.task_form.is_editing();
                let mut tasks = Vec::new();
                if editing {
                    if let Some(existing) = self
                        .config
                        .tasks
                        .iter_mut()
                        .find(|existing| existing.id == task.id)
                    {
                        *existing = task;
                    }
                    self.dialog = DialogState::None;
                    tasks.push(self.save_config_toast());
                    tasks.push(self.toast(fl!("task-updated-toast")));
                } else {
                    // A repository that already has a mismatched .duplicacy setup cannot be initialized.
                    if let Some(store) = self.config.store(&task.store_id) {
                        let prefs_path = Path::new(&task.repo_path)
                            .join(".duplicacy")
                            .join("preferences");
                        if prefs_path.exists() && !prefs_match(&task.repo_path, store, &task.snapshot_id)
                        {
                            self.task_form.error = Some(
                                "This folder already contains a .duplicacy configuration for a different storage or backup ID. Choose another folder, or remove its .duplicacy folder first."
                                    .into(),
                            );
                            return Task::none();
                        }
                    }
                    let task_id = task.id.clone();
                    self.config.tasks.push(task);
                    self.dialog = DialogState::None;
                    tasks.push(self.save_config_toast());
                    tasks.push(self.start_or_queue_init(&task_id));
                }
                return Task::batch(tasks);
            }
            TaskFormMessage::Cancel => {
                self.dialog = DialogState::None;
            }
        }
        Task::none()
    }

    fn retry_task_setup(&mut self, task_id: &str) -> Task<Message> {
        if let Some(task) = self.config.task_mut(task_id) {
            task.init_pending = true;
            task.setup_error = None;
        }
        let save = self.save_config_toast();
        let init = self.start_or_queue_init(task_id);
        Task::batch([save, init])
    }

    fn start_or_queue_init(&mut self, task_id: &str) -> Task<Message> {
        let Some(task) = self.config.task(task_id).cloned() else {
            return Task::none();
        };
        let Some(store) = self.config.store(&task.store_id).cloned() else {
            if let Some(task) = self.config.task_mut(task_id) {
                task.init_pending = false;
                task.setup_error = Some("The store for this task no longer exists.".into());
            }
            let save = self.save_config_toast();
            let toast = self.toast(fl!("task-setup-failed"));
            return Task::batch([save, toast]);
        };
        let prefs_path = Path::new(&task.repo_path)
            .join(".duplicacy")
            .join("preferences");
        if prefs_path.exists() {
            let mut tasks = Vec::new();
            if prefs_match(&task.repo_path, &store, &task.snapshot_id) {
                if let Some(task) = self.config.task_mut(task_id) {
                    task.init_pending = false;
                    task.setup_error = None;
                }
                tasks.push(self.save_config_toast());
            } else {
                if let Some(task) = self.config.task_mut(task_id) {
                    task.init_pending = false;
                    task.setup_error = Some(
                        "This folder already contains a .duplicacy configuration for a different storage or backup ID."
                            .into(),
                    );
                }
                tasks.push(self.save_config_toast());
                tasks.push(self.toast(fl!("task-setup-failed")));
            }
            return Task::batch(tasks);
        }
        match self.job_init_task(task_id) {
            Ok(job) => self.enqueue_jobs(vec![job]),
            Err(error) => {
                if let Some(task) = self.config.task_mut(task_id) {
                    task.init_pending = false;
                    task.setup_error = Some(error.clone());
                }
                let save = self.save_config_toast();
                let toast = self.toast(format!("Could not set up task: {error}"));
                Task::batch([save, toast])
            }
        }
    }

    fn start_backup(&mut self, task_id: &str) -> Task<Message> {
        match self.job_backup(task_id) {
            Ok(job) => self.enqueue_jobs(vec![job]),
            Err(error) => self.toast(error),
        }
    }

    fn start_check(&mut self, task_id: &str, files: bool) -> Task<Message> {
        match self.job_check(task_id, files) {
            Ok(job) => self.enqueue_jobs(vec![job]),
            Err(error) => self.toast(error),
        }
    }

    fn confirm_action(&mut self, action: ConfirmAction) -> Task<Message> {
        match action {
            ConfirmAction::RemoveStore(id) => {
                if self.config.tasks.iter().any(|task| task.store_id == id) {
                    return self.toast(fl!("store-in-use-toast"));
                }
                self.config.stores.retain(|store| store.id != id);
                self.secrets.remove(&id);
                if let Err(error) = self.secrets.save() {
                    return self.toast(format!("Could not save credentials: {error}"));
                }
                let save = self.save_config_toast();
                let toast = self.toast(fl!("store-removed-toast"));
                Task::batch([save, toast])
            }
            ConfirmAction::RemoveTask(id) => {
                self.config.tasks.retain(|task| task.id != id);
                self.config.schedules.retain(|schedule| schedule.task_id != id);
                if self.restore.task_id.as_deref() == Some(id.as_str()) {
                    self.restore.reset_for_task(None, String::new());
                }
                let save = self.save_config_toast();
                let toast = self.toast(fl!("task-removed-toast"));
                Task::batch([save, toast])
            }
            ConfirmAction::RemoveSchedule(id) => {
                self.config.schedules.retain(|schedule| schedule.id != id);
                let save = self.save_config_toast();
                let toast = self.toast(fl!("schedule-removed-toast"));
                Task::batch([save, toast])
            }
        }
    }

    // ------------------------------------------------------------------
    // Schedules
    // ------------------------------------------------------------------

    fn update_schedule_form(&mut self, message: ScheduleFormMessage) -> Task<Message> {
        match message {
            ScheduleFormMessage::SetTask(index) => self.schedule_form.task_idx = Some(index),
            ScheduleFormMessage::SetFrequency(index) => {
                self.schedule_form.frequency_idx = index;
            }
            ScheduleFormMessage::SetTime(value) => self.schedule_form.time = value,
            ScheduleFormMessage::ToggleWeekday(index) => {
                if index < 7 {
                    self.schedule_form.weekdays[index] = !self.schedule_form.weekdays[index];
                }
            }
            ScheduleFormMessage::SetEnabled(value) => self.schedule_form.enabled = value,
            ScheduleFormMessage::SetRunPrune(value) => self.schedule_form.run_prune = value,
            ScheduleFormMessage::SetPruneKeep(value) => self.schedule_form.prune_keep = value,
            ScheduleFormMessage::SetRunCheck(value) => self.schedule_form.run_check = value,
            ScheduleFormMessage::SetCheckFiles(value) => self.schedule_form.check_files = value,
            ScheduleFormMessage::Submit => {
                let existing = self
                    .schedule_form
                    .editing_id
                    .as_ref()
                    .and_then(|id| self.config.schedule(id))
                    .cloned();
                let schedule = match self.schedule_form.validate(&self.config.tasks, existing.as_ref())
                {
                    Ok(schedule) => schedule,
                    Err(error) => {
                        self.schedule_form.error = Some(error);
                        return Task::none();
                    }
                };
                let editing = self.schedule_form.is_editing();
                if editing {
                    if let Some(existing) = self
                        .config
                        .schedules
                        .iter_mut()
                        .find(|existing| existing.id == schedule.id)
                    {
                        *existing = schedule;
                    }
                } else {
                    self.config.schedules.push(schedule);
                }
                self.dialog = DialogState::None;
                let save = self.save_config_toast();
                let toast = self.toast(if editing {
                    fl!("schedule-updated-toast")
                } else {
                    fl!("schedule-added-toast")
                });
                return Task::batch([save, toast]);
            }
            ScheduleFormMessage::Cancel => {
                self.dialog = DialogState::None;
            }
        }
        Task::none()
    }

    fn run_schedule_now(&mut self, schedule_id: &str) -> Task<Message> {
        let Some(schedule) = self.config.schedule(schedule_id).cloned() else {
            return Task::none();
        };
        let jobs = match self.schedule_chain_jobs(&schedule) {
            Ok(jobs) => jobs,
            Err(error) => {
                return self.toast(format!("Could not start schedule: {error}"));
            }
        };
        let now = chrono::Local::now();
        if let Some(schedule) = self
            .config
            .schedules
            .iter_mut()
            .find(|schedule| schedule.id == schedule_id)
        {
            schedule.last_run = Some(now.timestamp());
            schedule.next_run = compute_next_run(schedule, now);
        }
        let save = self.save_config_toast();
        let enqueue = self.enqueue_jobs(jobs);
        Task::batch([save, enqueue])
    }

    fn schedule_chain_jobs(&self, schedule: &Schedule) -> Result<Vec<QueuedJob>, String> {
        let mut jobs = Vec::new();
        jobs.push(self.job_backup(&schedule.task_id)?);
        if schedule.run_prune {
            jobs.extend(self.jobs_prune(&schedule.task_id, &schedule.prune_keep)?);
        }
        if schedule.run_check {
            jobs.push(self.job_check(&schedule.task_id, schedule.check_files)?);
        }
        Ok(jobs)
    }

    // ------------------------------------------------------------------
    // Restore
    // ------------------------------------------------------------------

    fn update_restore(&mut self, message: RestoreMessage) -> Task<Message> {
        match message {
            RestoreMessage::SelectTask(task_id) => {
                let destination = self
                    .config
                    .task(&task_id)
                    .map(|task| task.repo_path.clone())
                    .unwrap_or_default();
                self.restore.reset_for_task(Some(task_id.clone()), destination);
                return self.load_snapshots(task_id);
            }
            RestoreMessage::SelectTaskIndex(index) => {
                let ready: Vec<String> = self
                    .config
                    .tasks
                    .iter()
                    .filter(|task| !task.init_pending && task.setup_error.is_none())
                    .map(|task| task.id.clone())
                    .collect();
                if let Some(task_id) = ready.get(index).cloned() {
                    return self
                        .update_restore(RestoreMessage::SelectTask(task_id));
                }
            }
            RestoreMessage::RefreshSnapshots => {
                if let Some(task_id) = self.restore.task_id.clone() {
                    self.restore.selected_revision = None;
                    self.restore.files = LoadState::Idle;
                    self.restore.selected_files.clear();
                    return self.load_snapshots(task_id);
                }
            }
            RestoreMessage::SelectRevision(revision) => {
                if let Some(task_id) = self.restore.task_id.clone() {
                    self.restore.selected_revision = Some(revision);
                    self.restore.selected_files.clear();
                    self.restore.files = LoadState::Idle;
                    return self.load_files(task_id, revision);
                }
            }
            RestoreMessage::SelectRevisionIndex(index) => {
                let revision = match &self.restore.snapshots {
                    LoadState::Loaded(snapshots) => {
                        snapshots.get(index).map(|snapshot| snapshot.revision)
                    }
                    _ => None,
                };
                if let Some(revision) = revision {
                    return self.update_restore(RestoreMessage::SelectRevision(revision));
                }
            }
            RestoreMessage::SetFilter(value) => self.restore.filter = value,
            RestoreMessage::ToggleFile(path) => {
                if !self.restore.selected_files.remove(&path) {
                    self.restore.selected_files.insert(path);
                }
            }
            RestoreMessage::SelectAllVisible => {
                let paths: Vec<String> = self
                    .restore
                    .visible_files()
                    .into_iter()
                    .map(|file| file.path.clone())
                    .collect();
                self.restore.selected_files.extend(paths);
            }
            RestoreMessage::ClearFiles => self.restore.selected_files.clear(),
            RestoreMessage::SetDestination(value) => self.restore.destination = value,
            RestoreMessage::BrowseDestination => {
                return Self::pick_folder(FolderTarget::RestoreDest, fl!("restore-choose-folder"));
            }
            RestoreMessage::SetOverwrite(value) => self.restore.overwrite = value,
            RestoreMessage::SetDelete(value) => self.restore.delete_extras = value,
            RestoreMessage::SetIgnoreOwner(value) => self.restore.ignore_owner = value,
            RestoreMessage::SetThreads(value) => self.restore.threads = value,
            RestoreMessage::StartRestore => return self.start_restore(),
            RestoreMessage::SnapshotsLoaded { task_id, result } => {
                if self.restore.task_id.as_deref() != Some(task_id.as_str()) {
                    return Task::none();
                }
                match result {
                    Ok(snapshots) => {
                        let latest = snapshots.first().map(|snapshot| snapshot.revision);
                        self.restore.snapshots = LoadState::Loaded(snapshots);
                        if let Some(revision) = latest {
                            self.restore.selected_revision = Some(revision);
                            let task_id = task_id.clone();
                            return self.load_files(task_id, revision);
                        }
                    }
                    Err(error) => self.restore.snapshots = LoadState::Error(error),
                }
            }
            RestoreMessage::FilesLoaded {
                task_id,
                revision,
                result,
            } => {
                if self.restore.task_id.as_deref() == Some(task_id.as_str())
                    && self.restore.selected_revision == Some(revision)
                {
                    self.restore.files = match result {
                        Ok(files) => LoadState::Loaded(files),
                        Err(error) => LoadState::Error(error),
                    };
                }
            }
        }
        Task::none()
    }

    fn load_snapshots(&mut self, task_id: String) -> Task<Message> {
        let Some(task) = self.config.task(&task_id).cloned() else {
            return Task::none();
        };
        let Some(store) = self.config.store(&task.store_id).cloned() else {
            self.restore.snapshots = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = &self.cli.resolved else {
            self.restore.snapshots = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        if !Path::new(&task.repo_path).is_dir() {
            self.restore.snapshots =
                LoadState::Error(format!("The folder {} does not exist.", task.repo_path));
            return Task::none();
        }
        self.restore.snapshots = LoadState::Loading;
        self.restore.selected_revision = None;
        self.restore.files = LoadState::Idle;
        let program = resolved.path.clone();
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program,
                args: vec![
                    "-background".to_string(),
                    "list".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: PathBuf::from(&task.repo_path),
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List snapshots").await;
            let outcome = if result.success {
                Ok(cli::parse_snapshots(&result.lines))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Restore(RestoreMessage::SnapshotsLoaded {
                task_id,
                result: outcome,
            })
        })
    }

    fn load_files(&mut self, task_id: String, revision: u32) -> Task<Message> {
        let Some(task) = self.config.task(&task_id).cloned() else {
            return Task::none();
        };
        let Some(store) = self.config.store(&task.store_id).cloned() else {
            self.restore.files = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = &self.cli.resolved else {
            self.restore.files = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        self.restore.files = LoadState::Loading;
        let program = resolved.path.clone();
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program,
                args: vec![
                    "-background".to_string(),
                    "list".to_string(),
                    "-r".to_string(),
                    revision.to_string(),
                    "-files".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: PathBuf::from(&task.repo_path),
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List files in snapshot").await;
            let outcome = if result.success {
                Ok(cli::parse_files(&result.lines))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Restore(RestoreMessage::FilesLoaded {
                task_id,
                revision,
                result: outcome,
            })
        })
    }

    fn start_restore(&mut self) -> Task<Message> {
        self.restore.error = None;
        let Some(task_id) = self.restore.task_id.clone() else {
            self.restore.error = Some("Choose a task first.".into());
            return Task::none();
        };
        let Some(task) = self.config.task(&task_id).cloned() else {
            self.restore.error = Some("The selected task no longer exists.".into());
            return Task::none();
        };
        let Some(store) = self.config.store(&task.store_id).cloned() else {
            self.restore.error = Some(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(revision) = self.restore.selected_revision else {
            self.restore.error = Some(fl!("restore-no-revision"));
            return Task::none();
        };
        let Some(resolved) = &self.cli.resolved else {
            self.restore.error = Some(fl!("store-need-cli"));
            return Task::none();
        };
        let destination = self.restore.destination.trim().to_string();
        if destination.is_empty() {
            self.restore.error = Some(fl!("restore-no-destination"));
            return Task::none();
        }
        let threads = match self.restore.threads.trim() {
            "" => 0u32,
            value => match value.parse::<u32>() {
                Ok(parsed) if (1..=512).contains(&parsed) => parsed,
                _ => {
                    self.restore.error = Some(fl!("restore-invalid-threads"));
                    return Task::none();
                }
            },
        };
        let dest_path = PathBuf::from(&destination);
        if let Err(error) = std::fs::create_dir_all(&dest_path) {
            self.restore.error = Some(format!("Could not create {}: {error}", dest_path.display()));
            return Task::none();
        }
        if let Err(error) = ensure_restore_prefs(&dest_path, &store, &task) {
            self.restore.error = Some(error);
            return Task::none();
        }
        let patterns: Vec<String> = self.restore.selected_files.iter().cloned().collect();
        let mut args = vec![
            "-background".to_string(),
            "restore".to_string(),
            "-r".to_string(),
            revision.to_string(),
            "-stats".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        if self.restore.overwrite {
            args.push("-overwrite".into());
        }
        if self.restore.delete_extras {
            args.push("-delete".into());
        }
        if self.restore.ignore_owner {
            args.push("-ignore-owner".into());
        }
        if threads > 0 {
            args.push("-threads".into());
            args.push(threads.to_string());
        }
        if !patterns.is_empty() {
            args.push("--".into());
            args.extend(patterns);
        }
        let job = QueuedJob {
            title: format!(
                "Restore “{}” to revision {revision}",
                task.name
            ),
            kind: JobKind::Restore,
            task_id: Some(task.id.clone()),
            cmd: CliCommand {
                program: resolved.path.clone(),
                args,
                cwd: dest_path,
                env: env_for_store(&store, &self.secrets.get(&store.id)),
            },
        };
        self.enqueue_jobs(vec![job])
    }

    // ------------------------------------------------------------------
    // Jobs
    // ------------------------------------------------------------------

    fn cli_program(&self) -> Result<PathBuf, String> {
        self.cli
            .resolved
            .as_ref()
            .map(|resolved| resolved.path.clone())
            .ok_or_else(|| fl!("store-need-cli"))
    }

    fn job_init_task(&self, task_id: &str) -> Result<QueuedJob, String> {
        let task = self
            .config
            .task(task_id)
            .ok_or_else(|| "Task not found.".to_string())?;
        let store = self
            .config
            .store(&task.store_id)
            .ok_or_else(|| "The store for this task no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let cwd = PathBuf::from(&task.repo_path);
        if !cwd.is_dir() {
            return Err(format!("The folder {} does not exist.", task.repo_path));
        }
        let mut args = vec!["-background".to_string(), "init".to_string()];
        if store.encrypted {
            args.push("-e".into());
        }
        args.push("-storage-name".into());
        args.push(store.storage_name.clone());
        let chunk = task.chunk_size.trim();
        if !chunk.is_empty() && chunk != "4M" {
            args.push("-c".into());
            args.push(chunk.to_string());
        }
        if task.zstd {
            args.push("-zstd".into());
        }
        args.push(task.snapshot_id.clone());
        args.push(store.url.clone());
        Ok(QueuedJob {
            title: format!("Set up “{}”", task.name),
            kind: JobKind::InitTask,
            task_id: Some(task.id.clone()),
            cmd: CliCommand {
                program,
                args,
                cwd,
                env: env_for_store(store, &self.secrets.get(&store.id)),
            },
        })
    }

    fn job_backup(&self, task_id: &str) -> Result<QueuedJob, String> {
        let task = self
            .config
            .task(task_id)
            .ok_or_else(|| "Task not found.".to_string())?;
        if task.init_pending {
            return Err("This task is still being set up.".into());
        }
        if let Some(error) = &task.setup_error {
            return Err(format!("This task's setup failed: {error}"));
        }
        let store = self
            .config
            .store(&task.store_id)
            .ok_or_else(|| "The store for this task no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let mut args = vec![
            "-background".to_string(),
            "backup".to_string(),
            "-stats".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        if !task.tag.trim().is_empty() {
            args.push("-t".into());
            args.push(task.tag.trim().to_string());
        }
        if task.threads > 0 {
            args.push("-threads".into());
            args.push(task.threads.to_string());
        }
        if task.hash {
            args.push("-hash".into());
        }
        Ok(QueuedJob {
            title: format!("Back up “{}”", task.name),
            kind: JobKind::Backup,
            task_id: Some(task.id.clone()),
            cmd: CliCommand {
                program,
                args,
                cwd: PathBuf::from(&task.repo_path),
                env: env_for_store(store, &self.secrets.get(&store.id)),
            },
        })
    }

    fn job_check(&self, task_id: &str, files: bool) -> Result<QueuedJob, String> {
        let task = self
            .config
            .task(task_id)
            .ok_or_else(|| "Task not found.".to_string())?;
        let store = self
            .config
            .store(&task.store_id)
            .ok_or_else(|| "The store for this task no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let mut args = vec![
            "-background".to_string(),
            "check".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        if files {
            args.push("-files".into());
        }
        Ok(QueuedJob {
            title: format!("Check “{}”", task.name),
            kind: JobKind::Check,
            task_id: Some(task.id.clone()),
            cmd: CliCommand {
                program,
                args,
                cwd: PathBuf::from(&task.repo_path),
                env: env_for_store(store, &self.secrets.get(&store.id)),
            },
        })
    }

    fn jobs_prune(&self, task_id: &str, keep: &str) -> Result<Vec<QueuedJob>, String> {
        let task = self
            .config
            .task(task_id)
            .ok_or_else(|| "Task not found.".to_string())?;
        let store = self
            .config
            .store(&task.store_id)
            .ok_or_else(|| "The store for this task no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let pairs = parse_keep_pairs(keep)?;
        let env = env_for_store(store, &self.secrets.get(&store.id));
        let mut first_args = vec![
            "-background".to_string(),
            "prune".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        for (count, days) in pairs {
            first_args.push("-keep".into());
            first_args.push(format!("{count}:{days}"));
        }
        let second_args = vec![
            "-background".to_string(),
            "prune".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        Ok(vec![
            QueuedJob {
                title: format!("Prune “{}”", task.name),
                kind: JobKind::Prune { second_pass: false },
                task_id: Some(task.id.clone()),
                cmd: CliCommand {
                    program: program.clone(),
                    args: first_args,
                    cwd: PathBuf::from(&task.repo_path),
                    env: env.clone(),
                },
            },
            QueuedJob {
                title: format!("Clean up unreferenced chunks for “{}”", task.name),
                kind: JobKind::Prune { second_pass: true },
                task_id: Some(task.id.clone()),
                cmd: CliCommand {
                    program,
                    args: second_args,
                    cwd: PathBuf::from(&task.repo_path),
                    env,
                },
            },
        ])
    }

    fn enqueue_jobs(&mut self, jobs: Vec<QueuedJob>) -> Task<Message> {
        if jobs.is_empty() {
            return Task::none();
        }
        let mut start_job: Option<QueuedJob> = None;
        {
            let mut runtime = self.lock_runtime();
            for job in jobs {
                if runtime.active.is_none() && runtime.queue.is_empty() && start_job.is_none() {
                    runtime.active = Some(runtime::make_active(&job));
                    start_job = Some(job);
                } else {
                    runtime::log_line(
                        &self.runtime,
                        LogKind::Info,
                        format!("Queued: {}", job.title),
                    );
                    runtime.queue.push_back(job);
                }
            }
        }
        match start_job {
            Some(job) => self.spawn_job(job),
            None => Task::none(),
        }
    }

    fn spawn_job(&mut self, job: QueuedJob) -> Task<Message> {
        let rt = self.runtime.clone();
        cosmic::task::future(async move {
            let outcome = runtime::run_job(job, rt).await;
            Message::JobDone(Box::new(outcome))
        })
    }

    fn on_job_done(&mut self, outcome: JobOutcome) -> Task<Message> {
        {
            let mut runtime = self.lock_runtime();
            runtime.active = None;
            if outcome.success {
                runtime.last_error = None;
                runtime.last_success_at = Some(outcome.finished_at);
            } else {
                runtime.last_error = Some(format!(
                    "{}: {}",
                    outcome.job.title,
                    tail_text(&outcome.lines.join("\n"), 1)
                ));
            }
        }

        let mut tasks: Vec<Task<Message>> = Vec::new();
        let task_name = outcome
            .job
            .task_id
            .as_ref()
            .and_then(|id| self.config.task(id))
            .map(|task| task.name.clone())
            .unwrap_or_else(|| outcome.job.title.clone());
        let detail = outcome
            .lines
            .iter()
            .rev()
            .find(|line| !line.trim().is_empty())
            .cloned()
            .unwrap_or_default();

        match outcome.job.kind {
            JobKind::Backup => {
                let revision = cli::parse_backup_revision(&outcome.lines);
                let summary = if outcome.success {
                    match revision {
                        Some(revision) => format!("Revision {revision} created"),
                        None => "Backup completed".to_string(),
                    }
                } else {
                    tail_text(&detail, 1)
                };
                if let Some(task_id) = &outcome.job.task_id {
                    if let Some(task) = self.config.task_mut(task_id) {
                        task.last_result = Some(BackupResult {
                            success: outcome.success,
                            revision,
                            finished_at: outcome.finished_at,
                            summary: summary.clone(),
                        });
                    }
                }
                tasks.push(self.save_config_toast());
                if outcome.success {
                    tasks.push(self.toast(format!("Backup of “{task_name}” completed ({summary})")));
                    self.notify(
                        "Backup completed",
                        &format!("“{task_name}” — {summary}"),
                    );
                } else {
                    tasks.push(self.toast(format!("Backup of “{task_name}” failed: {detail}")));
                    self.notify("Backup failed", &format!("“{task_name}”: {detail}"));
                }
            }
            JobKind::InitTask => {
                if let Some(task_id) = &outcome.job.task_id {
                    if let Some(task) = self.config.task_mut(task_id) {
                        task.init_pending = false;
                        if outcome.success {
                            task.setup_error = None;
                        } else {
                            task.setup_error = Some(tail_text(&outcome.lines.join("\n"), 3));
                        }
                    }
                }
                tasks.push(self.save_config_toast());
                if outcome.success {
                    tasks.push(self.toast(format!("Task “{task_name}” is ready")));
                } else {
                    tasks.push(self.toast(format!("Setting up “{task_name}” failed: {detail}")));
                    self.notify(
                        "Task setup failed",
                        &format!("“{task_name}”: {detail}"),
                    );
                }
            }
            JobKind::Prune { .. } => {
                if outcome.success {
                    let message = format!("{} finished", outcome.job.title);
                    tasks.push(self.toast(message));
                } else {
                    let message = format!("{} failed: {detail}", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    self.notify("Prune failed", &message);
                }
            }
            JobKind::Check => {
                if outcome.success {
                    tasks.push(self.toast(format!("Integrity check passed for “{task_name}”")));
                } else {
                    let message = format!("Integrity check failed for “{task_name}”: {detail}");
                    tasks.push(self.toast(message.clone()));
                    self.notify("Integrity check failed", &message);
                }
            }
            JobKind::Restore => {
                if outcome.success {
                    tasks.push(self.toast(format!("Restore of “{task_name}” finished")));
                    self.notify("Restore finished", &format!("“{task_name}” was restored"));
                } else {
                    let message = format!("Restore of “{task_name}” failed: {detail}");
                    tasks.push(self.toast(message.clone()));
                    self.notify("Restore failed", &message);
                }
            }
        }

        // Start the next queued job, if any.
        let next_job = {
            let mut runtime = self.lock_runtime();
            if runtime.active.is_none() {
                let next = runtime.queue.pop_front();
                if let Some(job) = &next {
                    runtime.active = Some(runtime::make_active(job));
                }
                next
            } else {
                None
            }
        };
        if let Some(job) = next_job {
            tasks.push(self.spawn_job(job));
        }
        Task::batch(tasks)
    }

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    fn pick_folder(target: FolderTarget, title: String) -> Task<Message> {
        cosmic::task::future(async move {
            let dialog = cosmic::dialog::file_chooser::open::Dialog::new().title(title);
            let path = match dialog.open_folder().await {
                Ok(response) => response.url().to_file_path().ok(),
                Err(cosmic::dialog::file_chooser::Error::Cancelled) => None,
                Err(error) => {
                    eprintln!("Folder dialog error: {error}");
                    None
                }
            };
            Message::FolderPicked { target, path }
        })
    }
}

fn truncate(value: &str, max: usize) -> String {
    let trimmed = value.trim();
    if trimmed.chars().count() <= max {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn tail_text(value: &str, lines: usize) -> String {
    let all: Vec<&str> = value.lines().filter(|line| !line.trim().is_empty()).collect();
    let skip = all.len().saturating_sub(lines);
    let joined = all[skip..].join(" · ");
    if joined.is_empty() {
        "Unknown error".to_string()
    } else {
        joined
    }
}

fn prefs_match(repo_path: &str, store: &Store, snapshot_id: &str) -> bool {
    let path = Path::new(repo_path).join(".duplicacy").join("preferences");
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    let Some(entries) = value.as_array() else {
        return false;
    };
    entries.iter().any(|entry| {
        entry["storage"].as_str() == Some(store.url.as_str())
            && entry["id"].as_str() == Some(snapshot_id)
    })
}

fn ensure_restore_prefs(destination: &Path, store: &Store, task: &ConfigTask) -> Result<(), String> {
    let prefs_dir = destination.join(".duplicacy");
    let prefs_path = prefs_dir.join("preferences");
    if prefs_path.exists() {
        let text = std::fs::read_to_string(&prefs_path).unwrap_or_default();
        if text.contains(&store.url) && text.contains(&task.snapshot_id) {
            return Ok(());
        }
        return Err(
            "The destination folder already contains a Duplicacy repository for a different storage or backup ID. Choose another folder."
                .into(),
        );
    }
    std::fs::create_dir_all(&prefs_dir).map_err(|error| error.to_string())?;
    let prefs = serde_json::json!([{
        "name": store.storage_name,
        "id": task.snapshot_id,
        "repository": "",
        "storage": store.url,
        "encrypted": store.encrypted,
        "no_backup": false,
        "no_restore": false,
        "no_save_password": false,
        "nobackup_file": "",
        "keys": null,
        "filters": "",
        "exclude_by_attribute": false
    }]);
    std::fs::write(
        prefs_path,
        serde_json::to_string_pretty(&prefs).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}
