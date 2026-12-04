#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
out="$(realpath -m "$1")"
mkdir -p "$out"
fixtures=crates/tdigi-core/tests/fixtures/pskreporter
(
  cd "$fixtures"
  sha256sum -c SHA256SUMS
)
echo "29900362ed3347e868cb8a603049ef3251538c319757cba37df82011f56d3ac7  scripts/pskreporter/python-ipfix.patch" | sha256sum -c -
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
python3 -m pip install --no-deps --no-binary=:all: --require-hashes --target "$tmp" -r scripts/pskreporter/requirements.txt
patch -d "$tmp" -p1 < scripts/pskreporter/python-ipfix.patch
# Worker uses loopback only, with a deterministic UTC/monotonic clock.
TDIGI_PSK_CAPTURE_DIR="$out" cargo test --locked --release -p tdigi-core --features soapy reporter::tests::worker_loopback_capture --lib -- --exact
parser_args=("$out")
if [[ $# -gt 1 ]]; then parser_args+=(--desktop "$2"); fi
PYTHONPATH="$tmp" python3 scripts/pskreporter/verify.py "${parser_args[@]}" | tee "$out/independent-parser.txt"
license="$(find "$tmp/ipfix-0.9.7.dist-info" -type f -name LICENSE.txt -print -quit)"
test -n "$license"
cp "$license" "$out/python-ipfix-LICENSE.txt"
cp scripts/pskreporter/README.md "$out/README.md"
(cd "$out" && sha256sum worker-*.bin independent-parser.txt python-ipfix-LICENSE.txt README.md > SHA256SUMS)
