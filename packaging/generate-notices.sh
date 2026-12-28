#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/.."
case "${1:?Pass linux, appimage or windows}" in
  linux) target=x86_64-unknown-linux-gnu; features=custom-protocol,soapy;;
  appimage) target=x86_64-unknown-linux-gnu; features=custom-protocol;;
  windows) target=x86_64-pc-windows-msvc; features=custom-protocol,soapy;;
  *) exit 2;;
esac
mkdir -p packaging/generated
cargo about generate --locked --fail --manifest-path crates/tdigi-app/Cargo.toml \
  --features "$features" --config packaging/about.toml --target "$target" \
  --output-file packaging/generated/RUST-NOTICES.html packaging/about.hbs
test -s packaging/generated/RUST-NOTICES.html
python=$(command -v python3 || command -v python)
"$python" packaging/append-crate-notices.py crates/tdigi-app/Cargo.toml "$target" "$features" \
  packaging/generated/RUST-NOTICES.html packaging/notice-exceptions.txt
for holder in 'Chen Yuheng' 'Ethiraric' 'Bourumir Wyngs'; do
  grep -q "$holder" packaging/generated/RUST-NOTICES.html
done
if [[ $1 == windows ]]; then
  cli=crates/tdigi-cli/Cargo.toml
  output=packaging/generated/windows/CLI-NOTICES.html
  cargo about generate --locked --fail --manifest-path "$cli" --features soapy \
    --config packaging/about.toml --target "$target" --output-file "$output" packaging/about.hbs
  "$python" packaging/append-crate-notices.py "$cli" "$target" soapy "$output" packaging/notice-exceptions.txt
fi
