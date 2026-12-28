#!/usr/bin/env bash

set -euo pipefail

PLATFORM=""
REPO_PATH=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --path)
            REPO_PATH="${2:-}"
            shift 2
            ;;
        --platform)
            PLATFORM="${2:-}"
            shift 2
            ;;
        -h|--help)
            echo "Usage: $0 [--path <repo_path>] [--platform <ubuntu|macos>]"
            exit 0
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

detect_platform() {
    local uname_out
    uname_out="$(uname -s)"

    case "${uname_out}" in
        Darwin)
            echo "macos"
            ;;
        Linux)
            # TODO: fix the other platforms
            echo "ubuntu"
            ;;
        *)
            echo "unsupported"
            ;;
    esac
}

# Common instructions

# Detect the platform
if [[ -z "${PLATFORM}" ]]; then
    PLATFORM="$(detect_platform)"
fi
echo "Target platform: $PLATFORM"

# Detect the repo absolute path
if [[ -z "${REPO_PATH}" ]]; then
    REPO_PATH="$(pwd)"
else
    REPO_PATH="$(realpath "${REPO_PATH}")"
fi
echo "Exec path (should be repo root): $REPO_PATH"
