# Contributing

TDIGI is licensed under GPL-3.0-or-later. Check the licence of every dependency and copied data file before proposing it. Follow the notice process in `packaging/` for distributed dependencies.

For a radio driver, start with [Add a radio](docs/ADDING-A-RADIO.md). Include protocol tests that run without hardware and describe any hardware tests separately.

On edserve, give each checkout its own directory under the shared Cargo
cache. Two worktrees using the same output directory can run each other’s
test binaries even if you build them one at a time. Run this in the shell
you use for the checkout and repeat it when you switch worktrees.
If Git cannot locate the checkout, stop and check your working directory
before running Cargo. Avoid cleaning the shared cache or its parent.

```sh
checkout=$(git rev-parse --show-toplevel) &&
    export CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared/tdigi$checkout"
```

For repeated local DSP tests, you can optimize just `tdigi-core` while
keeping debug assertions. The first build takes longer. Add a test filter
such as `slice::tests::` at the end to run a subset.

```sh
cargo test --locked -p tdigi-core --lib --config 'profile.test.package.tdigi-core.opt-level=1'
```

Run the full checks from the repository root before opening a pull request.

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test crates/tdigi-app/tests/*.test.mjs
```

Check Linux and Windows paths when changing hardware or platform code.
