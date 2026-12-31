mod app;
mod autostart;
mod cli;
mod config;
mod filters;
mod forms;
mod history;
mod i18n;
mod manage;
mod restore;
mod runtime;
mod secrets;
mod store_form;
mod tray;
mod usage;
mod views;
mod welcome;

fn main() -> cosmic::iced::Result {
    let requested_languages = i18n_embed::DesktopLanguageRequester::requested_languages();
    i18n::init(&requested_languages);

    let background = std::env::args().any(|arg| arg == "--background");

    let settings = cosmic::app::Settings::default()
        .size(cosmic::iced::Size::new(1100.0, 780.0))
        .exit_on_close(false)
        .no_main_window(true);

    #[cfg(target_os = "linux")]
    let run = cosmic::app::run_single_instance::<app::AppModel>;
    #[cfg(not(target_os = "linux"))]
    let run = cosmic::app::run::<app::AppModel>;

    run(settings, app::Flags { background })
}
