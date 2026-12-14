#!/usr/bin/env bash
set -eu
diff=$(git diff --no-ext-diff -U0 "${1:?pass the base commit}" -- '*.rs' '*Cargo.toml' '*clippy.toml' '.github/workflows/*.yml')
if grep -E '^\+' <<< "$diff" | grep -E \
    -e '^\+[[:space:]]*#!?[[:space:]]*\[[[:space:]]*(cfg_attr.*,[[:space:]]*)?(allow|expect|ignore)\b' \
    -e '[[:space:]](-A|--allow)([ =]|[a-z])' \
    -e "=[[:space:]]*['\"]allow['\"]|allowed-[a-z-]+[[:space:]]*="; then
    echo 'Remove the new suppression. Fix the lint or run the test with a deterministic fixture.' >&2
    exit 1
fi
