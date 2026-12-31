# Duplicacy GUI

A calm, modern COSMIC desktop front-end for the [Duplicacy](https://duplicacy.com/) backup CLI.

Duplicacy GUI is a transparent wrapper around the real `duplicacy` binary: every operation
shows the exact command it runs and streams the CLI's output in the Activity panel, and
nothing is hidden from you.

## Features

- **Friendly onboarding** — the latest official Duplicacy CLI is downloaded automatically;
  connecting a store is a short form (Storage URL, store name, optional encryption) with
  everything else under **Advanced settings**; if the store already contains Duplicacy
  backups you are prompted to import them as tasks.
- **Stores** — local disks, SFTP, Amazon S3, S3-compatible storage, Wasabi, Backblaze B2,
  Storj, WebDAV, Samba, Dropbox, Google Drive, OneDrive, or any custom Duplicacy URL.
- **Tasks** — just pick a folder and a task name; the backup ID is auto-generated as
  `<hostname>-<folder>` (e.g. `1040g11-home`). The store, backup ID, tag, threads, hash
  detection, chunk size, zstd compression, and **Erasure coding** live under **Advanced settings**.
  Erasure coding is enabled by default (`5:1` data:parity shards — tolerates one damaged shard,
  ~20% extra storage; can be changed or disabled there).
- **Excludes & filters** — an interactive folder tree lets you expand directories and click
  Exclude on files or folders, alongside an editable pattern list (Duplicacy wildcard and
  regex syntax) with quick-add presets for caches, Trash, node_modules, .git, and temp files.
- **Schedules** — automatic backups with optional pruning (retention policies) and
  integrity checks, while the app runs in the background.
- **Restore** — pick a store, choose any backup ID that exists in it (even ones never set
  up as tasks on this computer), browse revisions and files, restore individual files or
  the whole snapshot, choose the destination, and control overwrite/delete/ownership
  behaviour.
- **Tray status indicator** — a live StatusNotifier icon (idle / working / error) with
  a menu to open the app, run a backup now, and quit.
- **Start on login** — prompted after onboarding; uses the Background portal inside
  Flatpak and XDG autostart elsewhere. macOS LaunchAgent and Windows Run key support is
  included too.
- **SFTP & Tailscale SSH** — Duplicacy talks SFTP directly; new host keys are pinned on first connection in `.duplicacy/known_hosts` and the app passes a probe repository so verification works without OpenSSH. Settings can reset saved host keys.
- **Transparency** — a persistent activity log (`~/.local/share/duplicacy-gui/logs/activity.log`,
  or inside the Flatpak sandbox) records commands (with credentials redacted) and output.
- **COSMIC theming** — built with libcosmic, uses the COSMIC design language and icons.
  The app icon is a re-creation of the Duplicacy cube in a pastel-outlined COSMIC style
  (SVG and PNG).

## The Duplicacy CLI

Duplicacy GUI does **not** bundle or redistribute the Duplicacy CLI. On first run it looks for:

1. A path set in **Settings → Duplicacy CLI → Use a specific binary**
2. Its own managed copy in the app data directory (`~/.local/share/duplicacy-gui/bin/duplicacy`,
   or the Flatpak sandbox equivalent)
3. `duplicacy` on `PATH`

If none is found, the welcome screen (and Settings) can download the latest official
release for your platform from [GitHub](https://github.com/gilbertchen/duplicacy/releases)
into the managed location. Duplicacy has its own license (free for personal use); see
[duplicacy.com](https://duplicacy.com/).

## Building and running

Dependencies: Rust (edition 2024, tested with 1.101), `just`, and for Flatpak:
`flatpak-builder` plus `org.freedesktop.Sdk//25.08`,
`org.freedesktop.Sdk.Extension.rust-stable//25.08`, and `com.system76.Cosmic.BaseApp//stable`.

```sh
# Run the app with the debug cargo profile
just run

# Build and install the Flatpak, then launch it
just flatpak

# Other recipes
just build-debug
just build-release
just check
just flatpak-cargo-sources   # regenerate flatpak/cargo-sources.json from Cargo.lock
just flatpak-bundle          # create dist/tech.jptr.duplicacy-gui.flatpak
just install-local           # install binary + desktop/icons into ~/.local
```

`flatpak/cargo-sources.json` is generated on demand by `just flatpak` if missing or older
than `Cargo.lock`.

## Flatpak notes

- The Flatpak uses the COSMIC BaseApp and ships the CosmicTheme frosted defaults so
  transparency and theme modes resolve inside the sandbox.
- It requests `--filesystem=host` because a backup tool must be able to read the folders
  you choose and write `.duplicacy` metadata next to them, wherever they live.
- Flatpak state is isolated in the app's sandbox: configuration and credentials live under
  `~/.var/app/tech.jptr.duplicacy-gui/config/` (`tech.jptr.duplicacy-gui/config.json` and
  `duplicacy-gui/secrets.json`), and the downloaded CLI plus activity logs live under
  `~/.var/app/tech.jptr.duplicacy-gui/data/duplicacy-gui/`. The native build keeps its own
  copy under `~/.config/` and `~/.local/share/`.
- Start on login uses the XDG Background portal.

## Where data lives (non-Flatpak)

- App configuration: `~/.config/tech.jptr.duplicacy-gui/config.json`
- Credentials: `~/.config/duplicacy-gui/secrets.json` (file mode 0600; never written into
  your repositories — passed to the CLI through `DUPLICACY_*` environment variables)
- Managed CLI: `~/.local/share/duplicacy-gui/bin/duplicacy`
- Activity log: `~/.local/share/duplicacy-gui/logs/activity.log`

Each task's repository gets a normal `.duplicacy/` directory, so the same folder can still
be used with the `duplicacy` CLI directly. Tasks with an existing `.duplicacy` configuration
for the same storage URL and backup ID are adopted without running `init`.

## Project layout

- `src/app.rs` — application model, messages, update logic, jobs, restore/task/schedule flows
- `src/cli.rs` — CLI resolution, GitHub release download, command execution and output parsing
- `src/runtime.rs` — active job, queue, and transparent activity log
- `src/config.rs` — JSON config schema, env-var mapping, schedule time calculations
- `src/secrets.rs` — 0600 credential store
- `src/store_form.rs`, `src/forms.rs`, `src/views.rs`, `src/welcome.rs` — UI
- `src/tray.rs` — StatusNotifier tray indicator (`ksni`)
- `src/autostart.rs` — Background portal / XDG autostart / LaunchAgent / registry
- `resources/` — icons (SVG + PNG, symbolic tray icons), desktop entry, AppStream metadata
- `flatpak/` — Flatpak manifest, generated Cargo sources, CosmicTheme defaults
