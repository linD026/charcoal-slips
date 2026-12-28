#!/usr/bin/env bash

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
source "${SCRIPT_DIR}/common_build_clean.sh"

# Platform specific build functions

clean_ubuntu() {
    rm -f ~/.local/share/applications/ccslips.desktop \
          ~/.local/share/applications/ccslips.Desktop \
          ~/.local/share/icons/hicolor/128x128/apps/ccslips.png

    update-desktop-database ~/.local/share/applications
    gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor 2>/dev/null || true
    echo "Cleaned up Charcoal Slips desktop entry and icon."

    # We manually run cargo clean
    #cargo clean
    echo "Manually run:"
    echo "    cargo clean"
}

clean_macos() {
    echo "No support"
    exit 1
}

case "${PLATFORM}" in
    ubuntu)
        clean_ubuntu
        ;;
    macos)
        clean_macos
        ;;
    *)
        echo "Error: Unsupported or unrecognized platform '${PLATFORM}'." >&2
        echo "Supported platforms: ubuntu, macos" >&2
        exit 1
        ;;
esac
