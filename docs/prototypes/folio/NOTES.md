# Folio

Folio puts decoded traffic first. Like a trading terminal, it keeps time, signal reports and messages aligned across wide ledgers. The latest rows start at the top of each mode. Unconfigured modes retain a narrow index entry, and the shared scope stays below the activity area while the ledger scrolls. System sans sets the hierarchy and tabular monospace keeps readings aligned.

## Colour and shape

Lilac `#c6b5ff` marks focus, selected bands, primary actions and the listening overlay. The trace has a flat translucent fill. The legend follows the silver waterfall from `#060606` at 0% through `#202020` at 22%, `#585858` at 45%, `#989898` at 65%, `#d4d4d4` at 82% and `#ffffff` at 100%.

| Mode | Colour | Mark |
| --- | --- | --- |
| FT8 | `#93dacc` | Disc |
| FT4 | `#9abbfa` | Diamond |
| JS8Call | `#cfbdf9` | Triangle |
| Olivia | `#a8d8ed` | Ring |
| RTTY | `#b3c8df` | Twin bars |
| CW | `#bee4cc` | Dash |
| PSK31 | `#b7bafa` | Square |

Mode names remain visible. CQ, own call, new grid and new DXCC use solid, double, dotted and dashed message rules. Shared highlight defaults use cool colours. Existing saved colour choices still take precedence.

## Parity and verification

The CLI has no graphical ledger or waterfall. Shared settings supply the new default highlight colours. Decoder behaviour, CLI commands and output formats are unchanged. Scope input handling follows the base commit, including its existing zoom limitations.

The Node oracle checks the Folio tokens and literal colour list, all 256 silver levels, legend, trace stroke and flat fill. Native smoke checks contiguous full-width panes, the receive-only notice, selected-band pixels, max-pooled FFT pixels and highlight colours. Signal contrast thresholds and pixel tolerances are unchanged.

The Rust settings test checks default foreground and background pairs against the desktop stylesheet. Both native replay sizes must show all four expected FT8 and FT4 messages. The four 1440×900 captures come from the native WebKit smoke run. `decode.png` is the unscaled 460×170 region at (0, 118) in `tdigi-replay.png`.

- Passed `cargo build`, `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings`.
- Passed `RUST_TEST_THREADS=2 cargo test --workspace` with 364 passed and 18 ignored. Two timing-sensitive tests failed under heavy load on the initial run and passed with reduced concurrency.
- Passed `node --test crates/tdigi-app/tests/*.test.mjs` with 28 tests.
- Passed `scripts/smoke-ui.sh --out <temp>`. The captures came from a run that completed all assertions before a temporary document portal mount delayed cleanup. The clean rerun excluded portal activation from its private D-Bus session.
