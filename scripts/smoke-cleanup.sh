#!/usr/bin/env bash

cleanup_desktop_smoke() {
  local status=$? directory=$1 portal=$2/doc
  # dbus-run-session can exit before the private document portal unmounts.
  # Never descend into its FUSE mount, even if the service is stuck.
  for _ in {1..100}; do
    mountpoint -q -- "$portal" || break
    sleep 0.02
  done
  if mountpoint -q -- "$portal"; then
    printf 'Document portal still mounted at %s\n' "$portal" >&2
  elif rm -rf --one-file-system -- "$directory"; then
    return "$status"
  fi
  if (( status == 0 )); then return 1; fi
  return "$status"
}
