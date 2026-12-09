#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
case "$(uname -s)" in
  Linux) profile="${3:-linux}";;
  *) profile="${3:-windows}";;
esac
case "$profile" in linux|windows) ;; *) exit 2;; esac
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}"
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
if [[ "$profile" == linux ]]; then
  mkdir -p "$tmp/tdigi/packaging/generated"
  cp packaging/generated/RUST-NOTICES.html "$tmp/tdigi/packaging/generated/"
fi
(
  cd "$tmp/tdigi"
  mkdir -p .cargo
  lock_hash="$(sha256sum Cargo.lock)"
  # Cargo's source replacement config points to the relative directory within this pack.
  if [[ "$profile" == linux ]]; then
    cargo vendor-filterer --platform=x86_64-unknown-linux-gnu --all-features --versioned-dirs vendor > .cargo/config.toml
    if find vendor -type f \( -iname 'WebView2Loader*.dll' -o -iname 'WebView2Loader*.lib' -o -iname 'WebView2Loader*.a' \) | grep .; then
      echo "Unexpected Windows SDK binary in Linux source pack" >&2
      exit 1
    fi
    cargo metadata --locked --offline --filter-platform x86_64-unknown-linux-gnu --format-version 1 >/dev/null
  else
    cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
    cargo metadata --locked --offline --format-version 1 >/dev/null
  fi
  test "$lock_hash" = "$(sha256sum Cargo.lock)"
)
if [[ "$profile" == linux ]]; then
  python3 packaging/reproducible_tar.py "$dest" "$tmp/tdigi" tdigi
else
  tar -czf "$dest" -C "$tmp" tdigi
fi
