#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
source_file="crates/tdigi-core/src/session.rs"
backup="$(mktemp)"
cp "$source_file" "$backup"
trap 'cp "$backup" "$source_file"; rm -f "$backup"' EXIT

for mutation in skip-retune skip-flush; do
  cp "$backup" "$source_file"
  python3 - "$source_file" "$mutation" <<'PY'
from pathlib import Path
import re, sys
file, mutation = Path(sys.argv[1]), sys.argv[2]
source = file.read_text()
if mutation == "skip-retune":
    source, count = re.subn(
        r"crate::radio::RadioControl::set_rx_center\(\s*&mut \*source,\s*request\.center_hz,\s*cancel,\s*\)\?",
        "crate::radio::RetuneOutcome { info: source.info(), provenance: crate::radio::CentreProvenance::Verified, discarded_samples: 0 }",
        source,
        count=1,
    )
else:
    source, count = re.subn(r"pending\.slots\.clear\(\);", "// Mutation: leave old slots queued.", source, count=1)
assert count == 1, mutation
file.write_text(source)
PY
  if output="$(cargo test --locked -p tdigi-core --release --features soapy band_retune_drains_old_work_and_replaces_slice_and_sample_epoch -- --nocapture 2>&1)"; then
    printf '%s\n' "$output"
    echo "Mutation survived: $mutation" >&2
    exit 1
  fi
  printf '%s\n' "$output"
  grep -E 'test .*band_retune_drains_old_work_and_replaces_slice_and_sample_epoch .* FAILED' <<<"$output"
  echo "Mutation rejected: $mutation"
done
