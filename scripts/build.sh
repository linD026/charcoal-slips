#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "${SCRIPT_DIR}/common_build_clean.sh"

# Platform specific build functions

build_ubuntu() {
    # Build the app
    cargo build --release

    # Setup icon
    mkdir -p ~/.local/share/icons/hicolor/128x128/apps
    cp static/app_icon.png ~/.local/share/icons/hicolor/128x128/apps/ccslips.png

    # Write .desktop file (lowercase extension, preserved newlines, full binary path)
    mkdir -p ~/.local/share/applications
    cat > ~/.local/share/applications/ccslips.desktop <<EOF
[Desktop Entry]
Type=Application
Name=Charcoal Slips
Exec=${REPO_PATH}/target/release/ccslips
Icon=ccslips
StartupWMClass=ccslips
Terminal=false
Categories=Utility;Development;
EOF

    # Refresh desktop database and icon cache
    update-desktop-database ~/.local/share/applications
    gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor 2>/dev/null || true
}

build_macos() {
    echo "No support"
    exit 1
}


case "${PLATFORM}" in
    ubuntu)
        build_ubuntu
        ;;
    macos)
        build_macos
        ;;
    *)
        echo "Error: Unsupported or unrecognized platform '${PLATFORM}'." >&2
        echo "Supported platforms: ubuntu, macos" >&2
        exit 1
        ;;
esac
