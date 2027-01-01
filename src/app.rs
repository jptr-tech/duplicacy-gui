//! Application model, messages, and update logic.

use crate::autostart;
use crate::cli::{self, CliCommand, ResolvedCli};
use crate::config::{
    APP_ID, BackupResult, Config, Schedule, Store, Task as ConfigTask, compute_next_run,
    describe_schedule, env_for_store, format_future, format_local_time, parse_keep_pairs,
    slug_storage_name,
};
use crate::fl;
use crate::filters;
use crate::forms::{self, ScheduleForm, ScheduleFormMessage, TaskForm, TaskFormMessage};
use crate::history::{self, RunRecord, RunStatus};
use crate::manage::{ManageMessage, StoreManageState};
use crate::restore::{LoadState, RestoreMessage, RestoreState, RestoreTree};
use crate::runtime::{self, JobKind, JobOutcome, LogKind, QueuedJob, Runtime};
use crate::secrets::Secrets;
use crate::store_form::{
    Provider, StoreCandidate, StoreForm, StoreFormMessage, StoreFormStep,
};
use crate::tray::{self, StatusKind, TrayState, TrayTask};
use crate::usage::{self, StoreUsage};
use crate::views;
use crate::welcome::{self, Welcome, WelcomeMessage, WelcomeStep};
use cosmic::Application;
use cosmic::app::Task;
use cosmic::iced::{Alignment, Length, Subscription, mouse, widget::text_editor, window};
use cosmic::prelude::*;
use cosmic::widget::{self, about::About, icon, menu, nav_bar};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    Home,
    Stores,
    Tasks,
    Schedules,
    Restore,
    Settings,
}

impl Page {
    const fn position(self) -> u16 {
        match self {
            Page::Home => 0,
            Page::Stores => 1,
            Page::Tasks => 2,
            Page::Schedules => 3,
            Page::Restore => 4,
            Page::Settings => 5,
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Page::Home => "Home",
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
    ResetHostKeys,
    DeleteBackup {
        store_id: String,
        snapshot_id: String,
        max_revision: Option<u32>,
    },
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
    StoreManage,
    Filters {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyPhase {
    Initial,
    PasswordCheck,
}

#[derive(Clone, Debug)]
pub struct StoreVerifyOutcome {
    pub candidate: Option<StoreCandidate>,
    pub info: cli::StorageInfo,
    pub error: Option<String>,
    pub phase: VerifyPhase,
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
    OpenPage(Page),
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
    RefreshUsage,
    RefreshStoreUsage(String),
    UsageLoaded {
        store_id: String,
        generation: u64,
        result: Result<StoreUsage, String>,
    },
    Manage(ManageMessage),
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
    EditFilters(String),
    FiltersAction(text_editor::Action),
    FiltersQuickAdd(usize),
    ToggleTreeDir(String),
    TreeExclude {
        rel_path: String,
        is_dir: bool,
    },
    SaveFilters,
    FiltersScanFinished,
    // Schedules
    ScheduleForm(ScheduleFormMessage),
    NewSchedule,
    EditSchedule(String),
    RemoveSchedule(String),
    ToggleScheduleEnabled(String, bool),
    RunScheduleNow(String),
    // Restore
    Restore(RestoreMessage),
    CancelActiveJob,
    // Settings
    SetStartAtLogin(bool),
    StartAtLoginApplied(Result<(), String>),
    SetCloseToTray(bool),
    SetNotifications(bool),
    OpenWelcome,
    ResetHostKeys,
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

#[derive(Clone, Debug)]
struct TreeEntry {
    name: String,
    rel_path: String,
    is_dir: bool,
}

#[derive(Clone, Debug, Default)]
struct TreeDir {
    entries: Vec<TreeEntry>,
    truncated: usize,
    error: Option<String>,
}

struct FiltersSizes {
    generation: u64,
    scanning: bool,
    sizes: HashMap<Arc<str>, u64>,
    files: Arc<Vec<(Arc<str>, u64)>>,
    dirs: Arc<Vec<Arc<str>>>,
    error: Option<String>,
    desired_patterns: Vec<String>,
    totals_generation: u64,
    totals_scanning: bool,
    included: u64,
    excluded: u64,
    total: u64,
    cancel: Arc<AtomicBool>,
    scanned: Arc<AtomicU64>,
}

impl Default for FiltersSizes {
    fn default() -> Self {
        Self {
            generation: 0,
            scanning: false,
            sizes: HashMap::new(),
            files: Arc::new(Vec::new()),
            dirs: Arc::new(Vec::new()),
            error: None,
            desired_patterns: Vec::new(),
            totals_generation: 0,
            totals_scanning: false,
            included: 0,
            excluded: 0,
            total: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            scanned: Arc::new(AtomicU64::new(0)),
        }
    }
}

const FILTER_PRESETS: [(&str, &[&str]); 5] = [
    ("Caches", &["-*.cache/"]),
    ("Trash", &["-*.local/share/Trash/"]),
    ("node_modules", &["-*node_modules/"]),
    (".git", &["-*.git/"]),
    ("Temp files", &["-*.tmp", "-*~", "-*.swp"]),
];

pub struct AppModel {
    pub(crate) core: cosmic::Core,
    about: About,
    nav: nav_bar::Model,
    pub(crate) config: Config,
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
    pub(crate) history: Vec<RunRecord>,
    pub(crate) usage: BTreeMap<String, LoadState<StoreUsage>>,
    pub(crate) usage_updated_at: BTreeMap<String, i64>,
    pub(crate) usage_refreshing: BTreeSet<String>,
    pending_usage: BTreeSet<String>,
    usage_reload_after: BTreeSet<String>,
    usage_generation: BTreeMap<String, u64>,
    pub(crate) manage: StoreManageState,
    pub(crate) welcome: Welcome,
    context_page: ContextPage,
    toasts: widget::Toasts<Message>,
    last_tray: Option<TrayState>,
    filters_task_id: Option<String>,
    filters_content: text_editor::Content<cosmic::Renderer>,
    filters_error: Option<String>,
    tree_dirs: BTreeMap<String, TreeDir>,
    tree_expanded: BTreeSet<String>,
    filters_sizes: Arc<Mutex<FiltersSizes>>,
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
        let mut startup_errors: Vec<String> = Vec::new();
        let (config, config_error) = crate::config::load_config();
        if let Some(error) = config_error {
            startup_errors.push(error);
        }
        let secrets = Secrets::load();
        let cli_path_input = config.settings.cli_path.clone();
        let welcome = Welcome {
            active: !config.onboarded,
            step: WelcomeStep::Intro,
            start_at_login: true,
        };

        let mut nav = nav_bar::Model::default();
        nav.insert()
            .text(fl!("nav-home"))
            .data::<Page>(Page::Home)
            .icon(icon::from_name("go-home-symbolic"));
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
            Page::Home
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
            prune_keep: "30:365, 7:30, 1:1".to_string(),
            prune_error: None,
            restore: RestoreState::default(),
            history: history::load_history(),
            usage: BTreeMap::new(),
            usage_updated_at: BTreeMap::new(),
            usage_refreshing: BTreeSet::new(),
            pending_usage: BTreeSet::new(),
            usage_reload_after: BTreeSet::new(),
            usage_generation: BTreeMap::new(),
            manage: StoreManageState::default(),
            welcome,
            context_page: ContextPage::Activity,
            toasts: widget::Toasts::new(Message::CloseToast),
            last_tray: None,
            filters_task_id: None,
            filters_content: text_editor::Content::default(),
            filters_error: None,
            tree_dirs: BTreeMap::new(),
            tree_expanded: BTreeSet::new(),
            filters_sizes: Arc::new(Mutex::new(FiltersSizes::default())),
        };

        runtime::log_line(
            &app.runtime,
            LogKind::Info,
            format!(
                "Duplicacy GUI {} starting (Flatpak: {})",
                env!("CARGO_PKG_VERSION"),
                cli::is_flatpak()
            ),
        );
        runtime::log_line(
            &app.runtime,
            LogKind::Info,
            format!(
                "Config: {} · secrets: {} · data dir: {}",
                crate::config::config_path().display(),
                crate::secrets::secrets_path_display(),
                cli::app_data_dir().display()
            ),
        );
        for error in startup_errors {
            runtime::log_line(&app.runtime, LogKind::Error, error);
        }
        app.prune_orphan_history();
        app.load_usage_cache();

        let cli_probe = app.refresh_cli();
        let cli_task = if app.cli.resolved.is_none() {
            // Automatically fetch the latest official Duplicacy CLI when none is installed.
            app.download_cli()
        } else {
            cli_probe
        };
        let startup_usage = if app.cli.resolved.is_some() && !app.config.stores.is_empty() {
            app.refresh_usage_if_stale()
        } else {
            Task::none()
        };
        let open = if flags.background && cfg!(target_os = "linux") {
            Task::none()
        } else {
            app.open_window()
        };
        let title = app.update_title();
        (app, Task::batch([open, cli_task, title, startup_usage]))
    }

    fn nav_model(&self) -> Option<&nav_bar::Model> {
        (!self.welcome.active).then_some(&self.nav)
    }

    fn on_nav_select(&mut self, id: nav_bar::Id) -> Task<Message> {
        self.nav.activate(id);
        let title = self.update_title();
        let mut tasks = vec![title];
        let page = self.nav.active_data::<Page>().copied();
        if page == Some(Page::Restore)
            && !self.welcome.active
            && self.restore.store_id.is_none()
        {
            if let Some(store_id) = self.config.stores.first().map(|store| store.id.clone()) {
                self.restore.reset_for_store(Some(store_id.clone()));
                tasks.push(self.load_store_backups(store_id));
            }
        }
        if matches!(page, Some(Page::Stores) | Some(Page::Home)) && !self.welcome.active {
            tasks.push(self.refresh_usage_if_stale());
        }
        Task::batch(tasks)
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
        let can_cancel = !active.cancel.load(Ordering::Relaxed);
        let cancel_label = if active.kind == JobKind::Restore {
            fl!("restore-cancel")
        } else if active.task_id.is_some() {
            fl!("task-cancel")
        } else {
            fl!("cancel")
        };
        let mut row = widget::row::with_capacity(5)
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
        if can_cancel {
            row = row.push(
                widget::button::destructive(cancel_label)
                    .height(Length::Fixed(24.0))
                    .padding([0, 10])
                    .on_press(Message::CancelActiveJob),
            );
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
                        widget::text_input("30:365, 7:30, 1:1", self.prune_keep.as_str())
                            .on_input(Message::PruneKeepInput)
                            .width(Length::Fill),
                    )
                    .push(widget::text::caption(
                        "Rules are interval:age in days, ordered from oldest age first: 30:365, 7:30, 1:1 keeps monthly snapshots older than a year, weekly older than a month, and daily older than a day. A second pass removes unreferenced chunks afterwards.",
                    ));
                if let Some(error) = &self.prune_error {
                    content = content.push(views::error_box::<Message>(error.as_str()));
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
            DialogState::StoreManage => Some(
                widget::dialog()
                    .title(fl!("manage-title"))
                    .width(Length::Fixed(640.0))
                    .control(
                        widget::scrollable(views::view_store_manage(self))
                            .height(Length::Fixed(520.0)),
                    )
                    .secondary_action(
                        widget::button::standard(fl!("close"))
                            .on_press(Message::CancelDialog),
                    )
                    .into(),
            ),
            DialogState::Filters { task_id } => Some(self.view_filters_dialog(task_id)),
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
            .unwrap_or(Page::Home);
        let content: Element<_> = match page {
            Page::Home => views::view_home(self),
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
            Message::OpenPage(page) => {
                self.nav.activate_position(page.position());
                let title = self.update_title();
                let mut tasks = vec![title];
                if matches!(page, Page::Stores | Page::Home) && !self.welcome.active {
                    tasks.push(self.refresh_usage_if_stale());
                }
                Task::batch(tasks)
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
                        let usage = self.refresh_usage_if_stale();
                        return Task::batch([check, toast, usage]);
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
            Message::RefreshUsage => return self.refresh_usage(true),
            Message::RefreshStoreUsage(store_id) => return self.load_store_usage(store_id),
            Message::UsageLoaded {
                store_id,
                generation,
                result,
            } => {
                let current = self
                    .usage_generation
                    .get(&store_id)
                    .copied()
                    .unwrap_or(0);
                if generation != current || self.config.store(&store_id).is_none() {
                    if self.usage_reload_after.remove(&store_id)
                        && self.config.store(&store_id).is_some()
                    {
                        self.usage_refreshing.remove(&store_id);
                        return self.load_store_usage(store_id);
                    }
                    self.usage_refreshing.remove(&store_id);
                    if self.config.store(&store_id).is_none() {
                        self.usage.remove(&store_id);
                        self.usage_updated_at.remove(&store_id);
                        self.pending_usage.remove(&store_id);
                    }
                    return Task::none();
                }
                self.usage_refreshing.remove(&store_id);
                self.pending_usage.remove(&store_id);
                self.usage_reload_after.remove(&store_id);
                match result {
                    Ok(usage) => {
                        let mut updated_at = cli::now_epoch();
                        if let Some(store) = self.config.store(&store_id).cloned() {
                            match usage::save_cached_usage(&store, &usage) {
                                Ok(cached_at) => updated_at = cached_at,
                                Err(error) => runtime::log_line(
                                    &self.runtime,
                                    LogKind::Error,
                                    format!(
                                        "Could not save storage usage cache for “{}”: {error}",
                                        store.name
                                    ),
                                ),
                            }
                        }
                        self.usage_updated_at.insert(store_id.clone(), updated_at);
                        self.usage.insert(store_id, LoadState::Loaded(usage));
                    }
                    Err(error) => {
                        if matches!(self.usage.get(&store_id), Some(LoadState::Loaded(_))) {
                            runtime::log_line(
                                &self.runtime,
                                LogKind::Error,
                                format!("Storage usage refresh failed: {error}"),
                            );
                        } else {
                            self.usage.insert(store_id, LoadState::Error(error));
                        }
                    }
                }
                Task::none()
            }
            Message::Manage(message) => return self.update_manage(message),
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
                    .unwrap_or_else(|| "30:365, 7:30, 1:1".to_string());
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
            Message::CancelActiveJob => return self.cancel_active_job(),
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
                    let toast =
                        self.toast_error(fl!("start-at-login-failed", error = error.as_str()));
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
            Message::ResetHostKeys => {
                self.dialog = DialogState::Confirm {
                    title: fl!("settings-reset-host-keys-title"),
                    body: fl!("settings-reset-host-keys-body"),
                    confirm_label: fl!("settings-reset-host-keys-confirm"),
                    destructive: false,
                    action: ConfirmAction::ResetHostKeys,
                };
                Task::none()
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
                            self.task_form
                                .suggest_from_path(&self.config.stores, &self.config.tasks);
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
            Message::EditFilters(id) => return self.open_filters_editor(&id),
            Message::FiltersAction(action) => {
                let before = self.filters_content.text();
                self.filters_content.perform(action);
                if self.filters_content.text() != before {
                    return self.refresh_filters_totals();
                }
                Task::none()
            }
            Message::FiltersQuickAdd(index) => {
                if let Some((_, additions)) = FILTER_PRESETS.get(index) {
                    let current = self.filters_content.text();
                    let next = filters::append_patterns(&current, additions);
                    if next != current {
                        self.filters_content = text_editor::Content::with_text(&next);
                        return self.refresh_filters_totals();
                    }
                }
                Task::none()
            }
            Message::ToggleTreeDir(rel_path) => {
                self.toggle_tree_dir(&rel_path);
                Task::none()
            }
            Message::TreeExclude { rel_path, is_dir } => {
                if self.toggle_tree_exclude(&rel_path, is_dir) {
                    return self.refresh_filters_totals();
                }
                Task::none()
            }
            Message::SaveFilters => return self.save_filters(),
            Message::FiltersScanFinished => Task::none(),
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
                self.filters_error = None;
                self.filters_task_id = None;
                self.tree_dirs.clear();
                self.tree_expanded.clear();
                self.clear_filters_sizes();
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

    /// Log an error to the activity log and stderr, and show it as a toast.
    fn toast_error(&mut self, message: impl Into<String>) -> Task<Message> {
        let message = message.into();
        runtime::log_line(&self.runtime, LogKind::Error, format!("✗ {message}"));
        self.toast(message)
    }

    fn save_config(&mut self) -> Result<(), String> {
        crate::config::save_config_file(&self.config)
    }

    fn save_config_toast(&mut self) -> Task<Message> {
        match self.save_config() {
            Ok(()) => Task::none(),
            Err(error) => {
                let config_path = crate::config::config_path();
                self.toast_error(format!(
                    "Could not save settings: {error} (config file: {})",
                    config_path.display()
                ))
            }
        }
    }

    fn notify(&self, title: &str, body: &str) {
        if !self.config.settings.notifications {
            return;
        }
        #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
        {
            let _ = notify_rust::Notification::new()
                .summary(title)
                .body(body)
                .icon("tech.jptr.duplicacy-gui")
                .appname("Duplicacy GUI")
                .show();
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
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
        let usage = self.refresh_usage_if_stale();
        Task::batch([save, check, usage])
    }

    fn download_cli(&mut self) -> Task<Message> {
        if self.cli_downloading {
            return Task::none();
        }
        #[cfg(windows)]
        {
            let busy = {
                let runtime = self.lock_runtime();
                runtime.active.is_some() || !runtime.queue.is_empty()
            };
            if busy {
                return self.toast(fl!("cli-download-busy"));
            }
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
                JobKind::DeleteBackup { .. } => "Deleting backups",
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
            return self.start_pending_usage();
        }
        if self.cli.resolved.is_none() {
            return self.start_pending_usage();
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

    fn start_pending_usage(&mut self) -> Task<Message> {
        let busy = {
            let runtime = self.lock_runtime();
            runtime.active.is_some() || !runtime.queue.is_empty()
        };
        if busy || self.pending_usage.is_empty() {
            return Task::none();
        }
        let ids: Vec<String> = self.pending_usage.iter().cloned().collect();
        let mut tasks = Vec::new();
        for store_id in ids {
            self.pending_usage.remove(&store_id);
            self.usage_refreshing.remove(&store_id);
            self.usage_reload_after.remove(&store_id);
            tasks.push(self.load_store_usage(store_id));
        }
        Task::batch(tasks)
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
                let page = if self.config.stores.is_empty() {
                    Page::Stores
                } else {
                    Page::Home
                };
                self.nav.activate_position(page.position());
                let save = self.save_config_toast();
                let title = self.update_title();
                let apply = cosmic::task::future(async move {
                    Message::StartAtLoginApplied(autostart::apply(want_autostart).await)
                });
                let mut tasks = vec![save, title, apply];
                if matches!(page, Page::Stores | Page::Home) {
                    tasks.push(self.refresh_usage_if_stale());
                }
                return Task::batch(tasks);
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
                let _ = resolved;
                self.store_form.verifying = true;
                self.store_form.error = None;
                self.store_form.allow_save_anyway = false;
                self.spawn_store_probe(candidate, VerifyPhase::Initial, false)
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
            StoreFormMessage::ImportUseHome(id) => {
                if let Some(home) = dirs::home_dir() {
                    self.store_form
                        .set_import_destination(&id, home.display().to_string());
                }
                Task::none()
            }
            StoreFormMessage::ToggleAdvanced => {
                self.store_form.show_advanced = !self.store_form.show_advanced;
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

    fn spawn_store_probe(
        &self,
        candidate: StoreCandidate,
        phase: VerifyPhase,
        with_encryption: bool,
    ) -> Task<Message> {
        let Some(resolved) = &self.cli.resolved else {
            return Task::none();
        };
        let program = resolved.path.clone();
        let rt = self.runtime.clone();
        cosmic::task::future(async move {
            let probe_repo = cli::probe_repo_dir();
            let _ = std::fs::create_dir_all(probe_repo.join(".duplicacy"));
            let mut args = vec!["-background".to_string(), "info".to_string()];
            if with_encryption {
                args.push("-e".into());
            }
            args.push("-repository".into());
            args.push(probe_repo.display().to_string());
            args.push("-storage-name".into());
            args.push(candidate.store.storage_name.clone());
            args.push(candidate.store.url.clone());
            let cmd = CliCommand {
                program,
                args,
                cwd: probe_repo,
                env: env_for_store(&candidate.store, &candidate.creds),
            };
            let title = if phase == VerifyPhase::PasswordCheck {
                "Verify store password"
            } else {
                "Verify store"
            };
            let result = runtime::run_adhoc(&cmd, rt, title).await;
            let info = cli::parse_storage_info(&result);
            Message::StoreFormVerified(Box::new(StoreVerifyOutcome {
                candidate: Some(candidate),
                info,
                error: None,
                phase,
            }))
        })
    }

    fn finish_store_verified(
        &mut self,
        candidate: StoreCandidate,
        snapshot_ids: Vec<String>,
    ) -> Task<Message> {
        if snapshot_ids.is_empty() || self.store_form.is_editing() {
            self.commit_store(candidate, None)
        } else {
            self.store_form.enter_import(candidate, snapshot_ids);
            Task::none()
        }
    }

    fn on_store_verified(&mut self, outcome: StoreVerifyOutcome) -> Task<Message> {
        self.store_form.verifying = false;
        if let Some(error) = outcome.error {
            self.store_form.error = Some(error);
            self.store_form.allow_save_anyway = false;
            return Task::none();
        }
        let phase = outcome.phase;
        if let Some(error) = &outcome.info.error {
            self.store_form.error = Some(tail_text(error, 8));
            self.store_form.allow_save_anyway =
                phase == VerifyPhase::Initial && outcome.candidate.is_some();
            return Task::none();
        }
        let Some(mut candidate) = outcome.candidate else {
            return Task::none();
        };
        let info = outcome.info.clone();
        self.store_form.allow_save_anyway = false;

        match phase {
            VerifyPhase::Initial => {
                if !info.initialized {
                    runtime::log_line(
                        &self.runtime,
                        LogKind::Info,
                        "Store verified: new storage, it will be initialized when the first task is created",
                    );
                    return self.finish_store_verified(candidate, Vec::new());
                }
                if info.encrypted {
                    let has_password = candidate
                        .creds
                        .get("password")
                        .is_some_and(|password| !password.is_empty());
                    if candidate.store.encrypted && has_password {
                        self.store_form.verifying = true;
                        self.store_form.error = None;
                        return self.spawn_store_probe(
                            candidate,
                            VerifyPhase::PasswordCheck,
                            true,
                        );
                    }
                    self.store_form.encrypted = true;
                    self.store_form.error = Some(
                        "This store already exists and is encrypted with a password. Enter its password to continue."
                            .into(),
                    );
                    return Task::none();
                }
                // Existing unencrypted storage: correct a mistakenly enabled encryption toggle.
                if candidate.store.encrypted || candidate.creds.contains_key("password") {
                    self.store_form.encrypted = false;
                    self.store_form.password.clear();
                    self.store_form.password_confirm.clear();
                }
                candidate.store.encrypted = false;
                candidate.creds.remove("password");
                candidate
                    .store
                    .credential_keys
                    .retain(|key| key != "password");
                runtime::log_line(
                    &self.runtime,
                    LogKind::Info,
                    "Store verified: existing unencrypted Duplicacy storage",
                );
                self.finish_store_verified(candidate, info.snapshot_ids.clone())
            }
            VerifyPhase::PasswordCheck => {
                runtime::log_line(
                    &self.runtime,
                    LogKind::Info,
                    "Store verified: existing encrypted Duplicacy storage",
                );
                candidate.store.encrypted = true;
                self.finish_store_verified(candidate, info.snapshot_ids.clone())
            }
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
            let message = format!(
                "Could not save credentials to {}: {error}",
                crate::secrets::secrets_path_display()
            );
            runtime::log_line(&self.runtime, LogKind::Error, format!("✗ {message}"));
            self.store_form.error = Some(message);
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
        self.invalidate_usage(&store_id, true);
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
                    erasure_coding: crate::config::default_erasure_coding(),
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
            if self.nav.active_data::<Page>() == Some(&Page::Stores) {
                tasks.push(self.load_store_usage(store_id));
            }
        }
        Task::batch(tasks)
    }

    // ------------------------------------------------------------------
    // Tasks
    // ------------------------------------------------------------------

    fn update_task_form(&mut self, message: TaskFormMessage) -> Task<Message> {
        match message {
            TaskFormMessage::SetName(value) => self.task_form.name = value,
            TaskFormMessage::SetStore(index) => {
                self.task_form.store_idx = Some(index);
                if !self.task_form.snapshot_touched && !self.task_form.repo_path.trim().is_empty() {
                    self.task_form
                        .suggest_from_path(&self.config.stores, &self.config.tasks);
                }
            }
            TaskFormMessage::SetRepo(value) => {
                self.task_form.repo_path = value;
                self.task_form
                    .suggest_from_path(&self.config.stores, &self.config.tasks);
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
            TaskFormMessage::SetErasureCodingEnabled(enabled) => {
                if enabled {
                    if self.task_form.erasure_coding.trim().is_empty() {
                        self.task_form.erasure_coding = crate::config::default_erasure_coding();
                    }
                } else {
                    self.task_form.erasure_coding.clear();
                }
            }
            TaskFormMessage::SetErasureCoding(value) => {
                self.task_form.erasure_coding = value;
            }
            TaskFormMessage::ToggleAdvanced => {
                self.task_form.show_advanced = !self.task_form.show_advanced;
            }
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
                    let previous = self.config.task(&task.id).cloned();
                    let needs_reinit = previous.as_ref().is_some_and(|old| {
                        old.repo_path != task.repo_path || old.snapshot_id != task.snapshot_id
                    });
                    if let Some(existing) = self
                        .config
                        .tasks
                        .iter_mut()
                        .find(|existing| existing.id == task.id)
                    {
                        *existing = task.clone();
                        if needs_reinit {
                            existing.init_pending = true;
                            existing.setup_error = None;
                            existing.last_result = None;
                        }
                    }
                    self.dialog = DialogState::None;
                    tasks.push(self.save_config_toast());
                    tasks.push(self.toast(fl!("task-updated-toast")));
                    if needs_reinit {
                        tasks.push(self.start_or_queue_init(&task.id));
                    }
                } else {
                    // A repository that already has a mismatched .duplicacy setup cannot be initialized.
                    if let Some(store) = self.config.store(&task.store_id) {
                        if let PrefsState::Mismatch { detail } =
                            prefs_status(&task.repo_path, store, &task.snapshot_id)
                        {
                            self.task_form.error = Some(detail);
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
        match prefs_status(&task.repo_path, &store, &task.snapshot_id) {
            PrefsState::Missing => {}
            PrefsState::Compatible => {
                if let Some(task) = self.config.task_mut(task_id) {
                    task.init_pending = false;
                    task.setup_error = None;
                }
                runtime::log_line(
                    &self.runtime,
                    LogKind::Info,
                    format!(
                        "Adopted existing .duplicacy repository for “{}” at {}",
                        task.name, task.repo_path
                    ),
                );
                return self.save_config_toast();
            }
            PrefsState::Mismatch { detail } => {
                if let Some(task) = self.config.task_mut(task_id) {
                    task.init_pending = false;
                    task.setup_error = Some(detail);
                }
                let save = self.save_config_toast();
                let toast = self.toast(fl!("task-setup-failed"));
                return Task::batch([save, toast]);
            }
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
                {
                    let mut runtime = self.lock_runtime();
                    if runtime.last_error_store_id.as_deref() == Some(id.as_str()) {
                        runtime.last_error = None;
                        runtime.last_error_task_id = None;
                        runtime.last_error_store_id = None;
                    }
                }
                self.prune_orphan_history();
                self.invalidate_usage(&id, true);
                self.pending_usage.remove(&id);
                self.usage_refreshing.remove(&id);
                self.usage_reload_after.remove(&id);
                self.usage_generation.remove(&id);
                if self.restore.store_id.as_deref() == Some(id.as_str()) {
                    self.restore = RestoreState::default();
                }
                self.secrets.remove(&id);
                if let Err(error) = self.secrets.save() {
                    return self.toast_error(format!(
                        "Could not save credentials to {}: {error}",
                        crate::secrets::secrets_path_display()
                    ));
                }
                let save = self.save_config_toast();
                let toast = self.toast(fl!("store-removed-toast"));
                Task::batch([save, toast])
            }
            ConfirmAction::RemoveTask(id) => {
                self.config.tasks.retain(|task| task.id != id);
                self.config.schedules.retain(|schedule| schedule.task_id != id);
                {
                    let mut runtime = self.lock_runtime();
                    if runtime.last_error_task_id.as_deref() == Some(id.as_str()) {
                        runtime.last_error = None;
                        runtime.last_error_task_id = None;
                        runtime.last_error_store_id = None;
                    }
                    runtime
                        .queue
                        .retain(|job| job.task_id.as_deref() != Some(id.as_str()));
                }
                self.prune_orphan_history();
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
            ConfirmAction::DeleteBackup {
                store_id,
                snapshot_id,
                max_revision,
            } => {
                let jobs = match max_revision {
                    Some(max_revision) => {
                        self.jobs_delete_backup(&store_id, &snapshot_id, max_revision)
                    }
                    None => self.jobs_remove_empty_backup_target(&store_id, &snapshot_id),
                };
                let jobs = match jobs {
                    Ok(jobs) => jobs,
                    Err(error) => return self.toast_error(error),
                };
                let enqueue = self.enqueue_jobs(jobs);
                let toast = self.toast(fl!("manage-delete-queued"));
                Task::batch([enqueue, toast])
            }
            ConfirmAction::ResetHostKeys => {
                let mut paths = vec![cli::probe_repo_dir()
                    .join(".duplicacy")
                    .join("known_hosts")];
                for task in &self.config.tasks {
                    paths.push(
                        Path::new(&task.repo_path)
                            .join(".duplicacy")
                            .join("known_hosts"),
                    );
                }
                for path in paths {
                    let _ = std::fs::remove_file(path);
                }
                runtime::log_line(
                    &self.runtime,
                    LogKind::Info,
                    "Cleared saved SFTP host keys for the probe store and all task repositories",
                );
                self.toast(fl!("settings-reset-host-keys-done"))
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
        for job in &mut jobs {
            job.scheduled = true;
        }
        Ok(jobs)
    }

    // ------------------------------------------------------------------
    // Restore
    // ------------------------------------------------------------------

    fn cancel_active_job(&mut self) -> Task<Message> {
        let (title, removed, restore) = {
            let mut runtime = self.lock_runtime();
            let Some(active) = runtime.active.as_mut() else {
                return Task::none();
            };
            if active.cancel.swap(true, Ordering::Relaxed) {
                return Task::none();
            }
            let restore = active.kind == JobKind::Restore;
            active.status_line = if restore {
                fl!("restore-cancelling")
            } else {
                fl!("task-cancelling")
            };
            let title = active.title.clone();
            let task_id = active.task_id.clone();
            let store_id = active.store_id.clone();
            let before = runtime.queue.len();
            if restore {
                runtime.queue.retain(|job| job.kind != JobKind::Restore);
            } else if let Some(task_id) = task_id.as_deref() {
                runtime
                    .queue
                    .retain(|job| job.task_id.as_deref() != Some(task_id));
            } else if let Some(store_id) = store_id.as_deref() {
                runtime.queue.retain(|job| {
                    !(job.task_id.is_none() && job.store_id.as_deref() == Some(store_id))
                });
            }
            let removed = before.saturating_sub(runtime.queue.len());
            (title, removed, restore)
        };
        if removed > 0 {
            runtime::log_line(
                &self.runtime,
                LogKind::Info,
                format!("Removed {removed} queued job(s)"),
            );
        }
        let label = if restore {
            fl!("restore-cancelling")
        } else {
            fl!("task-cancelling")
        };
        runtime::log_line(
            &self.runtime,
            LogKind::Info,
            format!("Cancelling {}: {title}", if restore { "restore" } else { "task" }),
        );
        self.toast(label)
    }

    fn update_restore(&mut self, message: RestoreMessage) -> Task<Message> {
        match message {
            RestoreMessage::SelectStore(store_id) => {
                self.restore.reset_for_store(Some(store_id.clone()));
                return self.load_store_backups(store_id);
            }
            RestoreMessage::SelectStoreIndex(index) => {
                if let Some(store_id) = self.config.stores.get(index).map(|store| store.id.clone()) {
                    return self.update_restore(RestoreMessage::SelectStore(store_id));
                }
            }
            RestoreMessage::RefreshStoreBackups => {
                if let Some(store_id) = self.restore.store_id.clone() {
                    self.restore.reset_for_snapshot(None, String::new());
                    return self.load_store_backups(store_id);
                }
            }
            RestoreMessage::SelectSnapshotId(snapshot_id) => {
                let Some(store_id) = self.restore.store_id.clone() else {
                    return Task::none();
                };
                let destination = self.default_restore_destination(&store_id, &snapshot_id);
                self.restore
                    .reset_for_snapshot(Some(snapshot_id.clone()), destination);
                return self.load_snapshots(store_id, snapshot_id);
            }
            RestoreMessage::SelectSnapshotIdIndex(index) => {
                let snapshot_id = match &self.restore.snapshot_ids {
                    LoadState::Loaded(ids) => ids.get(index).cloned(),
                    _ => None,
                };
                if let Some(snapshot_id) = snapshot_id {
                    return self.update_restore(RestoreMessage::SelectSnapshotId(snapshot_id));
                }
            }
            RestoreMessage::RefreshSnapshots => {
                if let (Some(store_id), Some(snapshot_id)) = (
                    self.restore.store_id.clone(),
                    self.restore.snapshot_id.clone(),
                ) {
                    self.restore.snapshots = LoadState::Idle;
                    self.restore.selected_revision = None;
                    self.restore.tree = LoadState::Idle;
                    self.restore.expanded_dirs.clear();
                    self.restore.selected_entries.clear();
                    self.restore.error = None;
                    return self.load_snapshots(store_id, snapshot_id);
                }
            }
            RestoreMessage::SelectRevision(revision) => {
                if let (Some(store_id), Some(snapshot_id)) = (
                    self.restore.store_id.clone(),
                    self.restore.snapshot_id.clone(),
                ) {
                    self.restore.selected_revision = Some(revision);
                    self.restore.tree = LoadState::Idle;
                    self.restore.expanded_dirs.clear();
                    self.restore.selected_entries.clear();
                    self.restore.error = None;
                    return self.load_files(store_id, snapshot_id, revision);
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
            RestoreMessage::ToggleDir(path) => {
                if !self.restore.expanded_dirs.remove(&path) {
                    self.restore.expanded_dirs.insert(path);
                }
            }
            RestoreMessage::ToggleEntry(path) => {
                let prefix = format!("{path}/");
                if self.restore.selected_entries.remove(&path) {
                    self.restore
                        .selected_entries
                        .retain(|entry| !entry.starts_with(&prefix));
                } else {
                    self.restore
                        .selected_entries
                        .retain(|entry| !entry.starts_with(&prefix));
                    self.restore.selected_entries.insert(path);
                }
            }
            RestoreMessage::SelectAllVisible => {
                if let LoadState::Loaded(tree) = &self.restore.tree {
                    if self.restore.filter.trim().is_empty() {
                        let paths: Vec<String> = tree
                            .roots
                            .iter()
                            .map(|node| node.path.clone())
                            .collect();
                        self.restore.selected_entries.extend(paths);
                    } else {
                        let filter = self.restore.filter.clone();
                        let paths: Vec<String> = tree
                            .matching_files(&filter)
                            .into_iter()
                            .map(|(path, _)| path.to_string())
                            .collect();
                        self.restore.selected_entries.extend(paths);
                    }
                }
            }
            RestoreMessage::ClearFiles => self.restore.selected_entries.clear(),
            RestoreMessage::SetDestination(value) => self.restore.destination = value,
            RestoreMessage::BrowseDestination => {
                return Self::pick_folder(FolderTarget::RestoreDest, fl!("restore-choose-folder"));
            }
            RestoreMessage::SetOverwrite(value) => self.restore.overwrite = value,
            RestoreMessage::SetDelete(value) => self.restore.delete_extras = value,
            RestoreMessage::SetIgnoreOwner(value) => self.restore.ignore_owner = value,
            RestoreMessage::SetThreads(value) => self.restore.threads = value,
            RestoreMessage::StartRestore => return self.start_restore(),
            RestoreMessage::StoreBackupsLoaded { store_id, result } => {
                if self.restore.store_id.as_deref() != Some(store_id.as_str()) {
                    return Task::none();
                }
                self.restore.snapshot_ids = match result {
                    Ok(ids) => LoadState::Loaded(ids),
                    Err(error) => LoadState::Error(error),
                };
            }
            RestoreMessage::SnapshotsLoaded {
                store_id,
                snapshot_id,
                result,
            } => {
                if self.restore.store_id.as_deref() != Some(store_id.as_str())
                    || self.restore.snapshot_id.as_deref() != Some(snapshot_id.as_str())
                {
                    return Task::none();
                }
                match result {
                    Ok(snapshots) => {
                        let latest = snapshots.first().map(|snapshot| snapshot.revision);
                        self.restore.snapshots = LoadState::Loaded(snapshots);
                        if let Some(revision) = latest {
                            self.restore.selected_revision = Some(revision);
                            return self.load_files(store_id, snapshot_id, revision);
                        }
                    }
                    Err(error) => self.restore.snapshots = LoadState::Error(error),
                }
            }
            RestoreMessage::FilesLoaded {
                store_id,
                snapshot_id,
                revision,
                result,
            } => {
                if self.restore.store_id.as_deref() == Some(store_id.as_str())
                    && self.restore.snapshot_id.as_deref() == Some(snapshot_id.as_str())
                    && self.restore.selected_revision == Some(revision)
                {
                    self.restore.tree = match result {
                        Ok(tree) => LoadState::Loaded(tree),
                        Err(error) => LoadState::Error(error),
                    };
                }
            }
        }
        Task::none()
    }

    fn default_restore_destination(&self, store_id: &str, snapshot_id: &str) -> String {
        if let Some(task) = self
            .config
            .tasks
            .iter()
            .find(|task| task.store_id == store_id && task.snapshot_id == snapshot_id)
        {
            return task.repo_path.clone();
        }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        home.join("Restore")
            .join(crate::store_form::safe_folder_name(snapshot_id))
            .display()
            .to_string()
    }

    fn load_store_backups(&mut self, store_id: String) -> Task<Message> {
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.restore.snapshot_ids = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.restore.snapshot_ids = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        self.restore.snapshot_ids = LoadState::Loading;
        self.restore.error = None;
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let probe_repo = cli::probe_repo_dir();
            let _ = std::fs::create_dir_all(probe_repo.join(".duplicacy"));
            let mut args = vec!["-background".to_string(), "info".to_string()];
            if store.encrypted {
                args.push("-e".into());
            }
            args.push("-repository".into());
            args.push(probe_repo.display().to_string());
            args.push("-storage-name".into());
            args.push(store.storage_name.clone());
            args.push(store.url.clone());
            let cmd = CliCommand {
                program: resolved.path,
                args,
                cwd: probe_repo,
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List backups in store").await;
            let outcome = if result.success {
                let info = cli::parse_storage_info(&result);
                if let Some(error) = info.error {
                    Err(tail_text(&error, 8))
                } else if !info.initialized {
                    Ok(Vec::new())
                } else {
                    let mut ids = info.snapshot_ids;
                    ids.sort();
                    ids.dedup();
                    Ok(ids)
                }
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Restore(RestoreMessage::StoreBackupsLoaded {
                store_id,
                result: outcome,
            })
        })
    }

    fn load_snapshots(&mut self, store_id: String, snapshot_id: String) -> Task<Message> {
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.restore.snapshots = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.restore.snapshots = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        let scratch = restore_scratch_dir(&store, &snapshot_id);
        if let Err(error) = write_restore_prefs(&scratch, &store, &snapshot_id) {
            self.restore.snapshots = LoadState::Error(error);
            return Task::none();
        }
        self.restore.snapshots = LoadState::Loading;
        self.restore.selected_revision = None;
        self.restore.tree = LoadState::Idle;
        self.restore.expanded_dirs.clear();
        self.restore.selected_entries.clear();
        self.restore.error = None;
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program: resolved.path,
                args: vec![
                    "-background".to_string(),
                    "list".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: scratch,
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List revisions").await;
            let outcome = if result.success {
                Ok(cli::parse_snapshots(&result.lines))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Restore(RestoreMessage::SnapshotsLoaded {
                store_id,
                snapshot_id,
                result: outcome,
            })
        })
    }

    fn load_files(
        &mut self,
        store_id: String,
        snapshot_id: String,
        revision: u32,
    ) -> Task<Message> {
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.restore.tree = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.restore.tree = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        let scratch = restore_scratch_dir(&store, &snapshot_id);
        if let Err(error) = write_restore_prefs(&scratch, &store, &snapshot_id) {
            self.restore.tree = LoadState::Error(error);
            return Task::none();
        }
        self.restore.tree = LoadState::Loading;
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program: resolved.path,
                args: vec![
                    "-background".to_string(),
                    "list".to_string(),
                    "-r".to_string(),
                    revision.to_string(),
                    "-files".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: scratch,
                env,
            };
            let result = runtime::run_adhoc_quiet(&cmd, rt, "List files in snapshot").await;
            let outcome = if result.success {
                let files = cli::parse_files(&result.lines);
                Ok(RestoreTree::from_files(&files))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Restore(RestoreMessage::FilesLoaded {
                store_id,
                snapshot_id,
                revision,
                result: outcome,
            })
        })
    }

    fn start_restore(&mut self) -> Task<Message> {
        self.restore.error = None;
        let Some(store_id) = self.restore.store_id.clone() else {
            self.restore.error = Some("Choose a store first.".into());
            return Task::none();
        };
        let Some(snapshot_id) = self.restore.snapshot_id.clone() else {
            self.restore.error = Some("Choose a backup to restore.".into());
            return Task::none();
        };
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.restore.error = Some(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(revision) = self.restore.selected_revision else {
            self.restore.error = Some(fl!("restore-no-revision"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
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
            self.restore
                .error = Some(format!("Could not create {}: {error}", dest_path.display()));
            return Task::none();
        }
        if let Err(error) = ensure_restore_prefs(&dest_path, &store, &snapshot_id) {
            self.restore.error = Some(error);
            return Task::none();
        }
        let patterns = match &self.restore.tree {
            LoadState::Loaded(tree) => tree.patterns_for(&self.restore.selected_entries),
            _ => Vec::new(),
        };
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
        let matching_task_id = self
            .config
            .tasks
            .iter()
            .find(|task| task.store_id == store.id && task.snapshot_id == snapshot_id)
            .map(|task| task.id.clone());
        let job = QueuedJob {
            title: format!(
                "Restore “{snapshot_id}” from “{}” to revision {revision}",
                store.name
            ),
            kind: JobKind::Restore,
            task_id: matching_task_id,
            store_id: Some(store.id.clone()),
                scheduled: false,
            cmd: CliCommand {
                program: resolved.path,
                args,
                cwd: dest_path,
                env: env_for_store(&store, &self.secrets.get(&store.id)),
            },
        };
        self.enqueue_jobs(vec![job])
    }

    // ------------------------------------------------------------------
    // Usage graphs
    // ------------------------------------------------------------------

    fn prune_orphan_history(&mut self) {
        let task_ids: BTreeSet<String> = self.config.tasks.iter().map(|task| task.id.clone()).collect();
        let task_labels: BTreeSet<String> = self
            .config
            .tasks
            .iter()
            .flat_map(|task| [task.name.clone(), task.snapshot_id.clone()])
            .collect();
        let store_ids: BTreeSet<String> = self.config.stores.iter().map(|store| store.id.clone()).collect();
        let store_labels: BTreeSet<String> = self
            .config
            .stores
            .iter()
            .flat_map(|store| [store.name.clone(), store.storage_name.clone()])
            .collect();
        if history::prune_orphans(
            &mut self.history,
            &task_ids,
            &task_labels,
            &store_ids,
            &store_labels,
        ) {
            if let Err(error) = history::save_history(&self.history) {
                runtime::log_line(
                    &self.runtime,
                    LogKind::Error,
                    format!("Could not save run history: {error}"),
                );
            }
            runtime::log_line(
                &self.runtime,
                LogKind::Info,
                "Removed history entries for deleted tasks or stores",
            );
        }
    }

    fn load_usage_cache(&mut self) {
        for store in &self.config.stores {
            if let Some(cached) = usage::load_cached_usage(store) {
                self.usage
                    .insert(store.id.clone(), LoadState::Loaded(cached.usage));
                self.usage_updated_at
                    .insert(store.id.clone(), cached.cached_at);
            }
        }
    }

    fn invalidate_usage(&mut self, store_id: &str, remove_cache: bool) {
        let next = self
            .usage_generation
            .get(store_id)
            .copied()
            .unwrap_or(0)
            .wrapping_add(1);
        self.usage_generation.insert(store_id.to_string(), next);
        self.usage.remove(store_id);
        self.usage_updated_at.remove(store_id);
        if self.usage_refreshing.contains(store_id) {
            self.usage_reload_after.insert(store_id.to_string());
        } else {
            self.pending_usage.remove(store_id);
        }
        if remove_cache {
            usage::remove_cached_usage(store_id);
        }
    }

    fn refresh_usage_if_stale(&mut self) -> Task<Message> {
        let now = cli::now_epoch();
        let store_ids: Vec<String> = self
            .config
            .stores
            .iter()
            .filter(|store| {
                !self.usage_refreshing.contains(&store.id)
                    && match self.usage.get(&store.id) {
                        Some(LoadState::Loading) => false,
                        Some(LoadState::Loaded(_)) => {
                            usage::cache_is_stale(
                                self.usage_updated_at.get(&store.id).copied(),
                                now,
                            )
                        }
                        Some(LoadState::Idle) | Some(LoadState::Error(_)) | None => true,
                    }
            })
            .map(|store| store.id.clone())
            .collect();
        let tasks: Vec<Task<Message>> = store_ids
            .into_iter()
            .map(|store_id| self.load_store_usage(store_id))
            .collect();
        Task::batch(tasks)
    }

    fn refresh_usage(&mut self, force: bool) -> Task<Message> {
        let store_ids: Vec<String> = self
            .config
            .stores
            .iter()
            .filter(|store| {
                !self.usage_refreshing.contains(&store.id)
                    && (force
                        || !matches!(
                            self.usage.get(&store.id),
                            Some(LoadState::Loading) | Some(LoadState::Loaded(_))
                        ))
            })
            .map(|store| store.id.clone())
            .collect();
        let tasks: Vec<Task<Message>> = store_ids
            .into_iter()
            .map(|store_id| self.load_store_usage(store_id))
            .collect();
        Task::batch(tasks)
    }

    fn load_store_usage(&mut self, store_id: String) -> Task<Message> {
        if self.usage_refreshing.contains(&store_id) {
            return Task::none();
        }
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.usage_refreshing.remove(&store_id);
            self.pending_usage.remove(&store_id);
            self.usage_reload_after.remove(&store_id);
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.usage_refreshing.remove(&store_id);
            self.pending_usage.remove(&store_id);
            self.usage_reload_after.remove(&store_id);
            if !matches!(self.usage.get(&store_id), Some(LoadState::Loaded(_))) {
                self.usage.insert(store_id, LoadState::Error(fl!("store-need-cli")));
            }
            return Task::none();
        };
        let busy = {
            let runtime = self.lock_runtime();
            runtime.active.is_some() || !runtime.queue.is_empty()
        };
        if busy {
            self.pending_usage.insert(store_id.clone());
            self.usage_refreshing.insert(store_id.clone());
            if !matches!(self.usage.get(&store_id), Some(LoadState::Loaded(_))) {
                self.usage.insert(store_id, LoadState::Loading);
            }
            return Task::none();
        }
        self.pending_usage.remove(&store_id);
        self.usage_reload_after.remove(&store_id);
        self.usage_refreshing.insert(store_id.clone());
        let scratch = restore_scratch_dir(&store, "__usage__");
        if let Err(error) = write_restore_prefs(&scratch, &store, "duplicacy-gui-usage") {
            self.usage_refreshing.remove(&store_id);
            if matches!(self.usage.get(&store_id), Some(LoadState::Loaded(_))) {
                runtime::log_line(
                    &self.runtime,
                    LogKind::Error,
                    format!("Could not prepare storage usage check: {error}"),
                );
            } else {
                self.usage.insert(store_id, LoadState::Error(error));
            }
            return Task::none();
        }
        if !matches!(self.usage.get(&store_id), Some(LoadState::Loaded(_))) {
            self.usage.insert(store_id.clone(), LoadState::Loading);
        }
        let generation = self
            .usage_generation
            .get(&store_id)
            .copied()
            .unwrap_or(0);
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program: resolved.path,
                args: vec![
                    "-background".to_string(),
                    "check".to_string(),
                    "-tabular".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: scratch,
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "Load storage usage").await;
            let outcome = if result.success {
                Ok(usage::parse_store_usage(&result.lines))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::UsageLoaded {
                store_id,
                generation,
                result: outcome,
            }
        })
    }

    // ------------------------------------------------------------------
    // Store management
    // ------------------------------------------------------------------

    fn update_manage(&mut self, message: ManageMessage) -> Task<Message> {
        match message {
            ManageMessage::Open(store_id) => {
                self.manage.reset_for_store(Some(store_id.clone()));
                self.manage.keep = "30:365, 7:30, 1:1".to_string();
                self.dialog = DialogState::StoreManage;
                return self.load_manage_backups(store_id);
            }
            ManageMessage::RefreshBackups => {
                if let Some(store_id) = self.manage.store_id.clone() {
                    self.manage.reset_backup(None);
                    return self.load_manage_backups(store_id);
                }
            }
            ManageMessage::SelectBackup(snapshot_id) => {
                let Some(store_id) = self.manage.store_id.clone() else {
                    return Task::none();
                };
                self.manage.reset_backup(Some(snapshot_id.clone()));
                return self.load_manage_snapshots(store_id, snapshot_id);
            }
            ManageMessage::SelectBackupIndex(index) => {
                let snapshot_id = match &self.manage.backups {
                    LoadState::Loaded(ids) => ids.get(index).cloned(),
                    _ => None,
                };
                if let Some(snapshot_id) = snapshot_id {
                    return self.update_manage(ManageMessage::SelectBackup(snapshot_id));
                }
            }
            ManageMessage::SetKeep(value) => self.manage.keep = value,
            ManageMessage::Prune => {
                let (Some(store_id), Some(snapshot_id)) = (
                    self.manage.store_id.clone(),
                    self.manage.selected_backup.clone(),
                ) else {
                    self.manage.error = Some(fl!("manage-choose-backup"));
                    return Task::none();
                };
                match self.jobs_prune_backup(&store_id, &snapshot_id, &self.manage.keep) {
                    Ok(jobs) => {
                        self.dialog = DialogState::None;
                        self.manage.error = None;
                        let enqueue = self.enqueue_jobs(jobs);
                        let toast = self.toast(fl!("prune-queued"));
                        return Task::batch([enqueue, toast]);
                    }
                    Err(error) => self.manage.error = Some(error),
                }
            }
            ManageMessage::Delete => {
                let (Some(store_id), Some(snapshot_id)) = (
                    self.manage.store_id.clone(),
                    self.manage.selected_backup.clone(),
                ) else {
                    self.manage.error = Some(fl!("manage-choose-backup"));
                    return Task::none();
                };
                let max_revision = match &self.manage.snapshots {
                    LoadState::Loaded(snapshots) => {
                        snapshots.iter().map(|snapshot| snapshot.revision).max()
                    }
                    _ => {
                        self.manage.error = Some(fl!("manage-load-revisions-first"));
                        return Task::none();
                    }
                };
                let store_name = self
                    .config
                    .store(&store_id)
                    .map(|store| store.name.clone())
                    .unwrap_or_else(|| store_id.clone());
                let body = if max_revision.is_some() {
                    format!(
                        "Delete backup “{snapshot_id}” from “{store_name}” permanently? This removes every revision, unreferenced chunks, and the backup target from the store. Other backups are kept, and chunks still used by them are not deleted. This cannot be undone."
                    )
                } else {
                    format!(
                        "Remove the empty backup target “{snapshot_id}” from “{store_name}” permanently? It has no revisions left, so only the leftover target is removed. This cannot be undone."
                    )
                };
                self.dialog = DialogState::Confirm {
                    title: fl!("manage-delete-title"),
                    body,
                    confirm_label: fl!("manage-delete-confirm"),
                    destructive: true,
                    action: ConfirmAction::DeleteBackup {
                        store_id,
                        snapshot_id,
                        max_revision,
                    },
                };
            }
            ManageMessage::BackupsLoaded { store_id, result } => {
                if self.manage.store_id.as_deref() != Some(store_id.as_str()) {
                    return Task::none();
                }
                self.manage.backups = match result {
                    Ok(ids) => LoadState::Loaded(ids),
                    Err(error) => LoadState::Error(error),
                };
            }
            ManageMessage::SnapshotsLoaded {
                store_id,
                snapshot_id,
                result,
            } => {
                if self.manage.store_id.as_deref() == Some(store_id.as_str())
                    && self.manage.selected_backup.as_deref() == Some(snapshot_id.as_str())
                {
                    self.manage.snapshots = match result {
                        Ok(snapshots) => LoadState::Loaded(snapshots),
                        Err(error) => LoadState::Error(error),
                    };
                }
            }
        }
        Task::none()
    }

    fn load_manage_backups(&mut self, store_id: String) -> Task<Message> {
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.manage.backups = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.manage.backups = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        self.manage.backups = LoadState::Loading;
        self.manage.error = None;
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let probe_repo = cli::probe_repo_dir();
            let _ = std::fs::create_dir_all(probe_repo.join(".duplicacy"));
            let mut args = vec!["-background".to_string(), "info".to_string()];
            if store.encrypted {
                args.push("-e".into());
            }
            args.push("-repository".into());
            args.push(probe_repo.display().to_string());
            args.push("-storage-name".into());
            args.push(store.storage_name.clone());
            args.push(store.url.clone());
            let cmd = CliCommand {
                program: resolved.path,
                args,
                cwd: probe_repo,
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List backups in store").await;
            let outcome = if result.success {
                let info = cli::parse_storage_info(&result);
                if let Some(error) = info.error {
                    Err(tail_text(&error, 8))
                } else if !info.initialized {
                    Ok(Vec::new())
                } else {
                    let mut ids = info.snapshot_ids;
                    ids.sort();
                    ids.dedup();
                    Ok(ids)
                }
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Manage(ManageMessage::BackupsLoaded {
                store_id,
                result: outcome,
            })
        })
    }

    fn load_manage_snapshots(
        &mut self,
        store_id: String,
        snapshot_id: String,
    ) -> Task<Message> {
        let Some(store) = self.config.store(&store_id).cloned() else {
            self.manage.snapshots = LoadState::Error(fl!("task-store-missing"));
            return Task::none();
        };
        let Some(resolved) = self.cli.resolved.clone() else {
            self.manage.snapshots = LoadState::Error(fl!("store-need-cli"));
            return Task::none();
        };
        let scratch = restore_scratch_dir(&store, &snapshot_id);
        if let Err(error) = write_restore_prefs(&scratch, &store, &snapshot_id) {
            self.manage.snapshots = LoadState::Error(error);
            return Task::none();
        }
        self.manage.snapshots = LoadState::Loading;
        self.manage.error = None;
        let rt = self.runtime.clone();
        let env = env_for_store(&store, &self.secrets.get(&store.id));
        cosmic::task::future(async move {
            let cmd = CliCommand {
                program: resolved.path,
                args: vec![
                    "-background".to_string(),
                    "list".to_string(),
                    "-storage".to_string(),
                    store.storage_name.clone(),
                ],
                cwd: scratch,
                env,
            };
            let result = runtime::run_adhoc(&cmd, rt, "List revisions in store backup").await;
            let outcome = if result.success {
                Ok(cli::parse_snapshots(&result.lines))
            } else {
                Err(tail_text(&result.text(), 8))
            };
            Message::Manage(ManageMessage::SnapshotsLoaded {
                store_id,
                snapshot_id,
                result: outcome,
            })
        })
    }

    fn jobs_prune_backup(
        &self,
        store_id: &str,
        snapshot_id: &str,
        keep: &str,
    ) -> Result<Vec<QueuedJob>, String> {
        let store = self
            .config
            .store(store_id)
            .ok_or_else(|| "The store no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let pairs = parse_keep_pairs(keep)?;
        let scratch = restore_scratch_dir(store, snapshot_id);
        write_restore_prefs(&scratch, store, snapshot_id)?;
        let env = env_for_store(store, &self.secrets.get(&store.id));
        let mut first_args = vec![
            "-background".to_string(),
            "prune".to_string(),
            "-id".to_string(),
            snapshot_id.to_string(),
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
                title: format!("Prune backup “{snapshot_id}” in “{}”", store.name),
                kind: JobKind::Prune { second_pass: false },
                task_id: None,
                store_id: Some(store.id.clone()),
                scheduled: false,
                cmd: CliCommand {
                    program: program.clone(),
                    args: first_args,
                    cwd: scratch.clone(),
                    env: env.clone(),
                },
            },
            QueuedJob {
                title: format!("Clean up unreferenced chunks in “{}”", store.name),
                kind: JobKind::Prune { second_pass: true },
                task_id: None,
                store_id: Some(store.id.clone()),
                scheduled: false,
                cmd: CliCommand {
                    program,
                    args: second_args,
                    cwd: scratch,
                    env,
                },
            },
        ])
    }

    fn jobs_delete_backup(
        &self,
        store_id: &str,
        snapshot_id: &str,
        max_revision: u32,
    ) -> Result<Vec<QueuedJob>, String> {
        let store = self
            .config
            .store(store_id)
            .ok_or_else(|| "The store no longer exists.".to_string())?;
        let program = self.cli_program()?;
        let scratch = restore_scratch_dir(store, snapshot_id);
        write_restore_prefs(&scratch, store, snapshot_id)?;
        let env = env_for_store(store, &self.secrets.get(&store.id));
        let first_args = vec![
            "-background".to_string(),
            "prune".to_string(),
            "-id".to_string(),
            snapshot_id.to_string(),
            "-r".to_string(),
            format!("1-{max_revision}"),
            "-exclusive".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        let second_args = vec![
            "-background".to_string(),
            "prune".to_string(),
            "-storage".to_string(),
            store.storage_name.clone(),
        ];
        let mut jobs = vec![
            QueuedJob {
                title: format!("Delete backup “{snapshot_id}” from “{}”", store.name),
                kind: JobKind::DeleteBackup { second_pass: false },
                task_id: None,
                store_id: Some(store.id.clone()),
                scheduled: false,
                cmd: CliCommand {
                    program: program.clone(),
                    args: first_args,
                    cwd: scratch.clone(),
                    env: env.clone(),
                },
            },
            QueuedJob {
                title: format!("Clean up unreferenced chunks in “{}”", store.name),
                kind: JobKind::DeleteBackup { second_pass: true },
                task_id: None,
                store_id: Some(store.id.clone()),
                scheduled: false,
                cmd: CliCommand {
                    program,
                    args: second_args,
                    cwd: scratch,
                    env,
                },
            },
        ];
        if let Some(cleanup) = self.cleanup_backup_target_job(store, snapshot_id, true)? {
            jobs.push(cleanup);
        }
        Ok(jobs)
    }

    fn jobs_remove_empty_backup_target(
        &self,
        store_id: &str,
        snapshot_id: &str,
    ) -> Result<Vec<QueuedJob>, String> {
        let store = self
            .config
            .store(store_id)
            .ok_or_else(|| "The store no longer exists.".to_string())?;
        match self.cleanup_backup_target_job(store, snapshot_id, false)? {
            Some(job) => Ok(vec![job]),
            None => Err(fl!("manage-delete-unsupported")),
        }
    }

    fn cleanup_backup_target_job(
        &self,
        store: &Store,
        snapshot_id: &str,
        second_pass: bool,
    ) -> Result<Option<QueuedJob>, String> {
        let Some(cmd) = self.cleanup_target_command(store, snapshot_id)? else {
            return Ok(None);
        };
        Ok(Some(QueuedJob {
            title: format!(
                "Remove backup target “{snapshot_id}” from “{}”",
                store.name
            ),
            kind: JobKind::DeleteBackup { second_pass },
            task_id: None,
            store_id: Some(store.id.clone()),
                scheduled: false,
            cmd,
        }))
    }

    fn cleanup_target_command(
        &self,
        store: &Store,
        snapshot_id: &str,
    ) -> Result<Option<CliCommand>, String> {
        validate_snapshot_id(snapshot_id)?;
        if let Some(root) = local_storage_root(&store.url) {
            return local_remove_target_command(&root, snapshot_id).map(Some);
        }
        let url = store.url.trim();
        if url.starts_with("sftp://") || url.starts_with("sftpc://") {
            #[cfg(unix)]
            {
                return self
                    .sftp_remove_target_command(store, snapshot_id)
                    .map(Some);
            }
            #[cfg(not(unix))]
            {
                return Ok(None);
            }
        }
        Ok(None)
    }

    #[cfg(unix)]
    fn sftp_remove_target_command(
        &self,
        store: &Store,
        snapshot_id: &str,
    ) -> Result<CliCommand, String> {
        let target = parse_sftp_url(&store.url)
            .ok_or_else(|| "Could not parse the SFTP storage URL.".to_string())?;
        let base = target.path.trim_end_matches('/');
        let remote_path = if base.is_empty() {
            if target.path.starts_with('/') {
                format!("/snapshots/{snapshot_id}")
            } else {
                format!("snapshots/{snapshot_id}")
            }
        } else {
            format!("{base}/snapshots/{snapshot_id}")
        };
        if remote_path.contains(['\n', '\r']) {
            return Err("The backup target path contains an unsupported newline.".into());
        }
        let scratch = restore_scratch_dir(store, snapshot_id);
        std::fs::create_dir_all(&scratch)
            .map_err(|error| format!("Could not create {}: {error}", scratch.display()))?;
        let batch_path = scratch.join("remove-target.sftp");
        let escaped = remote_path.replace('\\', "\\\\").replace('"', "\\\"");
        std::fs::write(&batch_path, format!("rmdir \"{escaped}\"\n"))
            .map_err(|error| format!("Could not write {}: {error}", batch_path.display()))?;
        let askpass = ensure_askpass_script()?;
        let data_dir = cli::app_data_dir();
        std::fs::create_dir_all(&data_dir)
            .map_err(|error| format!("Could not create {}: {error}", data_dir.display()))?;
        let known_hosts = cli::probe_repo_dir()
            .join(".duplicacy")
            .join("known_hosts");
        if let Some(parent) = known_hosts.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        let mut args = vec![
            "-b".to_string(),
            batch_path.display().to_string(),
        ];
        if target.port != 22 {
            args.push("-P".into());
            args.push(target.port.to_string());
        }
        let creds = self.secrets.get(&store.id);
        if let Some(key_file) = creds.get("ssh_key_file").filter(|value| !value.is_empty()) {
            args.push("-i".into());
            args.push(key_file.clone());
        }
        args.push("-o".into());
        args.push(format!(
            "UserKnownHostsFile={}",
            known_hosts.display()
        ));
        args.push("-o".into());
        args.push("StrictHostKeyChecking=accept-new".into());
        args.push("-o".into());
        args.push("ConnectTimeout=15".into());
        args.push("-o".into());
        args.push("NumberOfPasswordPrompts=1".into());
        args.push("-o".into());
        args.push("BatchMode=no".into());
        if target.user.is_empty() {
            args.push(target.host);
        } else {
            args.push(format!("{}@{}", target.user, target.host));
        }

        let mut env = Vec::new();
        if let Some(password) = creds
            .get("ssh_password")
            .filter(|value| !value.is_empty())
        {
            env.push((
                "DUPLICACY_GUI_SSH_PASSWORD".to_string(),
                password.clone(),
            ));
        }
        if let Some(passphrase) = creds
            .get("ssh_passphrase")
            .filter(|value| !value.is_empty())
        {
            env.push((
                "DUPLICACY_GUI_SSH_PASSPHRASE".to_string(),
                passphrase.clone(),
            ));
        }
        env.push((
            "SSH_ASKPASS".to_string(),
            askpass.display().to_string(),
        ));
        env.push(("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()));
        env.push(("DISPLAY".to_string(), "duplicacy-gui".to_string()));

        Ok(CliCommand {
            program: PathBuf::from("sftp"),
            args,
            cwd: data_dir,
            env,
        })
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
        let erasure_coding = task.erasure_coding.trim();
        if !erasure_coding.is_empty() {
            args.push("-erasure-coding".into());
            args.push(erasure_coding.to_string());
        }
        args.push(task.snapshot_id.clone());
        args.push(store.url.clone());
        Ok(QueuedJob {
            title: format!("Set up “{}”", task.name),
            kind: JobKind::InitTask,
            task_id: Some(task.id.clone()),
            store_id: Some(store.id.clone()),
                scheduled: false,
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
            store_id: Some(store.id.clone()),
                scheduled: false,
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
            store_id: Some(store.id.clone()),
                scheduled: false,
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
                store_id: Some(store.id.clone()),
                scheduled: false,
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
                store_id: Some(store.id.clone()),
                scheduled: false,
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
        let mut start_job: Option<(QueuedJob, std::sync::Arc<AtomicBool>)> = None;
        let mut queued_titles = Vec::new();
        {
            let mut runtime = self.lock_runtime();
            for job in jobs {
                if runtime.active.is_none() && runtime.queue.is_empty() && start_job.is_none() {
                    let active = runtime::make_active(&job);
                    let cancel = active.cancel.clone();
                    runtime.active = Some(active);
                    start_job = Some((job, cancel));
                } else {
                    queued_titles.push(job.title.clone());
                    runtime.queue.push_back(job);
                }
            }
        }
        // Log after releasing the runtime lock (log_line locks it internally).
        for title in queued_titles {
            runtime::log_line(
                &self.runtime,
                LogKind::Info,
                format!("Queued: {title}"),
            );
        }
        match start_job {
            Some((job, cancel)) => self.spawn_job(job, cancel),
            None => Task::none(),
        }
    }

    fn spawn_job(
        &mut self,
        job: QueuedJob,
        cancel: std::sync::Arc<AtomicBool>,
    ) -> Task<Message> {
        let rt = self.runtime.clone();
        cosmic::task::future(async move {
            let outcome = runtime::run_job(job, rt, cancel).await;
            Message::JobDone(Box::new(outcome))
        })
    }

    fn on_job_done(&mut self, outcome: JobOutcome) -> Task<Message> {
        let task_was_removed = outcome
            .job
            .task_id
            .as_ref()
            .is_some_and(|id| self.config.task(id).is_none());
        {
            let mut runtime = self.lock_runtime();
            runtime.active = None;
            if outcome.cancelled || task_was_removed {
                runtime.last_error = None;
                runtime.last_error_task_id = None;
                runtime.last_error_store_id = None;
            } else if outcome.success {
                runtime.last_error = None;
                runtime.last_error_task_id = None;
                runtime.last_error_store_id = None;
                runtime.last_success_at = Some(outcome.finished_at);
            } else {
                runtime.last_error = Some(format!(
                    "{}: {}",
                    outcome.job.title,
                    tail_text(&outcome.lines.join("\n"), 1)
                ));
                runtime.last_error_task_id = outcome.job.task_id.clone();
                runtime.last_error_store_id = outcome.job.store_id.clone();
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
                if outcome.cancelled {
                    let message = format!("Backup of “{task_name}” cancelled");
                    tasks.push(self.toast(message.clone()));
                    self.notify("Backup cancelled", &message);
                } else {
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
            }
            JobKind::InitTask => {
                if let Some(task_id) = &outcome.job.task_id {
                    if let Some(task) = self.config.task_mut(task_id) {
                        task.init_pending = false;
                        if outcome.success {
                            task.setup_error = None;
                        } else if outcome.cancelled {
                            task.setup_error = Some("Cancelled by user.".into());
                        } else {
                            task.setup_error = Some(tail_text(&outcome.lines.join("\n"), 3));
                        }
                    }
                }
                tasks.push(self.save_config_toast());
                if outcome.cancelled {
                    tasks.push(self.toast(format!("Setting up “{task_name}” cancelled")));
                } else if outcome.success {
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
                if outcome.cancelled {
                    tasks.push(self.toast(format!("{} cancelled", outcome.job.title)));
                } else if outcome.success {
                    let message = format!("{} finished", outcome.job.title);
                    tasks.push(self.toast(message));
                } else {
                    let message = format!("{} failed: {detail}", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    self.notify("Prune failed", &message);
                }
            }
            JobKind::DeleteBackup { second_pass } => {
                if outcome.cancelled {
                    tasks.push(self.toast(format!("{} cancelled", outcome.job.title)));
                } else if outcome.success {
                    let message = format!("{} finished", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    if !second_pass {
                        self.notify("Backup deleted", &message);
                    }
                } else {
                    let message = format!("{} failed: {detail}", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    self.notify("Delete failed", &message);
                }
            }
            JobKind::Check => {
                if outcome.cancelled {
                    tasks.push(self.toast(format!(
                        "Integrity check cancelled for “{task_name}”"
                    )));
                } else if outcome.success {
                    tasks.push(self.toast(format!("Integrity check passed for “{task_name}”")));
                } else {
                    let message = format!("Integrity check failed for “{task_name}”: {detail}");
                    tasks.push(self.toast(message.clone()));
                    self.notify("Integrity check failed", &message);
                }
            }
            JobKind::Restore => {
                if outcome.cancelled {
                    let message = format!(
                        "{}: {}",
                        fl!("restore-cancelled-short"),
                        outcome.job.title
                    );
                    tasks.push(self.toast(message.clone()));
                    self.notify("Restore cancelled", &message);
                } else if outcome.success {
                    let message = format!("{} finished", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    self.notify("Restore finished", &message);
                } else {
                    let message = format!("{} failed: {detail}", outcome.job.title);
                    tasks.push(self.toast(message.clone()));
                    self.notify("Restore failed", &message);
                }
            }
        }

        let run_status = if outcome.cancelled {
            RunStatus::Cancelled
        } else if outcome.success {
            RunStatus::Success
        } else {
            RunStatus::Failed
        };
        let run_kind = match outcome.job.kind {
            JobKind::Backup => "Backup",
            JobKind::InitTask => "Setup",
            JobKind::Prune { .. } => "Prune",
            JobKind::DeleteBackup { .. } => "Delete",
            JobKind::Check => "Check",
            JobKind::Restore => "Restore",
        };
        let run_detail = if outcome.cancelled {
            "Cancelled by user".to_string()
        } else {
            let line = tail_text(&detail, 1);
            line.chars().take(200).collect()
        };
        if !task_was_removed {
            let record = RunRecord {
                finished_at: outcome.finished_at,
                title: outcome.job.title.clone(),
                kind: run_kind.to_string(),
                status: run_status,
                detail: run_detail,
                task_id: outcome.job.task_id.clone(),
                store_id: outcome.job.store_id.clone(),
            };
            history::push_run(&mut self.history, record);
            if let Err(error) = history::save_history(&self.history) {
                runtime::log_line(
                    &self.runtime,
                    LogKind::Error,
                    format!("Could not save run history: {error}"),
                );
            }
        }

        if matches!(
            outcome.job.kind,
            JobKind::Backup | JobKind::Prune { .. } | JobKind::DeleteBackup { .. }
        ) {
            if let Some(store_id) = outcome.job.store_id.clone() {
                self.invalidate_usage(&store_id, true);
                if !outcome.job.scheduled
                    && matches!(
                        self.nav.active_data::<Page>(),
                        Some(&Page::Stores) | Some(&Page::Home)
                    )
                    && !self.welcome.active
                {
                    tasks.push(self.load_store_usage(store_id));
                }
            }
        }

        if outcome.job.scheduled {
            if let Some(store_id) = outcome.job.store_id.clone() {
                let more_scheduled_for_store = {
                    let runtime = self.lock_runtime();
                    runtime.queue.iter().any(|job| {
                        job.scheduled && job.store_id.as_deref() == Some(store_id.as_str())
                    })
                };
                if !more_scheduled_for_store {
                    self.invalidate_usage(&store_id, true);
                    tasks.push(self.load_store_usage(store_id));
                }
            }
        }

        // Start the next queued job, if any.
        let next_job = {
            let mut runtime = self.lock_runtime();
            if runtime.active.is_none() {
                let next = runtime.queue.pop_front();
                if let Some(job) = &next {
                    let active = runtime::make_active(job);
                    let cancel = active.cancel.clone();
                    runtime.active = Some(active);
                    Some((job.clone(), cancel))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((job, cancel)) = next_job {
            tasks.push(self.spawn_job(job, cancel));
        }
        Task::batch(tasks)
    }

    // ------------------------------------------------------------------
    // Excludes & filters editor
    // ------------------------------------------------------------------

    fn open_filters_editor(&mut self, task_id: &str) -> Task<Message> {
        let Some(task) = self.config.task(task_id).cloned() else {
            return Task::none();
        };
        if task.init_pending || task.setup_error.is_some() {
            return self.toast(fl!("task-setup-pending-toast"));
        }
        let repo = Path::new(&task.repo_path);
        if !repo.is_dir() {
            return self.toast(format!("The folder {} does not exist.", task.repo_path));
        }
        let path = repo.join(".duplicacy").join("filters");
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return self.toast(format!("Could not read {}: {error}", path.display()));
            }
        };
        self.filters_task_id = Some(task_id.to_string());
        self.filters_error = None;
        self.filters_content = text_editor::Content::with_text(&text);
        self.tree_dirs.clear();
        self.tree_expanded.clear();
        self.tree_dirs.insert(String::new(), read_tree_dir(repo, ""));
        self.dialog = DialogState::Filters {
            task_id: task_id.to_string(),
        };

        let patterns_snapshot = filters::pattern_lines(&text);
        let generation = {
            let mut sizes = self
                .filters_sizes
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            sizes.generation = sizes.generation.wrapping_add(1);
            let generation = sizes.generation;
            *sizes = FiltersSizes {
                generation,
                scanning: true,
                desired_patterns: patterns_snapshot,
                ..Default::default()
            };
            generation
        };
        let repo_path = PathBuf::from(&task.repo_path);
        let sizes_arc = self.filters_sizes.clone();
        let (cancel, scanned) = {
            let sizes = self
                .filters_sizes
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            (sizes.cancel.clone(), sizes.scanned.clone())
        };
        cosmic::task::future(async move {
            let result = tokio::task::spawn_blocking(move || {
                scan_sizes(&repo_path, cancel, scanned)
            })
            .await;
            let mut totals_job: Option<(
                Arc<Vec<(Arc<str>, u64)>>,
                Arc<Vec<Arc<str>>>,
                Vec<String>,
                u64,
            )> = None;
            if let Ok(mut sizes) = sizes_arc.lock() {
                if sizes.generation == generation {
                    sizes.scanning = false;
                    match result {
                        Ok(Ok((all, files, dirs))) => {
                            sizes.sizes = all;
                            let files = Arc::new(files);
                            let dirs = Arc::new(dirs);
                            sizes.files = files.clone();
                            sizes.dirs = dirs.clone();
                            let patterns = sizes.desired_patterns.clone();
                            sizes.totals_generation = sizes.totals_generation.wrapping_add(1);
                            let totals_generation = sizes.totals_generation;
                            sizes.totals_scanning = true;
                            totals_job = Some((files, dirs, patterns, totals_generation));
                        }
                        Ok(Err(error)) => {
                            sizes.error = Some(error);
                            sizes.totals_scanning = false;
                        }
                        Err(error) => {
                            sizes.error = Some(error.to_string());
                            sizes.totals_scanning = false;
                        }
                    }
                }
            }
            if let Some((files, dirs, patterns, totals_generation)) = totals_job {
                let computed = tokio::task::spawn_blocking(move || {
                    compute_totals(files.as_slice(), dirs.as_slice(), &patterns)
                })
                .await;
                if let Ok((included, excluded, total)) = computed {
                    if let Ok(mut sizes) = sizes_arc.lock() {
                        if sizes.generation == generation
                            && sizes.totals_generation == totals_generation
                        {
                            sizes.included = included;
                            sizes.excluded = excluded;
                            sizes.total = total;
                            sizes.totals_scanning = false;
                        }
                    }
                }
            }
            Message::FiltersScanFinished
        })
    }

    fn clear_filters_sizes(&mut self) {
        let mut sizes = self
            .filters_sizes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        sizes.cancel.store(true, Ordering::Relaxed);
        sizes.generation = sizes.generation.wrapping_add(1);
        let generation = sizes.generation;
        *sizes = FiltersSizes {
            generation,
            ..Default::default()
        };
    }

    /// Recompute the included/excluded totals off the UI thread, debounced so
    /// typing in the pattern editor does not pile up work.
    fn refresh_filters_totals(&mut self) -> Task<Message> {
        let patterns = filters::pattern_lines(&self.filters_content.text());
        let (generation, totals_generation, files, dirs) = {
            let mut sizes = self
                .filters_sizes
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if sizes.scanning || sizes.error.is_some() {
                return Task::none();
            }
            // Avoid rescanning totals when the effective patterns did not
            // actually change (for example a cursor/focus action or a click
            // that did not alter any filter rule).
            if !sizes.totals_scanning && sizes.desired_patterns == patterns {
                return Task::none();
            }
            sizes.desired_patterns = patterns.clone();
            let files = sizes.files.clone();
            let dirs = sizes.dirs.clone();
            sizes.totals_generation = sizes.totals_generation.wrapping_add(1);
            let totals_generation = sizes.totals_generation;
            sizes.totals_scanning = true;
            (sizes.generation, totals_generation, files, dirs)
        };
        let sizes_arc = self.filters_sizes.clone();
        cosmic::task::future(async move {
            tokio::time::sleep(Duration::from_millis(60)).await;
            {
                let sizes = sizes_arc
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if sizes.generation != generation
                    || sizes.totals_generation != totals_generation
                {
                    return Message::FiltersScanFinished;
                }
            }
            let computed = tokio::task::spawn_blocking(move || {
                compute_totals(files.as_slice(), dirs.as_slice(), &patterns)
            })
            .await;
            if let Ok((included, excluded, total)) = computed {
                if let Ok(mut sizes) = sizes_arc.lock() {
                    if sizes.generation == generation
                        && sizes.totals_generation == totals_generation
                    {
                        sizes.included = included;
                        sizes.excluded = excluded;
                        sizes.total = total;
                        sizes.totals_scanning = false;
                    }
                }
            }
            Message::FiltersScanFinished
        })
    }

    fn reload_tree_dir(&mut self, rel_path: &str) {
        let Some(task_id) = self.filters_task_id.clone() else {
            return;
        };
        let Some(task) = self.config.task(&task_id) else {
            return;
        };
        let dir = read_tree_dir(Path::new(&task.repo_path), rel_path);
        self.tree_dirs.insert(rel_path.to_string(), dir);
    }

    fn toggle_tree_dir(&mut self, rel_path: &str) {
        if self.tree_expanded.remove(rel_path) {
            return;
        }
        self.tree_expanded.insert(rel_path.to_string());
        if !self.tree_dirs.contains_key(rel_path) {
            self.reload_tree_dir(rel_path);
        }
    }

    fn toggle_tree_exclude(&mut self, rel_path: &str, is_dir: bool) -> bool {
        let current = self.filters_content.text();
        let (next, _excluded) = filters::toggle_tree_entry(&current, rel_path, is_dir);
        if next == current {
            return false;
        }
        self.filters_content = text_editor::Content::with_text(&next);
        true
    }

    fn save_filters(&mut self) -> Task<Message> {
        let Some(task_id) = self.filters_task_id.clone() else {
            return Task::none();
        };
        let Some(task) = self.config.task(&task_id).cloned() else {
            return Task::none();
        };
        let path = Path::new(&task.repo_path)
            .join(".duplicacy")
            .join("filters");
        let mut text = self.filters_content.text();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        if let Some(parent) = path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                let message = format!("Could not create {}: {error}", parent.display());
                runtime::log_line(&self.runtime, LogKind::Error, format!("✗ {message}"));
                self.filters_error = Some(message);
                return Task::none();
            }
        }
        if let Err(error) = std::fs::write(&path, &text) {
            let message = format!("Could not save {}: {error}", path.display());
            runtime::log_line(&self.runtime, LogKind::Error, format!("✗ {message}"));
            self.filters_error = Some(message);
            return Task::none();
        }
        runtime::log_line(
            &self.runtime,
            LogKind::Info,
            format!(
                "Saved filters for “{}” to {} ({} pattern(s))",
                task.name,
                path.display(),
                filters::pattern_lines(&text).len()
            ),
        );
        self.filters_error = None;
        self.filters_task_id = None;
        self.tree_dirs.clear();
        self.tree_expanded.clear();
        self.clear_filters_sizes();
        self.dialog = DialogState::None;
        self.toast(fl!("filters-saved-toast"))
    }

    fn view_filters_dialog(&self, task_id: &str) -> Element<'_, Message> {
        let task = self.config.task(task_id);
        let task_name = task
            .map(|task| task.name.clone())
            .unwrap_or_else(|| "Task".to_string());
        let repo_path = task
            .map(|task| task.repo_path.clone())
            .unwrap_or_default();
        let path = Path::new(&repo_path)
            .join(".duplicacy")
            .join("filters");
        let text = self.filters_content.text();
        let patterns = filters::pattern_lines(&text);
        let sizes_guard = self
            .filters_sizes
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let scanning = sizes_guard.scanning;
        let scanned_count = sizes_guard.scanned.load(Ordering::Relaxed);
        let totals_scanning = sizes_guard.totals_scanning;
        let size_error = sizes_guard.error.clone();
        let included = sizes_guard.included;
        let excluded = sizes_guard.excluded;
        let total = sizes_guard.total;
        let sizes = &sizes_guard.sizes;

        let tree: Element<_> = if self.tree_dirs.contains_key("") {
            render_tree(
                &self.tree_dirs,
                &self.tree_expanded,
                &patterns,
                sizes,
                scanning,
                "",
                0,
            )
        } else {
            widget::text::caption(fl!("filters-tree-loading")).into()
        };
        let tree_panel = widget::column::with_capacity(2)
            .spacing(6)
            .width(Length::Fill)
            .push(widget::text::heading(fl!("filters-tree-title")))
            .push(
                widget::container(
                    widget::scrollable(tree)
                        .height(Length::Fixed(240.0))
                        .width(Length::Fill),
                )
                .class(cosmic::theme::Container::Card)
                .padding(6)
                .width(Length::Fill),
            );

        let editor = widget::TextEditor::new(&self.filters_content)
            .on_action(Message::FiltersAction)
            .height(Length::Fixed(240.0))
            .width(360.0)
            .padding(8)
            .size(13)
            .font(cosmic::font::mono())
            .style(views::editor_style);
        let editor_panel = widget::column::with_capacity(2)
            .spacing(6)
            .width(Length::Fixed(360.0))
            .push(widget::text::heading(fl!("filters-patterns-title")))
            .push(editor);

        let panels = widget::row::with_capacity(2)
            .spacing(12)
            .width(Length::Fill)
            .push(tree_panel)
            .push(editor_panel);

        let mut quick = widget::row::with_capacity(7)
            .spacing(6)
            .align_y(Alignment::Center);
        quick = quick.push(widget::text::caption(fl!("filters-quick-add")));
        for (index, (label, _)) in FILTER_PRESETS.iter().enumerate() {
            quick = quick.push(
                widget::button::standard(*label).on_press(Message::FiltersQuickAdd(index)),
            );
        }

        let root_empty = self
            .tree_dirs
            .get("")
            .is_some_and(|dir| dir.entries.is_empty() && dir.error.is_none());
        let mut content = widget::column::with_capacity(12)
            .spacing(10)
            .width(Length::Fill)
            .push(widget::text::body(fl!("filters-caption")))
            .push(
                widget::selectable_text::caption(path.display().to_string())
                    .width(Length::Fill),
            )
            .push(panels);
        if root_empty {
            content = content.push(widget::text::caption(fl!("filters-tree-empty-hint")));
        }
        content = content
            .push(quick)
            .push(widget::text::caption(fl!("filters-help")));

        let has_regex = patterns
            .iter()
            .any(|pattern| pattern.starts_with("e:") || pattern.starts_with("i:"));
        if has_regex {
            content = content.push(widget::text::caption(fl!("filters-regex-preview-note")));
        }
        let total_line: Element<_> = if scanning {
            widget::row::with_capacity(2)
                .spacing(8)
                .align_y(Alignment::Center)
                .push(widget::indeterminate_circular())
                .push(widget::text::body(format!(
                    "{} ({scanned_count} items scanned)",
                    fl!("filters-scanning-sizes")
                )))
                .into()
        } else if let Some(error) = &size_error {
            views::error_box(format!("Could not calculate folder sizes: {error}"))
        } else if totals_scanning {
            widget::row::with_capacity(2)
                .spacing(8)
                .align_y(Alignment::Center)
                .push(widget::indeterminate_circular())
                .push(widget::text::body(fl!("filters-calculating-total")))
                .into()
        } else {
            let included_text = cli::human_size(included);
            let excluded_text = cli::human_size(excluded);
            let total_text = cli::human_size(total);
            widget::text::body(fl!(
                "filters-total-size",
                included = included_text.as_str(),
                excluded = excluded_text.as_str(),
                total = total_text.as_str()
            ))
            .into()
        };
        content = content.push(widget::container(total_line).width(Length::Fill));

        match filters::warning_code(&text) {
            Some("unspecified") => {
                content = content.push(views::error_box(fl!("filters-unspecified-warning")));
            }
            Some("whitelist") => {
                content = content.push(views::error_box(fl!("filters-whitelist-warning")));
            }
            _ => {}
        }
        if let Some(error) = &self.filters_error {
            content = content.push(views::error_box(error.as_str()));
        }

        let actions = widget::row::with_capacity(3)
            .spacing(8)
            .align_y(Alignment::Center)
            .push(
                widget::button::suggested(fl!("filters-save"))
                    .on_press(Message::SaveFilters),
            )
            .push(
                widget::button::standard(fl!("cancel")).on_press(Message::CancelDialog),
            );
        content = content.push(actions);

        widget::dialog()
            .title(format!("{} — {}", fl!("filters-title"), task_name))
            .width(Length::Fixed(860.0))
            .control(content)
            .into()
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
                    eprintln!("duplicacy-gui: folder dialog error: {error}");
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

enum PrefsState {
    Missing,
    Compatible,
    Mismatch { detail: String },
}

fn read_preferences_entries(repo_path: &Path) -> Result<Vec<serde_json::Value>, String> {
    let path = repo_path.join(".duplicacy").join("preferences");
    let text = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
    value
        .as_array()
        .cloned()
        .ok_or_else(|| "preferences is not a list".to_string())
}

fn prefs_status(repo_path: &str, store: &Store, snapshot_id: &str) -> PrefsState {
    let repo = Path::new(repo_path);
    let prefs_path = repo.join(".duplicacy").join("preferences");
    if !prefs_path.exists() {
        return PrefsState::Missing;
    }
    let entries = match read_preferences_entries(repo) {
        Ok(entries) if !entries.is_empty() => entries,
        Ok(_) => {
            return PrefsState::Mismatch {
                detail: "This folder already has an empty .duplicacy/preferences file. Remove its .duplicacy folder or choose another folder.".into(),
            };
        }
        Err(error) => {
            return PrefsState::Mismatch {
                detail: format!("Could not read the existing .duplicacy/preferences in this folder: {error}"),
            };
        }
    };

    for (index, entry) in entries.iter().enumerate() {
        let name = entry["name"].as_str().unwrap_or("");
        let id = entry["id"].as_str().unwrap_or("");
        let storage = entry["storage"].as_str().unwrap_or("");
        let same_id = id == snapshot_id;
        let name_matches = name == store.storage_name;
        // Match either the storage name (the same store reached via a different
        // hostname, e.g. MagicDNS vs Tailscale IP) or the exact storage URL.
        if same_id && (name_matches || storage == store.url) {
            let needs_name_fix = name != store.storage_name;
            let needs_url_fix = storage != store.url;
            if needs_name_fix || needs_url_fix {
                // Normalize the entry to the store configured in the app so
                // `-storage <name>`, env vars, and the storage URL all line up.
                let mut updated = entries.clone();
                if let Some(item) = updated.get_mut(index) {
                    item["name"] = serde_json::Value::String(store.storage_name.clone());
                    item["storage"] = serde_json::Value::String(store.url.clone());
                }
                if let Ok(json) = serde_json::to_string_pretty(&updated) {
                    if std::fs::write(&prefs_path, json).is_ok() {
                        runtime_log_prefs_normalized(&prefs_path, store, snapshot_id);
                    }
                }
            }
            return PrefsState::Compatible;
        }
    }

    let summary = entries
        .iter()
        .map(|entry| {
            format!(
                "storage “{}”, backup ID “{}”",
                entry["name"].as_str().unwrap_or("?"),
                entry["id"].as_str().unwrap_or("?")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    PrefsState::Mismatch {
        detail: format!(
            "This folder already has a Duplicacy configuration for {summary}. Change this task's Backup ID to match, or choose another folder (or remove its .duplicacy folder)."
        ),
    }
}

fn validate_snapshot_id(snapshot_id: &str) -> Result<(), String> {
    if snapshot_id.is_empty()
        || snapshot_id == "."
        || snapshot_id == ".."
        || snapshot_id.contains(['/', '\\', '\0', '\n', '\r'])
    {
        return Err(format!(
            "The backup target name “{snapshot_id}” cannot be used as a directory name."
        ));
    }
    Ok(())
}

fn local_storage_root(url: &str) -> Option<PathBuf> {
    let url = url.trim();
    for prefix in ["flat://", "samba://"] {
        if let Some(rest) = url.strip_prefix(prefix) {
            return Some(PathBuf::from(rest));
        }
    }
    if !url.contains("://") {
        return Some(PathBuf::from(url));
    }
    None
}

fn local_remove_target_command(root: &Path, snapshot_id: &str) -> Result<CliCommand, String> {
    let root = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|error| format!("Could not resolve the current directory: {error}"))?
            .join(root)
    };
    let target = root.join("snapshots").join(snapshot_id);
    let data_dir = cli::app_data_dir();
    std::fs::create_dir_all(&data_dir)
        .map_err(|error| format!("Could not create {}: {error}", data_dir.display()))?;
    Ok(CliCommand {
        program: PathBuf::from(cli::REMOVE_LOCAL_DIR_PROGRAM),
        args: vec![target.display().to_string()],
        cwd: data_dir,
        env: Vec::new(),
    })
}

#[cfg(unix)]
fn ensure_askpass_script() -> Result<PathBuf, String> {
    use std::os::unix::fs::PermissionsExt;

    let dir = cli::app_data_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    let path = dir.join("ssh-askpass.sh");
    let script = "#!/bin/sh\ncase \"$1\" in\n  *[Pp]assphrase*) printf '%s\\n' \"$DUPLICACY_GUI_SSH_PASSPHRASE\" ;;\n  *) printf '%s\\n' \"$DUPLICACY_GUI_SSH_PASSWORD\" ;;\nesac\n";
    std::fs::write(&path, script)
        .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("Could not secure {}: {error}", path.display()))?;
    Ok(path)
}

struct SftpTarget {
    user: String,
    host: String,
    port: u16,
    path: String,
}

fn parse_sftp_url(url: &str) -> Option<SftpTarget> {
    let rest = url
        .trim()
        .strip_prefix("sftp://")
        .or_else(|| url.trim().strip_prefix("sftpc://"))?;
    let (authority, path) = rest.split_once('/')?;
    if authority.is_empty() || path.is_empty() {
        return None;
    }
    let (user, host_port) = match authority.rsplit_once('@') {
        Some((user, host_port)) => (user.to_string(), host_port),
        None => (String::new(), authority),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((host, port)) => (host.to_string(), port.parse::<u16>().ok()?),
        None => (host_port.to_string(), 22),
    };
    if host.is_empty() {
        return None;
    }
    Some(SftpTarget {
        user,
        host,
        port,
        path: path.to_string(),
    })
}

fn restore_scratch_dir(store: &Store, snapshot_id: &str) -> PathBuf {
    let safe = |value: &str| -> String {
        let cleaned: String = value
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        if cleaned.is_empty() {
            "default".to_string()
        } else {
            cleaned
        }
    };
    cli::app_data_dir()
        .join("restore")
        .join(safe(&store.id))
        .join(safe(snapshot_id))
}

fn write_restore_prefs(repo: &Path, store: &Store, snapshot_id: &str) -> Result<(), String> {
    let prefs_dir = repo.join(".duplicacy");
    std::fs::create_dir_all(&prefs_dir).map_err(|error| error.to_string())?;
    let prefs = serde_json::json!([{
        "name": store.storage_name,
        "id": snapshot_id,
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
        prefs_dir.join("preferences"),
        serde_json::to_string_pretty(&prefs).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())
}

fn ensure_restore_prefs(destination: &Path, store: &Store, snapshot_id: &str) -> Result<(), String> {
    let prefs_path = destination.join(".duplicacy").join("preferences");
    if prefs_path.exists() {
        let compatible = read_preferences_entries(destination)
            .map(|entries| {
                entries.iter().any(|entry| {
                    entry["name"].as_str() == Some(store.storage_name.as_str())
                        && entry["id"].as_str() == Some(snapshot_id)
                })
            })
            .unwrap_or(false);
        if compatible {
            return Ok(());
        }
        return Err(
            "The destination folder already contains a Duplicacy repository for a different storage or backup ID. Choose another folder."
                .into(),
        );
    }
    write_restore_prefs(destination, store, snapshot_id)
}

const TREE_ENTRY_LIMIT: usize = 1000;

fn read_tree_dir(repo: &Path, rel_path: &str) -> TreeDir {
    let dir_path = if rel_path.is_empty() {
        repo.to_path_buf()
    } else {
        repo.join(rel_path)
    };
    let read_dir = match std::fs::read_dir(&dir_path) {
        Ok(read_dir) => read_dir,
        Err(error) => {
            return TreeDir {
                error: Some(error.to_string()),
                ..Default::default()
            };
        }
    };
    let mut entries = Vec::new();
    let mut truncated = 0usize;
    for item in read_dir.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        if name == ".duplicacy" {
            continue;
        }
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        if entries.len() >= TREE_ENTRY_LIMIT {
            truncated += 1;
            continue;
        }
        let rel = if rel_path.is_empty() {
            name.clone()
        } else {
            format!("{rel_path}/{name}")
        };
        entries.push(TreeEntry {
            name,
            rel_path: rel,
            is_dir: file_type.is_dir(),
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    TreeDir {
        entries,
        truncated,
        error: None,
    }
}

fn render_tree<'a>(
    tree_dirs: &'a BTreeMap<String, TreeDir>,
    expanded: &'a BTreeSet<String>,
    patterns: &[String],
    sizes: &HashMap<Arc<str>, u64>,
    scanning: bool,
    dir_key: &str,
    depth: usize,
) -> Element<'a, Message> {
    let mut column = widget::column::with_capacity(8)
        .spacing(2)
        .width(Length::Fill);
    let Some(dir) = tree_dirs.get(dir_key) else {
        return column.into();
    };
    if let Some(error) = &dir.error {
        column = column.push(views::error_box(format!(
            "Could not read folder: {error}"
        )));
    }
    if dir.entries.is_empty() && dir.error.is_none() {
        column = column.push(widget::text::caption(fl!("filters-tree-empty")));
    }
    for entry in &dir.entries {
        column = column.push(render_tree_entry(
            tree_dirs, expanded, patterns, sizes, scanning, entry, depth,
        ));
    }
    if dir.truncated > 0 {
        column = column.push(widget::text::caption(format!(
            "… and {} more entries not shown",
            dir.truncated
        )));
    }
    column.into()
}

fn render_tree_entry<'a>(
    tree_dirs: &'a BTreeMap<String, TreeDir>,
    expanded: &'a BTreeSet<String>,
    patterns: &[String],
    sizes: &HashMap<Arc<str>, u64>,
    scanning: bool,
    entry: &'a TreeEntry,
    depth: usize,
) -> Element<'a, Message> {
    let excluded = filters::is_excluded(&entry.rel_path, entry.is_dir, patterns);
    let exact = filters::exact_exclude(&entry.rel_path, entry.is_dir);
    let has_exact = filters::has_exact_pattern(patterns, &exact);
    let is_expanded = expanded.contains(&entry.rel_path);

    let size_label = if scanning {
        "…".to_string()
    } else {
        sizes
            .get(entry.rel_path.as_str())
            .map(|bytes| cli::human_size(*bytes))
            .unwrap_or_else(|| "?".to_string())
    };
    let max_name_chars = 26usize.saturating_sub(depth * 2).max(10);
    let display_name = truncate(&entry.name, max_name_chars);
    let state_label = if excluded {
        if has_exact {
            format!("✓ {}", fl!("filters-tree-excluded"))
        } else {
            fl!("filters-tree-excluded-pattern")
        }
    } else {
        fl!("filters-tree-exclude")
    };
    let state_badge: Element<_> = widget::container(widget::text::caption(state_label))
        .class(if excluded && has_exact {
            cosmic::theme::Container::Primary
        } else {
            cosmic::theme::Container::Secondary
        })
        .padding([2, 6])
        .into();

    let mut row = widget::row::with_capacity(3)
        .spacing(0)
        .align_y(Alignment::Center)
        .width(Length::Fill);
    if depth > 0 {
        row = row.push(
            widget::space::horizontal().width(Length::Fixed(depth as f32 * 14.0)),
        );
    }

    if entry.is_dir && !excluded {
        // Dedicated, generous arrow target. It is a sibling of the body
        // target, not nested inside it, and only ever expands/collapses.
        let arrow_content = widget::container(
            widget::text::body(if is_expanded { "▾" } else { "▸" }),
        )
        .width(Length::Fixed(40.0))
        .height(Length::Fixed(32.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);
        row = row.push(
            widget::mouse_area(arrow_content)
                .on_release(Message::ToggleTreeDir(entry.rel_path.clone()))
                .interaction(mouse::Interaction::Pointer),
        );
    } else {
        row = row.push(
            widget::space::horizontal()
                .width(Length::Fixed(40.0))
                .height(Length::Fixed(32.0)),
        );
    }

    let body_content = widget::row::with_capacity(5)
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .push(
            widget::icon::from_name(if entry.is_dir {
                "folder-symbolic"
            } else {
                "text-x-generic-symbolic"
            })
            .size(18)
            .icon(),
        )
        .push(widget::text::body(display_name).width(Length::Fill))
        .push(widget::text::caption(size_label))
        .push(state_badge);
    let body = widget::container(body_content)
        .width(Length::Fill)
        .height(Length::Fixed(32.0))
        .align_y(Alignment::Center)
        .padding([0, 4]);
    row = row.push(
        widget::mouse_area(body)
            .on_release(Message::TreeExclude {
                rel_path: entry.rel_path.clone(),
                is_dir: entry.is_dir,
            })
            .interaction(mouse::Interaction::Pointer),
    );

    let row: Element<'_, Message> = widget::container(row)
        .width(Length::Fill)
        .clip(true)
        .into();
    let mut column = widget::column::with_capacity(2)
        .spacing(2)
        .width(Length::Fill)
        .push(row);
    if entry.is_dir && is_expanded && !excluded {
        column = column.push(render_tree(
            tree_dirs,
            expanded,
            patterns,
            sizes,
            scanning,
            &entry.rel_path,
            depth + 1,
        ));
    }
    column.into()
}

fn compute_totals(
    files: &[(Arc<str>, u64)],
    dirs: &[Arc<str>],
    patterns: &[String],
) -> (u64, u64, u64) {
    if patterns.is_empty() {
        let total: u64 = files
            .iter()
            .map(|(_, size)| *size)
            .fold(0u64, u64::saturating_add);
        return (total, 0, total);
    }

    // Evaluate directory exclusions once, in sorted order so every parent is
    // processed before its children. A file is excluded when any ancestor
    // directory is excluded (Duplicacy does not descend into excluded folders).
    let mut sorted_dirs: Vec<&str> = dirs.iter().map(|dir| dir.as_ref()).collect();
    sorted_dirs.sort_unstable();
    let mut dir_excluded: HashMap<&str, bool> = HashMap::with_capacity(sorted_dirs.len());
    for dir in &sorted_dirs {
        let dir = *dir;
        let parent_excluded = match dir.rsplit_once('/') {
            Some((parent, _)) => dir_excluded.get(parent).copied().unwrap_or(false),
            None => false,
        };
        let excluded = parent_excluded || filters::is_excluded(dir, true, patterns);
        dir_excluded.insert(dir, excluded);
    }

    let mut included = 0u64;
    let mut excluded = 0u64;
    for (path, size) in files {
        let dir_excluded_here = match path.rsplit_once('/') {
            Some((parent, _)) => dir_excluded.get(parent).copied().unwrap_or(false),
            None => false,
        };
        let is_ex = dir_excluded_here || filters::is_excluded(path, false, patterns);
        if is_ex {
            excluded = excluded.saturating_add(*size);
        } else {
            included = included.saturating_add(*size);
        }
    }
    (included, excluded, included.saturating_add(excluded))
}

fn scan_sizes(
    root: &Path,
    cancel: Arc<AtomicBool>,
    scanned: Arc<AtomicU64>,
) -> Result<
    (
        HashMap<Arc<str>, u64>,
        Vec<(Arc<str>, u64)>,
        Vec<Arc<str>>,
    ),
    String,
> {
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    let mut sizes = HashMap::new();
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let total = walk_sizes(root, "", &mut sizes, &mut files, &mut dirs, &cancel, &scanned);
    if cancel.load(Ordering::Relaxed) {
        return Err("Scan cancelled".into());
    }
    sizes.insert(Arc::from(""), total);
    Ok((sizes, files, dirs))
}

#[allow(clippy::too_many_arguments)]
fn walk_sizes(
    dir: &Path,
    rel: &str,
    sizes: &mut HashMap<Arc<str>, u64>,
    files: &mut Vec<(Arc<str>, u64)>,
    dirs: &mut Vec<Arc<str>>,
    cancel: &Arc<AtomicBool>,
    scanned: &Arc<AtomicU64>,
) -> u64 {
    if cancel.load(Ordering::Relaxed) {
        return 0;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for item in entries.flatten() {
        if cancel.load(Ordering::Relaxed) {
            return total;
        }
        scanned.fetch_add(1, Ordering::Relaxed);
        let name = item.file_name().to_string_lossy().to_string();
        if name == ".duplicacy" {
            continue;
        }
        let Ok(file_type) = item.file_type() else {
            continue;
        };
        let rel_path = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let key: Arc<str> = Arc::from(rel_path.as_str());
        let size = if file_type.is_dir() {
            dirs.push(key.clone());
            walk_sizes(
                &item.path(),
                &rel_path,
                sizes,
                files,
                dirs,
                cancel,
                scanned,
            )
        } else if file_type.is_file() {
            let len = item.metadata().map(|meta| meta.len()).unwrap_or(0);
            files.push((key.clone(), len));
            len
        } else {
            match std::fs::metadata(item.path()) {
                Ok(meta) if meta.is_file() => {
                    let len = meta.len();
                    files.push((key.clone(), len));
                    len
                }
                _ => 0,
            }
        };
        sizes.insert(key, size);
        total += size;
    }
    total
}

fn runtime_log_prefs_normalized(prefs_path: &Path, store: &Store, snapshot_id: &str) {
    eprintln!(
        "duplicacy-gui: updated {} to storage “{}” ({}) for backup ID “{}”",
        prefs_path.display(),
        store.storage_name,
        store.url,
        snapshot_id
    );
}

#[cfg(test)]
mod totals_tests {
    use super::*;

    #[test]
    fn excluding_directory_subtracts_its_whole_subtree() {
        let files = vec![
            (Arc::from(".cache/a"), 10u64),
            (Arc::from(".cargo/b"), 7u64),
            (Arc::from(".local/share/c"), 20u64),
            (Arc::from("keep.txt"), 5u64),
        ];
        let dirs = vec![
            Arc::from(".cache"),
            Arc::from(".cargo"),
            Arc::from(".local"),
            Arc::from(".local/share"),
        ];
        let patterns: Vec<String> = pattern_names(["- .cache/", "-.cargo/", "-.local/"]);
        let (included, excluded, total) = compute_totals(&files, &dirs, &patterns);
        assert_eq!((included, excluded, total), (5, 37, 42));
    }

    fn pattern_names<const N: usize>(items: [&str; N]) -> Vec<String> {
        items.into_iter().map(|s| s.replace(' ', "")).collect()
    }

    #[test]
    fn parses_sftp_urls_for_target_cleanup() {
        let target = parse_sftp_url("sftp://sftpuser@100.83.11.72/data").unwrap();
        assert_eq!(target.user, "sftpuser");
        assert_eq!(target.host, "100.83.11.72");
        assert_eq!(target.port, 22);
        assert_eq!(target.path, "data");
        let target = parse_sftp_url("sftp://host:2222//srv/backups").unwrap();
        assert_eq!(target.port, 2222);
        assert_eq!(target.path, "/srv/backups");
        assert!(parse_sftp_url("https://example.com/store").is_none());
    }

    #[test]
    fn identifies_local_storage_paths_and_rejects_unsafe_target_ids() {
        assert_eq!(
            local_storage_root("/tmp/store"),
            Some(PathBuf::from("/tmp/store"))
        );
        assert_eq!(
            local_storage_root("samba:///mnt/share"),
            Some(PathBuf::from("/mnt/share"))
        );
        assert!(local_storage_root("sftp://host/store").is_none());
        assert!(validate_snapshot_id("home-backup").is_ok());
        assert!(validate_snapshot_id("../other").is_err());
        assert!(validate_snapshot_id("a/b").is_err());
    }

    #[test]
    fn empty_patterns_include_everything_in_totals() {
        let files = vec![(Arc::from(".cache/a"), 10u64), (Arc::from("keep.txt"), 5u64)];
        let dirs = vec![Arc::from(".cache")];
        let (included, excluded, total) = compute_totals(&files, &dirs, &[]);
        assert_eq!((included, excluded, total), (15, 0, 15));
    }
}
