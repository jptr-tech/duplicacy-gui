# Name of the application's binary.
name := 'duplicacy-gui'
# The unique ID of the application.
appid := 'tech.jptr.duplicacy-gui'
# Flatpak manifest path.
manifest := 'flatpak/' + appid + '.json'

# Default recipe: run the app with the debug cargo profile.
default: run

# Show all available commands.
help:
    @just --list --list-heading $'Available commands:\n'

# Run the app with the debug cargo profile.
run *args:
    cargo run {{args}}

# Compile with the debug profile.
build-debug *args:
    cargo build {{args}}

# Compile with the release profile.
build-release *args:
    cargo build --release --locked {{args}}

# Type-check the project.
check:
    cargo check

# Remove Cargo build artifacts and stale Flatpak build trees.
clean:
    cargo clean
    rm -rf .flatpak-builder/build .flatpak-builder/build-dir

# Remove all Flatpak builder state, including downloads and cache.
clean-flatpak-all:
    rm -rf .flatpak-builder

# Regenerate the Flatpak Cargo dependency manifest from Cargo.lock.
flatpak-cargo-sources:
    #!/usr/bin/env bash
    set -euo pipefail
    scratch=$(mktemp -d)
    trap 'rm -rf "$scratch"' EXIT
    curl -fsSL https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/master/cargo/flatpak-cargo-generator.py -o "$scratch/generator.py"
    python3 -m venv "$scratch/.venv"
    "$scratch/.venv/bin/python" -m pip install -q 'aiohttp>=3.9.5,<4' 'tomlkit>=0.13.3,<1'
    "$scratch/.venv/bin/python" "$scratch/generator.py" Cargo.lock -o flatpak/cargo-sources.json

# Build, install, and run the Flatpak.
flatpak:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f flatpak/cargo-sources.json ] || [ Cargo.lock -nt flatpak/cargo-sources.json ]; then
        just flatpak-cargo-sources
    fi
    flatpak-builder --user --install --force-clean --assumeyes --disable-rofiles-fuse \
        --state-dir=.flatpak-builder .flatpak-builder/build-dir {{manifest}}
    flatpak run {{appid}}

# Build an installable Flatpak bundle under dist/.
flatpak-bundle:
    #!/usr/bin/env bash
    set -euo pipefail
    if [ ! -f flatpak/cargo-sources.json ] || [ Cargo.lock -nt flatpak/cargo-sources.json ]; then
        just flatpak-cargo-sources
    fi
    mkdir -p dist
    flatpak-builder --user --force-clean --assumeyes --disable-rofiles-fuse \
        --state-dir=.flatpak-builder --repo=.flatpak-builder/repo \
        .flatpak-builder/build-dir {{manifest}}
    flatpak build-bundle .flatpak-builder/repo dist/{{appid}}.flatpak {{appid}}

# Install the release build and resources into ~/.local (for non-Flatpak use).
install-local: build-release
    #!/usr/bin/env bash
    set -euo pipefail
    prefix="${HOME}/.local"
    install -Dm0755 target/release/{{name}} "$prefix/bin/{{name}}"
    install -Dm0644 resources/app.desktop "$prefix/share/applications/{{appid}}.desktop"
    install -Dm0644 resources/app.metainfo.xml "$prefix/share/metainfo/{{appid}}.metainfo.xml"
    install -Dm0644 resources/icons/hicolor/scalable/apps/{{appid}}.svg "$prefix/share/icons/hicolor/scalable/apps/{{appid}}.svg"
    install -Dm0644 resources/icons/hicolor/512x512/apps/{{appid}}.png "$prefix/share/icons/hicolor/512x512/apps/{{appid}}.png"
    install -Dm0644 resources/icons/hicolor/256x256/apps/{{appid}}.png "$prefix/share/icons/hicolor/256x256/apps/{{appid}}.png"
    install -Dm0644 resources/icons/hicolor/symbolic/apps/{{appid}}-symbolic.svg "$prefix/share/icons/hicolor/symbolic/apps/{{appid}}-symbolic.svg"
    install -Dm0644 resources/icons/hicolor/symbolic/apps/{{appid}}-syncing-symbolic.svg "$prefix/share/icons/hicolor/symbolic/apps/{{appid}}-syncing-symbolic.svg"
    install -Dm0644 resources/icons/hicolor/symbolic/apps/{{appid}}-error-symbolic.svg "$prefix/share/icons/hicolor/symbolic/apps/{{appid}}-error-symbolic.svg"
    echo "Installed to $prefix"
