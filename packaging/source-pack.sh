#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
dest="$(realpath -m "${1:?Output archive required}")"
mkdir -p "$(dirname "$dest")"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
mkdir "$tmp/tdigi"
if [[ $# -ge 2 ]]; then
  tar -xf "$2" -C "$tmp/tdigi"
else
  git archive HEAD | tar -x -C "$tmp/tdigi"
fi
(
  cd "$tmp/tdigi"
  mkdir -p .cargo
  # Cargo's source replacement config points to the relative directory within this pack.
  cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
  cargo metadata --locked --offline --format-version 1 >/dev/null
)
tar -czf "$dest" -C "$tmp" tdigi
