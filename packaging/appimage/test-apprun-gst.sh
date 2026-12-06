#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
host="/opt/host-qt/lib/plugins"
scratch="$(mktemp -d)"
trap 'rm -rf "$scratch"' EXIT

write_probe() {
  local appdir="$1"
  mkdir -p "$appdir/usr/bin"
  cat > "$appdir/usr/bin/tdigi-desktop" <<'PROBE'
#!/usr/bin/env bash
printf 'GST_PLUGIN_SYSTEM_PATH=%s\n' "${GST_PLUGIN_SYSTEM_PATH-<unset>}"
printf 'GST_PLUGIN_SYSTEM_PATH_1_0=%s\n' "${GST_PLUGIN_SYSTEM_PATH_1_0-<unset>}"
printf 'QT_PLUGIN_PATH=%s\n' "${QT_PLUGIN_PATH-}"
PROBE
  chmod +x "$appdir/usr/bin/tdigi-desktop"
}

write_legacy() {
  local appdir="$1" target="$2"
  cat > "$appdir/AppRun.wrapped" <<EOF
#!/usr/bin/env bash
set -euo pipefail
old_env="\${QT_PLUGIN_PATH-}"
export GST_PLUGIN_SYSTEM_PATH="\$APPDIR/usr/lib/gstreamer:\${old_env}"
export GST_PLUGIN_SYSTEM_PATH_1_0="\$APPDIR/usr/lib/gstreamer-1.0:\${old_env}"
exec "$target" "\$@"
EOF
  chmod +x "$appdir/AppRun.wrapped"
}

assert_clean() {
  local envfile="$1" bundled="${2-}"
  local system current qt
  system="$(sed -n 's/^GST_PLUGIN_SYSTEM_PATH=//p' "$envfile")"
  current="$(sed -n 's/^GST_PLUGIN_SYSTEM_PATH_1_0=//p' "$envfile")"
  qt="$(sed -n 's/^QT_PLUGIN_PATH=//p' "$envfile")"
  [[ "$qt" == "$host" ]] || return 1
  if [[ "$system" == *"$host"* || "$current" == *"$host"* ]]; then
    echo "host Qt path leaked into GStreamer system variables" >&2
    echo "GST_PLUGIN_SYSTEM_PATH=$system" >&2
    echo "GST_PLUGIN_SYSTEM_PATH_1_0=$current" >&2
    return 1
  fi
  if [[ -n "$system" || "$current" != "$bundled" ]]; then
    echo "unexpected GStreamer system paths" >&2
    cat "$envfile" >&2
    return 1
  fi
}

launch() {
  local appdir="$1"
  # The probe binary only prints its environment. Bound the wait so a GUI
  # target, a stdin read, or a stuck child fails the test instead of CI.
  timeout 5s env -u GST_PLUGIN_SYSTEM_PATH -u GST_PLUGIN_SYSTEM_PATH_1_0 \
    APPDIR="$appdir" QT_PLUGIN_PATH="$host" \
    "$appdir/AppRun.wrapped" </dev/null > "$appdir/env.txt"
}

old="$scratch/old"
write_probe "$old"
write_legacy "$old" "$old/usr/bin/tdigi-desktop"
launch "$old"
if assert_clean "$old/env.txt"; then
  echo "old AppRun.wrapped unexpectedly dropped the host Qt path" >&2
  exit 1
fi
echo "old AppRun.wrapped leaks the host Qt path:"
cat "$old/env.txt" >&2

fixed="$scratch/fixed"
write_probe "$fixed"
printf '[Desktop Entry]\nType=Application\nName=TDIGI test\nExec=tdigi-desktop\n' > "$fixed/tdigi.desktop"
bash "$root/install-gst-launcher.sh" "$fixed"
target="$(sed -n 's/^Exec=//p' "$fixed/tdigi.desktop")"
write_legacy "$fixed" "$fixed/usr/bin/$target"
launch "$fixed"
assert_clean "$fixed/env.txt"

mkdir -p "$fixed/usr/lib/gstreamer-1.0"
: > "$fixed/usr/lib/gstreamer-1.0/libgst-fixture.so"
launch "$fixed"
assert_clean "$fixed/env.txt" "$fixed/usr/lib/gstreamer-1.0"
echo "AppRun.wrapped GStreamer paths exclude the host Qt path"
