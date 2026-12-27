#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app="${1:?supply the built tdigi-desktop path}"
source "$root/scripts/smoke-cleanup.sh"
tmp="$(mktemp -d -t tdigi-dxcc-XXXXXX)"
trap 'cleanup_desktop_smoke "$tmp" "$tmp/runtime"' EXIT
mkdir -p "$tmp/runtime" "$tmp/out"
chmod 700 "$tmp/runtime"
export TDIGI_COMBINED_FIXTURE_DIR="$tmp/combined-iq"
cargo test --locked -p tdigi-cli --release --test replay combined_replay_exact_messages -- --exact
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 XDG_RUNTIME_DIR="$tmp/runtime"
export GTK_USE_PORTAL=0 GIO_USE_VFS=local
export TDIGI_REVIEW_DIR="$root/docs/review/dxcc/entities"
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session -- python3 "$root/scripts/smoke-settings.py" "$app" "$tmp" "$tmp/out"
