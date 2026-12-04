#!/usr/bin/env bash
set -euo pipefail

# WebKit's compile-time helper directory is both an executable path and a
# bubblewrap bind path. Tauri relocates it; bwrap requires absolute destinations.
# Normalize only these relocated paths, preserving every sandbox option and FD.
root="$(pwd -P)"
real="$root/bin/bwrap.real"
[[ "$root" == */usr && -x "$real" ]]

normalize() {
    normalized="$1"
    case "$1" in
        ././/lib/x86_64-linux-gnu/webkit2gtk-4.1|././/lib/x86_64-linux-gnu/webkit2gtk-4.1/*|././/bin/xdg-dbus-proxy)
            normalized="$root/${1#././/}"
            ;;
    esac
}

arguments=()
while (( $# )); do
    if [[ "$1" == --args ]]; then
        fd="$2"
        [[ "$fd" =~ ^[0-9]+$ ]]
        mapfile -d '' -t sandbox_arguments <&"$fd"
        temp="$(mktemp "${XDG_RUNTIME_DIR:-/tmp}/tdigi-bwrap.XXXXXX")"
        trap 'rm -f "$temp"' EXIT
        {
            for argument in "${sandbox_arguments[@]}"; do
                normalize "$argument"
                printf '%s\0' "$normalized"
            done
        } > "$temp"
        exec {new_fd}<"$temp"
        rm -f "$temp"
        trap - EXIT
        arguments+=(--args "$new_fd")
        shift 2
    else
        normalize "$1"
        arguments+=("$normalized")
        shift
    fi
done
exec "$real" "${arguments[@]}"
