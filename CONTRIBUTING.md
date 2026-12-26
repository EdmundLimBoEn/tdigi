# Contributing

TDIGI is licensed under GPL-3.0-or-later. Check the licence of every dependency and copied data file before proposing it. Follow the notice process in `packaging/` for distributed dependencies.

For a radio driver, start with [Add a radio](docs/ADDING-A-RADIO.md). Include protocol tests that run without hardware and describe any hardware tests separately.

Run the checks from the repository root before opening a pull request:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test crates/tdigi-app/tests/*.test.mjs
```

On edserve, set `CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared"` before running Cargo. Check Linux and Windows paths when changing hardware or platform code.

## Checking several branches together

To catch incompatible code or tests across independent changes, run this
from the repository root with a common base and at least two distinct local revisions. Use only
trusted changes because Cargo can execute build scripts. You need the
desktop and SoapySDR build dependencies.

```sh
scripts/check-branches.sh origin/main radio-change cli-change
```

The script applies each committed diff in order in a temporary directory.
It stops on conflicts and otherwise runs Cargo check on all workspace
targets, including tests. It leaves your checkout and branches alone.
For example, this catches a test that still calls a function whose
signature changed on another branch. Run the normal tests separately
to check behavior.
