# New or changed user-facing strings

FT8/FT4 multi-slice increment. No new UI copy; mode labels appear in the existing Mode column.

| File and line | Text | Purpose |
| --- | --- | --- |
| crates/tdigi-core/src/decoder.rs:63 | `FT4` | Mode label on decoded rows and CLI output. |
| crates/tdigi-core/src/config.rs:265 | expected a receive slice | Reject edits without a primary slice. |
| crates/tdigi-core/src/config.rs:380 | at least one receive slice is required | Reject empty receive plans. |
| crates/tdigi-core/src/config.rs:385 | receive slices require unique nonempty names and jt9 decoder | Reject ambiguous names and unsupported decoder settings. |
| crates/tdigi-core/src/decoder.rs:147 | jt9 requires exactly one complete {mode} audio slot | Reject wrong-length PCM. |
| crates/tdigi-core/src/decoder.rs:410 | unexpected jt9 {mode} candidate: {line} | Reject wrong-mode or malformed decoder output. |
| crates/tdigi-cli/src/main.rs:11 | TDIGI — receive-only FT8/FT4 monitoring | CLI description. |
| crates/tdigi-cli/src/main.rs:196 | warning: FT8/FT4 need the PC clock synchronized to UTC within ~1 s (enable NTP) | Live receive timing reminder. |
| crates/tdigi-cli/src/main.rs:275 | slice: {name} {mode} offset={signed offset} Hz | Report each slice when more than one is configured. |
| crates/tdigi-app/src/main.rs:20 | TDIGI — receive-only FT8/FT4 desktop | Desktop CLI description. |

<<<<<<< HEAD
## CW receive decoder strings

No UI copy is introduced by this decoder PR. The mockup/presets PR owns the
dedicated CW panel.

| Location | Text / format | Purpose |
| --- | --- | --- |
| CLI receive output | `{utc} CW {slice} {dial} {tone} Hz {wpm} WPM {confidence} {text}` | Streaming measured CW record. |
| Configuration validation | receive slices require unique nonempty names and a matching decoder | Reject a mismatched mode/engine or duplicate slice name. |
| Core API | CW requires contiguous 12 kHz audio | Reject invalid sample rate or a capture discontinuity. |
| Core API | invalid CW tone window | Reject search limits outside the USB audio passband. |
| Core API | nonfinite CW audio | Reject invalid samples. |
| Core API | CW audio timeline overflow | Reject an overflowing sample index. |
| Core API | CW is not a jt9 mode | Reject use of the slotted jt9 backend for CW. |
| Core API | CW is not a slotted mode | Reject constructing a UTC slot framer for CW. |
| Core API | CW reception requires the receive-record callback | Reject using the legacy digital-only callback with a CW slice. |
| CLI description | TDIGI — receive-only FT8/FT4/CW monitoring | List the available modes. |
| Desktop CLI description | TDIGI — receive-only FT8/FT4/CW desktop | List the available modes. |
=======
# Mockup 1 — copy for Edmund to review

The contest mockup supplies the layout, mode names, column headings, band
names, and CQ/own-call legend. Existing receive settings, error/counter
messages, and the permanent SWL banner remain unchanged. No example
messages or invented station details are displayed.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/ui/feed.js:61` | Inactive | No configured slice (or session decoder not available). |
| `crates/tdigi-app/ui/feed.js:35` | {mode} Activity | Accessible name of each scrollable mode panel. |
| `crates/tdigi-app/ui/index.html:19` | Band | Accessible name of the band selector. |
| `crates/tdigi-app/ui/index.html:24` | {count} decodes | Receive-only replacement for the mock contest counters. The mockup uses “decodes” in the FT8 and FT4 headers. |
| `crates/tdigi-app/ui/feed.js:62` | engine: {decoder} | Actual configured decoder, rather than the mockup's simulated engine labels. |

## Differences from the mockup

- The SWL banner stays visible; no SWL toggle, TX, Tune, QSO entry,
  logging, duplicate/multiplier/rate counters, or placeholder badge. Empty
  hidden log and counter containers retain the mockup layout tokens for later.
- Source, actual dial/rate/gain, receiver controls, and receiver diagnostics
  replace radio-model presets and fabricated CPU/clock-sync measurements.
- Only configured slices have markers, based on the actual IQ bandwidth.
  No unsupplied wide/zoom, mini waterfalls, band shading, or fake traffic.
- Six panels retain the mockup's mode colors and 3×2 grid; the real records
  use UTC and SGT and display full dates and absolute RF in cell tooltips.
  Unconfigured panels stay empty; no DXCC novelty inference without a log.
- A CQ filter remains from the earlier monitor; the settings dialog retains
  its receive-only source picker and keyboard handling.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/src/controller.rs:418` | Unknown band preset | Invalid preset request. |
| `crates/tdigi-app/src/picker.rs:425` | Band presets require a live source | Refuse retuning a recorded file. |
>>>>>>> origin/ui/mockup-1
