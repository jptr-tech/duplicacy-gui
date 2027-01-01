# TODO

## macOS & Windows support

Goal: get Duplicacy GUI working reasonably on macOS and Windows, not just compiling.

### Cross-platform lifecycle (biggest blocker)
- [x] Make background mode work without a tray on non-Linux (opens the window instead of starting invisibly).
  - [ ] Optional follow-up: add a native Windows/macOS tray or menu bar implementation.
  - Currently `tray::subscription()` is a no-op outside Linux.
- [ ] Add a way to open/focus the main window from the tray/menu bar and to quit from it.
- [x] Add single-instance locking on macOS and Windows via an OS file lock.
  - [ ] Follow-up: focus/open the existing window when a second instance launches.
  - [ ] Handle macOS app reopen/activate events (Dock icon click) and Windows second-instance activation.
- [ ] Handle macOS app reopen/activate events (Dock icon click) and Windows second-instance activation.
- [ ] Make close behavior platform-appropriate:
  - Either keep running in tray/menu bar when the window is closed, or actually exit; avoid hidden orphan processes.
- [ ] Ensure scheduled jobs and ticks keep running while hidden/backgrounded on Windows and macOS.

### Window & UI behavior
- [ ] Review the undecorated/transparent window setup (`decorations: false`, `transparent: true`) on Windows and macOS.
  - Verify move/resize/minimize/maximize/close controls work.
  - Verify macOS traffic-light buttons and title bar behavior, or use native decorations on those platforms.
  - Verify transparency/rendering works with wgpu on Windows/macOS.
- [x] Add Windows release GUI subsystem (`#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]`) so release builds don’t open a console window.
- [ ] Decide how to handle Duplicacy CLI child processes on Windows so no console windows flash when running commands.
- [ ] Check bundled/fallback icons render on Windows/macOS and add native app/tray icon assets (`.ico` / `.icns`).
- [ ] Test file pickers (`rfd` fallback via libcosmic) on both platforms.
- [ ] Verify `open::that_detached` opens the activity log, data folder, and links correctly on both platforms.
- [ ] Check system theme/font rendering; ensure a sensible default theme if COSMIC theme services aren’t present.

### Notifications & autostart
- [x] Implement desktop notifications on Windows and macOS via `notify-rust`.
- [x] Fix macOS autostart:
  - [x] `launchctl bootstrap`/`bootout` when enabling/disabling, with `launchctl load` fallback.
  - [x] Properly XML-escape the executable path in the plist.
  - [x] LaunchAgent starts the app visibly (matches non-Linux background behavior).
- [ ] Test Windows autostart registry entry (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`), including quoted executable path and background mode.

### Filesystem, cleanup & platform quirks
- [x] Replace Windows local target cleanup’s `cmd /C rmdir` with an internal cross-platform `std::fs::remove_dir` action.
- [ ] Fix Windows SFTP empty-target removal: currently automatic cleanup returns unsupported on non-Unix.
- [ ] Test macOS SFTP target cleanup (`sftp` + `SSH_ASKPASS` + known_hosts) across OpenSSH versions.
- [ ] Check Samba/flat/local path handling on Windows (e.g. `samba://` path semantics).
- [x] Restrict `secrets.json` permissions on Windows via `icacls`; Unix/macOS gets `0600`.
- [x] Verified official CLI assets: `osx_x64`, `osx_arm64`, `win_x64`, `win_i386` (no Windows ARM64 release).
- [x] Defer CLI updates on Windows while a job is active and report a clear replacement error.
- [ ] Test Windows paths (backslashes, drive letters, spaces, non-ASCII) for repositories, stores, filters, restore destinations, and app data/config dirs.
- [ ] Confirm `dirs::config_dir()`/`dirs::data_dir()` locations are acceptable on Windows and macOS and documented in Settings.
- [ ] Check macOS Gatekeeper behavior for the downloaded CLI binary and app bundle.

### Packaging & distribution
- [ ] Add macOS app bundle packaging (`Info.plist`, bundle identifier, icon `.icns`, optional `LSUIElement` for menu-bar mode) and code signing/notarization.
- [x] Add GitHub Actions release workflow on `v*` tags building the Flatpak, Windows binary, and macOS binary, with release notes generated from conventional commits.
- [ ] Add Windows packaging: exe icon, version info/manifest, installer (NSIS/MSI/MSIX), and code signing to avoid SmartScreen warnings.
- [ ] Add `justfile` recipes or scripts for Windows/macOS debug builds and packaging.
- [ ] Provide x64 and arm64 builds where Duplicacy CLI supports them.

### Verification checklist
- [ ] Get `cargo check`, `cargo test`, and `cargo build` passing on Windows and macOS toolchains.
- [ ] Smoke test on each platform:
  - [ ] First-run/welcome and CLI download.
  - [ ] Local and SFTP store setup, plus import flow.
  - [ ] Task creation, init, manual backup, cancel, schedule run, sleep/wake catch-up.
  - [ ] Excludes tree (whole-row exclude, arrow expand, no phantom rescans).
  - [ ] Restore file tree, selective restore, cancel restore.
  - [ ] Storage usage scan/cache and Home dashboard/history/error cleanup.
  - [ ] Manage backups prune/delete and empty-target removal.
  - [ ] Tray/menu bar icon, hide/restore window, quit, autostart.
  - [ ] Notifications.
  - [ ] Activity log/data folder opening.
