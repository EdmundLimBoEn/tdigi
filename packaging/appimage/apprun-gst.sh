#!/usr/bin/env bash
# AppImageKit AppRun.c (5735cc5, shipped as AppRun.wrapped) still holds the
# QT_PLUGIN_PATH pointer when it assigns both GST_PLUGIN_SYSTEM_PATH values.
set -euo pipefail
appdir="$(cd "$(dirname "$(readlink -f "$0")")/../.." && pwd)"
shopt -s nullglob
assign() {
  local key="$1" dir="$2"
  local plugins=("$dir"/*.so)
  if ((${#plugins[@]} > 0)); then
    export "$key=$dir"
  else
    export "$key="
  fi
}
assign GST_PLUGIN_SYSTEM_PATH "$appdir/usr/lib/gstreamer"
assign GST_PLUGIN_SYSTEM_PATH_1_0 "$appdir/usr/lib/gstreamer-1.0"
exec "$appdir/usr/bin/tdigi-desktop" "$@"
