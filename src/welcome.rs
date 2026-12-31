//! First-run onboarding flow: welcome -> store setup -> start on login.

use crate::app::{AppModel, Message};
use crate::fl;
use crate::store_form;
use cosmic::Element;
use cosmic::iced::{Alignment, Length};
use cosmic::widget;

pub const LOGO_SVG: &[u8] =
    include_bytes!("../resources/icons/hicolor/scalable/apps/tech.jptr.duplicacy-gui.svg");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WelcomeStep {
    Intro,
    Store,
    Autostart,
}

#[derive(Clone, Debug)]
pub struct Welcome {
    pub active: bool,
    pub step: WelcomeStep,
    pub start_at_login: bool,
}

impl Default for Welcome {
    fn default() -> Self {
        Self {
            active: false,
            step: WelcomeStep::Intro,
            start_at_login: true,
        }
    }
}

#[derive(Clone, Debug)]
pub enum WelcomeMessage {
    Start,
    ToggleAutostart(bool),
    Finish,
}

fn feature_row<'a>(
    icon_name: &'a str,
    title: impl Into<std::borrow::Cow<'a, str>> + 'a,
    body: impl Into<std::borrow::Cow<'a, str>> + 'a,
) -> Element<'a, Message> {
    widget::row::with_capacity(2)
        .spacing(12)
        .align_y(Alignment::Start)
        .push(widget::icon::from_name(icon_name).size(24).icon())
        .push(
            widget::column::with_capacity(2)
                .spacing(2)
                .push(widget::text::body(title))
                .push(widget::text::caption(body).width(Length::Fill))
                .width(Length::Fill),
        )
        .into()
}

pub fn view(app: &AppModel) -> Element<'_, Message> {
    let mut content = widget::column::with_capacity(8)
        .spacing(20)
        .width(Length::Fill)
        .max_width(680.0);

    match app.welcome.step {
        WelcomeStep::Intro => {
            content = content
                .push(
                    widget::column::with_capacity(2)
                        .spacing(8)
                        .align_x(Alignment::Center)
                        .width(Length::Fill)
                        .push(widget::icon(widget::icon::from_svg_bytes(LOGO_SVG)).size(112))
                        .push(widget::text::title1(fl!("welcome-title")))
                        .push(
                            widget::text::body(fl!("welcome-tagline"))
                                .width(Length::Fill)
                                .align_x(Alignment::Center),
                        ),
                );

            // CLI status card
            let mut cli_card = widget::column::with_capacity(6).spacing(10);
            if let Some(resolved) = &app.cli.resolved {
                let status = match (&app.cli.version, &app.cli.version_error) {
                    (Some(version), _) => fl!("welcome-cli-found", version = version.as_str()),
                    (None, Some(error)) => fl!("welcome-cli-version-error", error = error.as_str()),
                    (None, None) => fl!("welcome-cli-checking"),
                };
                cli_card = cli_card.push(
                    widget::row::with_capacity(2)
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(
                            widget::icon::from_name("emblem-ok-symbolic")
                                .size(20)
                                .icon(),
                        )
                        .push(widget::text::body(status).width(Length::Fill)),
                );
                cli_card = cli_card.push(
                    widget::selectable_text::caption(format!(
                        "{} — {}",
                        resolved.path.display(),
                        resolved.source.label()
                    ))
                    .width(Length::Fill),
                );
            } else {
                if app.cli_downloading || app.cli_download_error.is_none() {
                    cli_card = cli_card.push(
                        widget::row::with_capacity(2)
                            .spacing(10)
                            .align_y(Alignment::Center)
                            .push(widget::indeterminate_circular())
                            .push(
                                widget::text::body(fl!("welcome-cli-downloading"))
                                    .width(Length::Fill),
                            ),
                    );
                    cli_card = cli_card.push(widget::text::caption(fl!(
                        "welcome-cli-not-bundled"
                    )));
                } else {
                    cli_card = cli_card
                        .push(widget::text::title3(fl!("welcome-cli-missing-title")))
                        .push(widget::text::body(fl!("welcome-cli-missing-body")));
                    if let Some(error) = &app.cli_download_error {
                        cli_card = cli_card.push(crate::views::error_box(error.as_str()));
                    }
                    cli_card = cli_card.push(
                        widget::button::suggested(fl!("welcome-cli-retry"))
                            .on_press(Message::DownloadCli),
                    );
                    cli_card = cli_card.push(widget::text::caption(fl!(
                        "welcome-cli-not-bundled"
                    )));
                    cli_card = cli_card.push(
                        widget::row::with_capacity(3)
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(
                                widget::text_input(
                                    fl!("welcome-cli-path-placeholder"),
                                    app.cli_path_input.as_str(),
                                )
                                .on_input(Message::SetCliPathInput)
                                .width(Length::Fill),
                            )
                            .push(
                                widget::button::standard(fl!("welcome-cli-use-path"))
                                    .on_press(Message::SaveCliPath),
                            ),
                    );
                }
            }
            content = content.push(
                widget::container(cli_card)
                    .class(cosmic::theme::Container::Card)
                    .padding(16)
                    .width(Length::Fill),
            );

            // Feature highlights
            let features = widget::column::with_capacity(3)
                .spacing(14)
                .push(feature_row(
                    "drive-harddisk-symbolic",
                    fl!("welcome-feature-stores-title"),
                    fl!("welcome-feature-stores-body"),
                ))
                .push(feature_row(
                    "appointment-new-symbolic",
                    fl!("welcome-feature-schedules-title"),
                    fl!("welcome-feature-schedules-body"),
                ))
                .push(feature_row(
                    "document-revert-symbolic",
                    fl!("welcome-feature-restore-title"),
                    fl!("welcome-feature-restore-body"),
                ));
            content = content.push(features);

            let can_start = app.cli.resolved.is_some();
            let mut actions = widget::row::with_capacity(2)
                .spacing(10)
                .align_y(Alignment::Center);
            let start_button = widget::button::suggested(fl!("welcome-get-started"));
            actions = actions.push(if can_start {
                start_button.on_press(Message::Welcome(WelcomeMessage::Start))
            } else {
                start_button
            });
            if !can_start {
                actions = actions.push(widget::text::caption(fl!("welcome-install-cli-first")));
            }
            content = content.push(actions);
        }
        WelcomeStep::Store => {
            content = content
                .push(widget::text::title1(fl!("welcome-store-title")))
                .push(widget::text::body(fl!("welcome-store-caption")))
                .push(
                    widget::container(store_form::view(&app.store_form).map(Message::StoreForm))
                        .class(cosmic::theme::Container::Card)
                        .padding(16)
                        .width(Length::Fill),
                );
        }
        WelcomeStep::Autostart => {
            content = content
                .push(widget::icon(widget::icon::from_svg_bytes(LOGO_SVG)).size(72))
                .push(widget::text::title1(fl!("welcome-autostart-title")))
                .push(widget::text::body(fl!("welcome-autostart-caption")));

            let mut summary = widget::column::with_capacity(3).spacing(8);
            if let Some(store) = app.config.stores.last() {
                summary = summary.push(
                    widget::row::with_capacity(2)
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(widget::icon::from_name("emblem-ok-symbolic").size(20).icon())
                        .push(widget::text::body(format!(
                            "Store “{}” is ready ({})",
                            store.name, store.url
                        ))),
                );
            }
            if let Some(task) = app.config.tasks.last() {
                summary = summary.push(
                    widget::row::with_capacity(2)
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(widget::icon::from_name("emblem-ok-symbolic").size(20).icon())
                        .push(widget::text::body(format!(
                            "Existing backups imported as task “{}”",
                            task.name
                        ))),
                );
            }
            content = content.push(
                widget::container(summary)
                    .class(cosmic::theme::Container::Card)
                    .padding(16)
                    .width(Length::Fill),
            );

            let autostart_card = widget::settings::item::builder(fl!("welcome-autostart-toggle"))
                .description(fl!("welcome-autostart-toggle-description"))
                .control(
                    widget::toggler(app.welcome.start_at_login)
                        .on_toggle(|value| Message::Welcome(WelcomeMessage::ToggleAutostart(value))),
                );
            content = content.push(
                widget::container(autostart_card)
                    .class(cosmic::theme::Container::Card)
                    .padding(16)
                    .width(Length::Fill),
            );
            content = content.push(widget::text::caption(fl!("welcome-autostart-hint")));

            content = content.push(
                widget::row::with_capacity(2)
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(
                        widget::button::suggested(fl!("welcome-finish"))
                            .on_press(Message::Welcome(WelcomeMessage::Finish)),
                    ),
            );
        }
    }

    widget::container(
        widget::scrollable(
            widget::container(content)
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .padding([28, 24]),
        )
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
