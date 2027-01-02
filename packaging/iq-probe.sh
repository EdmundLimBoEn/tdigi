#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
target=${1:?pass Rust target}
binary=${2:?pass probe binary}
case "$target" in
  aarch64-apple-darwin) python=python3 ;;
  x86_64-pc-windows-msvc) python=python ;;
  *) exit 2 ;;
esac
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
cp "$binary" LICENSE docs/radios/IC-7760.md "$stage/"
cp crates/tdigi-core/vendor/vail/NOTICE.txt "$stage/VAIL-NOTICE.txt"
printf '<!doctype html><html><meta charset="utf-8"><title>TDIGI I/Q probe</title></html>\n' > "$stage/NOTICES.html"
"$python" packaging/append-crate-notices.py crates/tdigi-ic7760-iq/Cargo.toml "$target" "" \
  "$stage/NOTICES.html" packaging/notice-exceptions.txt
git rev-parse HEAD > "$stage/REVISION"
mkdir -p dist
tar -czf "dist/tdigi-iq-probe-$target.tar.gz" -C "$stage" .
