# Project rules for agents

## Frontend parity

TDIGI must keep feature parity across its frontends whenever a feature is added or changed (Edmund, 13 Dec 2026). The frontends are:

- the desktop app (`crates/tdigi-app`)
- the command-line tool (`crates/tdigi-cli`, commands `tdigi m1 replay` and `tdigi m1 live`)
- a TUI, if one is added later. None exists today.

If a feature cannot apply to a frontend, say so in the PR and why. Example: waterfall zoom is desktop only because `tdigi-cli` has no waterfall.

## UI strings

- **Never put raw `pending:*` tokens in the UI.** Write a readable English placeholder instead. `crates/tdigi-app/tests/transmit.test.mjs` already checks the transmit controls for this.
- **Log every new or changed user-facing string in [`docs/NEW-STRINGS.md`](../NEW-STRINGS.md)** with its key, placeholder and context. Edmund writes all final wording himself and corrects placeholders later.

## Verify your own changes

- Run the checks yourself before opening a PR or saying something works:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
node --test crates/tdigi-app/tests/*.test.mjs
```

- For UI changes, also run the desktop smoke test `scripts/smoke-ui.sh` and look at the screenshots it writes.
- Say what ran and what the result was.
- No tautological tests. A test must be able to fail if the behaviour breaks, and must not restate the implementation.
- For waterfall input changes, test wheel, pinch, pan, click and drag, and check that the waterfall keeps its history across zoom steps.

## Prototyping

For UI work where the right answer is unclear, build 2 or 3 variants side by side and show them to Edmund before picking one. Put each variant on real TDIGI screens with real data, and note which bible rules each one follows.

## Shipping

- Ship changes as PRs. Merge only when Edmund says so.
- Never create a GitHub Release without Edmund's OK.
