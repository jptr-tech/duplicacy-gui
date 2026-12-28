//! System tray (StatusNotifierItem) integration and app status indicator.

use cosmic::iced::Subscription;
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub enum Event {
    Open,
    Quit,
    Backup(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Idle,
    Busy,
    Error,
    Setup,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayTask {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub status: StatusKind,
    pub status_text: String,
    pub detail: String,
    pub tasks: Vec<TrayTask>,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            status: StatusKind::Setup,
            status_text: "Not set up yet".to_string(),
            detail: String::new(),
            tasks: Vec::new(),
        }
    }
}

static LATEST: Mutex<Option<TrayState>> = Mutex::new(None);
static SENDER: Mutex<Option<tokio::sync::watch::Sender<TrayState>>> = Mutex::new(None);

/// Push the latest app status to the tray icon.
pub fn set_state(state: TrayState) {
    if let Ok(mut latest) = LATEST.lock() {
        *latest = Some(state.clone());
    }
    if let Ok(sender) = SENDER.lock() {
        if let Some(sender) = sender.as_ref() {
            let _ = sender.send(state);
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Event, StatusKind, TrayState, TrayTask, LATEST, SENDER};
    use cosmic::iced::futures::SinkExt;
    use cosmic::iced::futures::channel::mpsc;
    use cosmic::iced::{Subscription, stream};
    use ksni::menu::{MenuItem, StandardItem, SubMenu};
    use ksni::{Tray, TrayMethods};
    use std::path::PathBuf;

    const APP_ID: &str = "tech.jptr.duplicacy-gui";
    const ICON_IDLE: &str = "tech.jptr.duplicacy-gui-symbolic";
    const ICON_SYNC: &str = "tech.jptr.duplicacy-gui-syncing-symbolic";
    const ICON_ERR: &str = "tech.jptr.duplicacy-gui-error-symbolic";

    const ICON_FILES: [(&str, &[u8]); 3] = [
        (
            ICON_IDLE,
            include_bytes!(
                "../resources/icons/hicolor/symbolic/apps/tech.jptr.duplicacy-gui-symbolic.svg"
            ),
        ),
        (
            ICON_SYNC,
            include_bytes!(
                "../resources/icons/hicolor/symbolic/apps/tech.jptr.duplicacy-gui-syncing-symbolic.svg"
            ),
        ),
        (
            ICON_ERR,
            include_bytes!(
                "../resources/icons/hicolor/symbolic/apps/tech.jptr.duplicacy-gui-error-symbolic.svg"
            ),
        ),
    ];

    const PIXMAP_IDLE: &[u8] = include_bytes!("../resources/tray/tray-idle.rgba");
    const PIXMAP_SYNC: &[u8] = include_bytes!("../resources/tray/tray-syncing.rgba");
    const PIXMAP_ERR: &[u8] = include_bytes!("../resources/tray/tray-error.rgba");
    const PIXMAP_SIZE: i32 = 64;

    fn argb_pixmap(rgba: &[u8]) -> Vec<ksni::Icon> {
        let data = rgba
            .chunks_exact(4)
            .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
            .collect();
        vec![ksni::Icon {
            width: PIXMAP_SIZE,
            height: PIXMAP_SIZE,
            data,
        }]
    }

    fn install_icons() {
        let Some(data) = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .map(|home| home.join(".local/share"))
            })
        else {
            return;
        };
        let directory = data.join("icons/hicolor/symbolic/apps");
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        for (name, contents) in ICON_FILES {
            let path = directory.join(format!("{name}.svg"));
            if std::fs::read(&path).is_ok_and(|existing| existing == contents) {
                continue;
            }
            let _ = std::fs::write(path, contents);
        }
    }

    struct TrayImpl {
        events: tokio::sync::mpsc::UnboundedSender<Event>,
        state: TrayState,
    }

    impl Tray for TrayImpl {
        fn id(&self) -> String {
            APP_ID.to_string()
        }

        fn title(&self) -> String {
            "Duplicacy GUI".to_string()
        }

        fn category(&self) -> ksni::Category {
            ksni::Category::ApplicationStatus
        }

        fn status(&self) -> ksni::Status {
            if self.state.status == StatusKind::Error {
                ksni::Status::NeedsAttention
            } else {
                ksni::Status::Active
            }
        }

        fn icon_name(&self) -> String {
            match self.state.status {
                StatusKind::Busy => ICON_SYNC,
                StatusKind::Error => ICON_ERR,
                StatusKind::Idle | StatusKind::Setup => ICON_IDLE,
            }
            .to_string()
        }

        fn attention_icon_name(&self) -> String {
            ICON_ERR.to_string()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            match self.state.status {
                StatusKind::Busy => argb_pixmap(PIXMAP_SYNC),
                StatusKind::Error => argb_pixmap(PIXMAP_ERR),
                StatusKind::Idle | StatusKind::Setup => argb_pixmap(PIXMAP_IDLE),
            }
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            let description = if self.state.detail.is_empty() {
                self.state.status_text.clone()
            } else {
                format!("{}\n{}", self.state.status_text, self.state.detail)
            };
            ksni::ToolTip {
                icon_name: self.icon_name(),
                icon_pixmap: self.icon_pixmap(),
                title: "Duplicacy GUI".to_string(),
                description,
                ..Default::default()
            }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            let _ = self.events.send(Event::Open);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let mut items: Vec<MenuItem<Self>> = Vec::new();
            items.push(
                StandardItem {
                    label: format!("● {}", self.state.status_text),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
            );
            if !self.state.detail.is_empty() {
                items.push(
                    StandardItem {
                        label: self.state.detail.clone(),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            }
            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Open Duplicacy GUI".to_string(),
                    icon_name: APP_ID.to_string(),
                    activate: Box::new(|tray: &mut Self| {
                        let _ = tray.events.send(Event::Open);
                    }),
                    ..Default::default()
                }
                .into(),
            );

            if self.state.tasks.is_empty() {
                items.push(
                    StandardItem {
                        label: "No backup tasks yet".to_string(),
                        enabled: false,
                        ..Default::default()
                    }
                    .into(),
                );
            } else if self.state.tasks.len() == 1 {
                let task = self.state.tasks[0].clone();
                items.push(
                    StandardItem {
                        label: format!("Back up {} now", task.name),
                        icon_name: "document-save-symbolic".to_string(),
                        activate: Box::new(move |tray: &mut Self| {
                            let _ = tray.events.send(Event::Backup(task.id.clone()));
                        }),
                        ..Default::default()
                    }
                    .into(),
                );
            } else {
                let submenu: Vec<MenuItem<Self>> = self
                    .state
                    .tasks
                    .iter()
                    .cloned()
                    .map(|task: TrayTask| {
                        StandardItem {
                            label: task.name,
                            icon_name: "document-save-symbolic".to_string(),
                            activate: Box::new(move |tray: &mut Self| {
                                let _ = tray.events.send(Event::Backup(task.id.clone()));
                            }),
                            ..Default::default()
                        }
                        .into()
                    })
                    .collect();
                items.push(
                    SubMenu {
                        label: "Back up now".to_string(),
                        submenu,
                        ..Default::default()
                    }
                    .into(),
                );
            }

            items.push(MenuItem::Separator);
            items.push(
                StandardItem {
                    label: "Quit".to_string(),
                    icon_name: "application-exit-symbolic".to_string(),
                    activate: Box::new(|tray: &mut Self| {
                        let _ = tray.events.send(Event::Quit);
                    }),
                    ..Default::default()
                }
                .into(),
            );
            items
        }
    }

    pub fn subscription() -> Subscription<Event> {
        Subscription::run(|| {
            stream::channel(
                8,
                |mut output: mpsc::Sender<Event>| async move {
                    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel::<Event>();
                    let initial = LATEST
                        .lock()
                        .ok()
                        .and_then(|latest| latest.clone())
                        .unwrap_or_default();
                    let (state_tx, mut state_rx) = tokio::sync::watch::channel(initial.clone());
                    if let Ok(mut sender) = SENDER.lock() {
                        *sender = Some(state_tx);
                    }
                    if let Ok(latest) = LATEST.lock() {
                        if let Some(latest) = latest.clone() {
                            if let Ok(sender) = SENDER.lock() {
                                if let Some(sender) = sender.as_ref() {
                                    let _ = sender.send(latest);
                                }
                            }
                        }
                    }

                    let flatpak = crate::cli::is_flatpak();
                    if !flatpak {
                        install_icons();
                    }
                    let tray = TrayImpl {
                        events: events_tx,
                        state: initial,
                    };
                    let handle = tray
                        .disable_dbus_name(flatpak)
                        .assume_sni_available(true)
                        .spawn()
                        .await;
                    if let Err(error) = &handle {
                        eprintln!("Could not show the tray icon: {error}");
                    }
                    loop {
                        tokio::select! {
                            event = events_rx.recv() => {
                                let Some(event) = event else { break };
                                if output.send(event).await.is_err() {
                                    break;
                                }
                            }
                            changed = state_rx.changed() => {
                                if changed.is_err() {
                                    break;
                                }
                                let state = state_rx.borrow().clone();
                                if let Ok(handle) = &handle {
                                    handle.update(|tray| tray.state = state).await;
                                }
                            }
                        }
                    }
                    drop(handle);
                    std::future::pending::<()>().await;
                },
            )
        })
    }
}

#[cfg(target_os = "linux")]
pub fn subscription() -> Subscription<Event> {
    imp::subscription()
}

#[cfg(not(target_os = "linux"))]
pub fn subscription() -> Subscription<Event> {
    Subscription::none()
}
