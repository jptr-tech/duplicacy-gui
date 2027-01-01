//! Start-on-login integration.
//!
//! On Linux inside Flatpak the Background portal is used; outside Flatpak an
//! XDG autostart entry is written. macOS gets a LaunchAgent and Windows gets a
//! per-user Run registry entry.

use crate::config::APP_ID;

const BINARY: &str = "duplicacy-gui";
#[cfg(target_os = "linux")]
pub const BACKGROUND_ARG: &str = "--background";

pub async fn apply(start_at_login: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        if crate::cli::is_flatpak() {
            return portal(start_at_login).await;
        }
        return autostart_file(start_at_login).map_err(|error| error.to_string());
    }
    #[cfg(target_os = "macos")]
    {
        return launch_agent(start_at_login).map_err(|error| error.to_string());
    }
    #[cfg(target_os = "windows")]
    {
        return windows_startup(start_at_login);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = start_at_login;
        Err("Start on login is not supported on this system.".into())
    }
}

#[cfg(target_os = "linux")]
async fn portal(start_at_login: bool) -> Result<(), String> {
    let response = ashpd::desktop::background::Background::request()
        .reason("Duplicacy GUI runs quietly in the tray so scheduled backups can run.")
        .auto_start(start_at_login)
        .dbus_activatable(false)
        .command([BINARY, BACKGROUND_ARG])
        .send()
        .await
        .map_err(|error| error.to_string())?
        .response()
        .map_err(|error| error.to_string())?;
    if start_at_login && !response.auto_start() {
        return Err("The desktop declined to start Duplicacy GUI on login.".into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn autostart_path() -> Option<std::path::PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .map(|home| home.join(".config"))
        })?;
    Some(
        config
            .join("autostart")
            .join(format!("{APP_ID}.desktop")),
    )
}

#[cfg(target_os = "linux")]
fn quote(argument: &str) -> String {
    let mut quoted = String::from("\"");
    for character in argument.chars() {
        match character {
            '\\' => quoted.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                quoted.push_str("\\\\");
                quoted.push(character);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(target_os = "linux")]
fn autostart_file(start_at_login: bool) -> std::io::Result<()> {
    let Some(path) = autostart_path() else {
        return Err(std::io::Error::other("no config directory"));
    };
    if !start_at_login {
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let executable = std::env::current_exe()?;
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Duplicacy GUI\nIcon={APP_ID}\nExec={exec} {BACKGROUND_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        exec = quote(&executable.to_string_lossy()),
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, entry)
}

#[cfg(target_os = "macos")]
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(target_os = "macos")]
fn current_uid() -> Option<String> {
    let output = std::process::Command::new("id").arg("-u").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let uid = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!uid.is_empty()).then_some(uid)
}

#[cfg(target_os = "macos")]
fn launch_agent(start_at_login: bool) -> std::io::Result<()> {
    let home = dirs::home_dir().ok_or_else(|| std::io::Error::other("no home directory"))?;
    let path = home
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{APP_ID}.plist"));
    if !start_at_login {
        if let Some(uid) = current_uid() {
            let _ = std::process::Command::new("launchctl")
                .args(["bootout", &format!("gui/{uid}/{APP_ID}")])
                .output();
        }
        return match std::fs::remove_file(&path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    }
    let executable = std::env::current_exe()?;
    let exec = xml_escape(&executable.to_string_lossy());
    let plist = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>{APP_ID}</string>\n  <key>ProgramArguments</key>\n  <array>\n    <string>{exec}</string>\n  </array>\n  <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n"
    );
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&path, plist)?;
    if let Some(uid) = current_uid() {
        let domain = format!("gui/{uid}");
        let path_string = path.to_string_lossy().to_string();
        let _ = std::process::Command::new("launchctl")
            .args(["bootout", &format!("{domain}/{APP_ID}")])
            .output();
        let status = std::process::Command::new("launchctl")
            .args(["bootstrap", &domain, &path_string])
            .output()?;
        if !status.status.success() {
            let output = std::process::Command::new("launchctl")
                .args(["load", "-w", &path_string])
                .output()?;
            if !output.status.success() {
                return Err(std::io::Error::other(format!(
                    "Could not load launch agent: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn windows_startup(start_at_login: bool) -> Result<(), String> {
    let key = "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    if start_at_login {
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let value = format!("\"{}\"", executable.display());
        let output = std::process::Command::new("reg")
            .args(["add", key, "/v", "DuplicacyGui", "/t", "REG_SZ", "/d", &value, "/f"])
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).to_string());
        }
    } else {
        let _ = std::process::Command::new("reg")
            .args(["delete", key, "/v", "DuplicacyGui", "/f"])
            .output();
    }
    Ok(())
}
