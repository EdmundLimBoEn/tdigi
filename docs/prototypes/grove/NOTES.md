# Grove

The full-width scope leads. The horizontal strip immediately below its scale puts the radio dial, band presets and receive controls at the same eye level. The waterfall grows from 96 to 282 CSS pixels at 1440×900. Its history still advances at the original rate, so a short capture can leave some of that space unpainted.

The system sans handles labels. Tabular monospace carries the dial, frequency ticks and decodes. A single rule separates adjacent panes. Unconfigured lower modes share a short row when they have no retained messages. Mode names remain visible beside shape cues.

## Color

Soft pear `#bde49b` marks the dial, selection, focus, listening overlay and primary actions. Own calls use lilac with a double rule. New DXCC and grid use ice blue with dashed and dotted rules respectively. Saved custom colors remain under operator control.

| Level | Waterfall and legend |
| --- | --- |
| 0% | `#050c09` |
| 22% | `#0a291c` |
| 45% | `#14623b` |
| 65% | `#36b965` |
| 82% | `#a0ef90` |
| 100% | `#ffffff` |

| Mode | Color | Mark |
| --- | --- | --- |
| FT8 | `#99dfad` | Circle |
| FT4 | `#83cfe8` | Diamond |
| JS8Call | `#c6bafa` | Up triangle |
| Olivia | `#b4d5fa` | Down triangle |
| RTTY | `#9ce1db` | Parallel bars |
| CW | `#d1dfbd` | Square |
| PSK31 | `#a7b6f4` | Ring |

## Scope and parity

Desktop presentation only. The shared settings defaults supply the same highlight values to all consumers. CLI replay and live commands have no graphical scope or tuning strip. No changes to decoding, RF, input handling or CLI output. Gesture targets from the design bible remain separate work, including history across zoom on this base.

## Verification

The feed test pins Grove tokens, permitted color literals, the legend, all 256 palette entries and the solid trace fill and stroke. Native smoke checks independently interpolate RGB values for each max-pooled column, check both selected and deselected band underlines, and verify the receive-only copy. Settings smoke checks the revised CQ, DXCC, grid and own-call foreground values while retaining the custom color checks.

The Rust settings test checks the four default highlight pairs against the desktop stylesheet. The JavaScript test separately pins the exact hex values.

Passed on Linux with two Cargo build jobs, dev debug info disabled and release optimization level 1.

- `cargo build`
- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `RUST_TEST_THREADS=2 cargo test --workspace` (an earlier run hit the continuous worker timeout under load)
- `node --test crates/tdigi-app/tests/*.test.mjs` (28 passed)
- `scripts/smoke-ui.sh --out <temp>` (native Xvfb, regular mode). The first complete run passed the assertions but raced the portal unmount on cleanup. The successful rerun waited for the temporary document mount to close after D-Bus exited.

Inspected the four native 1440×900 PNGs from the first complete run. The replay has 120 drawn rows and the zoom capture has five. The unscaled FT8 crop starts at (0, 551) in replay and measures 460×170. ImageMagick found zero differing pixels.
