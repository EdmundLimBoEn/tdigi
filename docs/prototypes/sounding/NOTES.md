# Sounding

Sounding puts the receiver beside the plot, following the left module strip in SDR++. A grouped MHz readout sits above the source and transport controls. The two-column band bank keeps all ten bands visible. Expanding audio settings scrolls within the rail so the plot and decoder panes stay in place. The title bar keeps the receive-only notice and transmit controls visible.

The scope uses a solid translucent trace fill over a near-black floor. Decoder columns give extra space to FT8 and FT4 when the third column has no configured slices or messages. Unused rows shrink to mode headings. At 1280 px and below the grid switches to two columns to keep the numeric fields and messages readable. Labels use system sans, with tabular monospace for the dial, measurements and decodes.

## Color and shape

Ice blue `#96d7ff` marks focus, primary actions and selection. The listening marker has a pale `#c9eeff` triangle and a continuous line. Decoder markers use dashed lines and repeat the shape and name on the pane heading and band map.

| Mode | Color | Shape |
| --- | --- | --- |
| FT8 | `#85d9ff` | Square |
| FT4 | `#70dfcb` | Up triangle |
| JS8Call | `#b4b5ff` | Circle |
| Olivia | `#a5caff` | Diamond |
| RTTY | `#c9b7ef` | Twin bars |
| CW | `#d1e6ee` | Dash |
| PSK31 | `#95e4ac` | Down triangle |

| Waterfall level | Color |
| --- | --- |
| 0% | `#040810` |
| 22% | `#09194b` |
| 45% | `#164dbb` |
| 65% | `#18a3e9` |
| 82% | `#7be8ff` |
| 100% | `#f8feff` |

The dBFS legend uses the same stops. CQ uses `#90e5df` on `#102e36`, own call uses `#e0f4ff` on `#22354f`, and new DXCC and grid use `#c8c2ff` on `#272741`. Double, dashed and dotted message rules distinguish own call, new DXCC and new grid. Saved color overrides remain in effect.

## Scope and parity

This is a desktop visual study based on `0a7e7bf`. The CLI has no plot, drawer, or decode colors to restyle. Shared settings supply the new default highlight colors. Receive plans, decoders, CLI commands and output, and gesture handling are unchanged. The base branch clears history on zoom, which is visible in the zoom capture. Trackpad changes belong to the separate interaction work.

## Verification

The JavaScript palette test pins the Sounding tokens, allowed literals, legend, all 256 RGB entries, strictly rising brightness, trace stroke and solid fill. Native checks independently interpolate expected waterfall pixels and verify the ice-blue selected-band underline, CQ, own-call and award colors. Signal contrast thresholds and gesture checks are unchanged. The desktop, AppImage and Windows banner checks expect the revised SWL wording.

The 260 px rail at 1440×900 leaves an 1180 px plot. WebKit can truncate synthetic wheel coordinates, so both the 60% wheel anchor and 55% tune point land on integer pixels at this size. A 252 px rail failed the unchanged one-bin anchor check.

- `cargo build`, `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed.
- `cargo test --workspace` passed. The Rust settings test compares all four default highlight pairs with the desktop CSS tokens pinned by the JavaScript palette test.
- `node --test crates/tdigi-app/tests/*.test.mjs` passed all 28 tests.
- `scripts/smoke-ui.sh --out <temp>` passed on Linux with Xvfb and the native WebKitGTK app. Checks covered the compact layout, mixed replay, waterfall contrast, zoom, pan, tuning, captured filter drag, band switching and settings. The steady run delivered 7.96 frames per second with zero skipped frames or draws.
- The four full captures are original 1440×900 smoke PNGs. The 460×170 FT8 detail is an unscaled crop at (260, 450) in the replay capture.
