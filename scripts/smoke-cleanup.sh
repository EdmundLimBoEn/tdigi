#!/usr/bin/env bash

cleanup_desktop_smoke() {
  local status=$? directory=$1 runtime=$2 error failures=0
  # dbus-run-session can exit before the private document portal unmounts.
  # A service can also create a runtime file while rm walks the directory.
  for _ in {1..100}; do
    if mountpoint -q -- "$runtime/doc"; then
      error="Document portal still mounted at $runtime/doc"
    elif error=$(rm -rf --one-file-system -- "$directory" 2>&1); then
      return "$status"
    elif [[ ! -d "$runtime" ]] || (( ++failures == 3 )); then
      break
    fi
    sleep 0.02
  done
  printf '%s\n' "$error" >&2
  if (( status == 0 )); then return 1; fi
  return "$status"
}
