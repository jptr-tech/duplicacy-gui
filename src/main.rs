#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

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

#[cfg(not(target_os = "linux"))]
fn acquire_single_instance() -> Option<std::fs::File> {
    use std::fs::OpenOptions;

    let dir = dirs::data_dir()?.join("duplicacy-gui");
    std::fs::create_dir_all(&dir).ok()?;
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .open(dir.join("single-instance.lock"))
        .ok()?;
    file.try_lock().ok().map(|_| file)
}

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

    #[cfg(not(target_os = "linux"))]
    let _instance_lock = match acquire_single_instance() {
        Some(lock) => lock,
        None => return Ok(()),
    };

    run(settings, app::Flags { background })
}
