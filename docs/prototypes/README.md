# TDIGI receiver studies

Open [the comparison](index.html) locally on `proto/look-comparison`. Select any screenshot and use left and right to compare designs or up and down to change views.

All three studies start at main `0a7e7bf`. The folders below contain the same PNGs and notes as their respective prototype branches. Each linked design note lists the exact waterfall stops, mode shapes, highlight colors and test changes.

| Design | Branch and commit | Layout | Accent | Waterfall |
| --- | --- | --- | --- | --- |
| [Current main](main/) | main · 0a7e7bf | Six panes | Mint | Blue through teal and yellow to white |
| [Sounding](sounding/NOTES.md) | proto/look-sounding · bc1dfc2 | Left receiver rail | #96d7ff | Cobalt through cyan to ice white |
| [Folio](folio/NOTES.md) | proto/look-folio · 777a26f | Wide ledgers above a short scope | #c6b5ff | Neutral silver to white |
| [Grove](grove/NOTES.md) | proto/look-grove · ce94ef7 | Tall scope above a horizontal dial | #bde49b | Forest through spring green to white |

| Mode | Sounding | Folio | Grove |
| --- | --- | --- | --- |
| FT8 | #85d9ff | #93dacc | #99dfad |
| FT4 | #70dfcb | #9abbfa | #83cfe8 |
| JS8Call | #b4b5ff | #cfbdf9 | #c6bafa |
| Olivia | #a5caff | #a8d8ed | #b4d5fa |
| RTTY | #c9b7ef | #b3c8df | #9ce1db |
| CW | #d1e6ee | #bee4cc | #d1dfbd |
| PSK31 | #95e4ac | #b7bafa | #a7b6f4 |

## Captures

- tdigi-replay · [main](main/tdigi-replay.png) · [sounding](sounding/tdigi-replay.png) · [folio](folio/tdigi-replay.png) · [grove](grove/tdigi-replay.png)
- listen-full · [main](main/listen-full.png) · [sounding](sounding/listen-full.png) · [folio](folio/listen-full.png) · [grove](grove/listen-full.png)
- listen-zoom · [main](main/listen-zoom.png) · [sounding](sounding/listen-zoom.png) · [folio](folio/listen-zoom.png) · [grove](grove/listen-zoom.png)
- settings-general · [main](main/settings-general.png) · [sounding](sounding/settings-general.png) · [folio](folio/settings-general.png) · [grove](grove/settings-general.png)
- decode · [main](main/decode.png) · [sounding](sounding/decode.png) · [folio](folio/decode.png) · [grove](grove/decode.png)

The four full views per design are 1440×900 native WebKitGTK captures under Xvfb. Each 460×170 detail matches its FT8 replay region pixel for pixel. The smoke fixtures are the same. Timing changes the number of waterfall rows. Main clears history on zoom, and all studies preserve that behavior. No physical trackpad testing was performed.

## Verification

All prototypes passed cargo build, formatting, strict workspace Clippy across all targets, workspace tests, 28 Node tests each and native smoke. Palette, legend, highlight and band-selection expectations were updated to the intended rendering. The CLI output is unchanged. Shared settings provide the new default highlight colors and saved overrides still apply.

Folio and Grove passed workspace tests with two test threads after timing failures under load. Their native reruns resolved temporary portal cleanup issues. Main passed native smoke on a rerun after the initial build and smoke session ended early. Sounding uses a 260 px rail to keep the native wheel test anchor on an integer pixel at the capture size.
