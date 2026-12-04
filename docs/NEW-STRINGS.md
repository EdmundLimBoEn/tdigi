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

# Mockup 1 — copy for Edmund to review

The contest mockup supplies the layout, mode names, column headings, band
names, and CQ/own-call legend. Existing receive settings, error/counter
messages, and the permanent SWL banner remain unchanged. No example
messages or invented station details are displayed.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/ui/feed.js:74` | Inactive | No configured slice (or session decoder not available). |
| `crates/tdigi-app/ui/feed.js:45` | {mode} Activity | Accessible name of each scrollable mode panel. |
| `crates/tdigi-app/ui/index.html:19` | Band | Accessible name of the band selector. |
| `crates/tdigi-app/ui/index.html:24` | {count} decodes | Receive-only replacement for the mock contest counters. The mockup uses “decodes” in the FT8 and FT4 headers. |
| `crates/tdigi-app/ui/feed.js:75` | engine: {decoder} | Actual configured decoder, rather than the mockup's simulated engine labels. |

## Differences from the mockup

- The SWL banner stays visible; no SWL toggle, TX, Tune, QSO entry,
  logging, duplicate/multiplier/rate counters, or placeholder badge. Empty
  hidden log and counter containers retain the mockup layout tokens for later.
- Source, actual dial/rate/gain, receiver controls, and receiver diagnostics
  replace radio-model presets and fabricated CPU/clock-sync measurements.
- Only configured slices have markers, based on the actual IQ bandwidth.
  No unsupplied wide/zoom, mini waterfalls, band shading, or fake traffic.
- Six panels retain the mockup's 3×2 grid and exact palette, including RTTY rose, Olivia amber and own-call highlights. The real records
  use semantic tables with UTC and SGT and display full dates and absolute RF in cell tooltips.
  Unconfigured panels stay empty; no DXCC novelty inference without a log.
- A CQ filter remains from the earlier monitor; the settings dialog retains
  its receive-only source picker and keyboard handling.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/src/controller.rs:418` | Unknown band preset | Invalid preset request. |
| `crates/tdigi-app/src/picker.rs:425` | Band presets require a live source | Refuse retuning a recorded file. |

## Reused mockup strings in a new context, needs Edmund's sign-off

These are **not final wording**. Reuse is not copy approval.

| Exact text | Original / current context | Reason for reuse or omission |
| --- | --- | --- |
| SWL MODE — RX ONLY, TX DISABLED | Mockup 1 (tdigi-1-contest.html:511); app index.html:16 and :50 | The mockup only exposes this banner after toggling SWL. TDIGI currently has no transmit path or toggle, so it is always visible above the receive layout and in Settings. The second mockup span, “no PTT or CAT-TX is ever sent”, is **not shown**; both decisions need Edmund's sign-off. |
| Contest | Mockup 1 titlebar; app index.html:12 | Layout name is now permanent, not a selectable layout. |
| decodes | Mockup FT8/FT4 panel metadata; app index.html:24, feed.js:74, ipc.js:94 | Also used for a real receive count in the toolbar and footer instead of invented QSO/contest counters. |
| CQ; calling; own call | Mockup legend; app index.html:43 | Receive highlighting only; the configured station call is real data, not the mockup's sample call. No DXCC claim. |
| TDG; TDIGI; Total Digital; Settings; FT8; FT4; JS8Call; Olivia; RTTY; CW; UTC; dB; DT; Freq; Message; SGT | Mockup title, mode headers, row headings and time settings; app index.html:12–14, feed.js:30–35, modes.js:1–8, ipc.js:239–240 | Existing branding and labels. SGT is also shown as a second per-row time column. Unsupported modes have no mock records. |
| 40 m; 20 m; 15 m; 10 m | Mockup band row; ipc.js:36 | Actual receive presets, not mock toggles. |

## Complete receive-screen and Settings copy audit (pending Edmund)

In addition to new strings above, this is the current inventory of visible
non-verbatim copy from the prior monitor and the contest rebuild, including the earlier
layouts; the live-fixes rows below identify replacements. Existing
operational labels are kept provisionally; none is considered final. Braces
denote live values, not placeholder text displayed in the app.

| File and line | Exact text / dynamic template | Purpose |
| --- | --- | --- |
| ui/index.html:14; ui/ipc.js:236 | Waiting for backend; Backend · #{sequence} | Startup and observed heartbeat. |
| ui/index.html:18; ui/ipc.js:85–90 | Choose a source in Settings.; File replay; rtl_tcp; SoapySDR; {source} · {label}; · Next: {source} · {frequency} MHz | Active and next receiver, real file/device label. |
| ui/index.html:19; ui/ipc.js:36 | Band; 160 m; 80 m; 60 m; 30 m; 17 m; 12 m | Additional preset labels and accessible band group. |
| ui/index.html:21–22; ipc.js:63 | idle; starting; running; stopping; finished; failed; Start receive; Stop | Backend phase and receive controls. |
| ui/index.html:25 | Show; All; CQ | Existing activity filter. |
| ui/index.html:28–32, :38; feed.js:45 | Shared spectrum; RF spectrum trace; RF waterfall; Activity; {mode} Activity | Accessible names, including keyboard-scroll areas. |
| ui/index.html:36; spectrum.js:100–102, :188–195, :221 | — dBFS; Relative dBFS / FFT bin; Relative dBFS / {Hz} Hz bin · MHz; Waiting for IQ; Waiting for contiguous IQ; {floor} dBFS; {ceiling} dBFS; {count} drawn rows · ≤ 8 Hz | Actual FFT units, adaptive range and history. |
| ui/index.html:41; ipc.js:22–27, :84 | RF center; Sample rate; Gain; —; {frequency} MHz; {rate} S/s; Auto; Driver default; {gain} dB; Auto · {gain} dB | Receiver metadata and unknown values. |
| ui/index.html:46–47; ipc.js:92–94, :106, :225–226 | SGT —; UTC —; IQ; Lost samples; Overflows; Unknown gaps; Slots; Dropped slots; Clipped PCM; No source; — S/s; Center {frequency} MHz; Center —; Dial {frequency} MHz; Dial —; Live · host UTC sync unmeasured; check NTP.; UTC {date/time}; SGT {date/time} | Actual receiver status, clock and counters. |
| ui/ipc.js:97–102 | Device readback shown above. Requested {frequency} MHz center · {rate} S/s · {gain} gain.; File capture metadata; Requested settings · rtl_tcp has no readback.; Requested settings | Differentiate requested settings from readback. |
| ui/feed.js:74–75, :95–99 | {dial} · {count} decodes; {dial} · Inactive; Inactive; engine: {decoder}; —; No CQ messages in retained activity; No decoded messages yet. | State-driven panel details, missing slot metrics and empty states. |
| ui/index.html:50–55 | Receive settings; Close settings; ×; Source; Source type | Existing Settings drawer heading, dismiss and picker. |
| ui/index.html:57–64 | File / receive YAML; rtl_tcp server; Local SDR (SoapySDR); This build has no native SoapySDR support. Use file replay or an rtl_tcp server.; Receive YAML path; /path/to/config.yaml | Source types, unavailable state and path hint. |
| ui/index.html:67–77 | rtl_tcp endpoint; 127.0.0.1:1234; Receiver profile; Normal tuner (Blog V4 / V4L); Direct sampling (Q); External upconverter; Converter offset (Hz); 125000000 | Receiver profile labels and editable initial values. |
| ui/index.html:81–88 | Scan for devices; Device; Scan to find a device; RX channel (from 0); Select source | Native SDR selection. |
| ui/index.html:92–107 | Receiver; RF center (Hz); Slice offset (Hz); USB dial; Sample rate (S/s); Gain mode; Automatic; Manual; Driver default; Manual gain (dB) | Manual receiver settings. |
| ui/index.html:110–113 | Custom jt9 fallback path (optional); Absolute path to jt9; TDIGI checks PATH and standard WSJT-X installation folders before this path.; Apply settings | Existing fallback decoder controls. |
| ui/settings.js:5–7, :84–89 | {minimum}–{maximum} (step {step}); Direct-Q bypasses the tuner, so manual gain is unavailable.; {count} RX channel; {count} RX channels; Rates (S/s) {ranges}; RF (Hz) {ranges}; Manual gain (dB) {range} | Driver-reported capabilities and hints. |
| ui/settings.js:142; :166; :174–176 | Stop receiving to apply changes or scan for devices.; Scanning…; {count} device found.; {count} devices found.; No local devices found. Check the connection and device permissions, then scan again. | Scan progress, result and edit lock. |
| src/controller.rs:307, :435; src/picker.rs:427 | Choose a receive source in Settings; Unknown band preset; Band presets require a live source | Backend validation text shown in error region. |
| ui/index.html:7, :18 | TDIGI — Contest; Source | Window/document title and source tooltip before selection. |
| ui/spectrum.js | {mode} {dial MHz} | Bandmap label (trim trailing zeros, keep at least three fractional digits). |
| ui/settings.js | {label} · {driver} · {serial}; {label} · {driver}; {label} · {serial}; {label} | Device selector options, omitting missing driver/serial details. |
| src/picker.rs | {driver} {serial} · RX {channel} | Selected native RX device label in toolbar, settings and receiver status. For RTL-SDR the driver field is the receiver label below. |
| tdigi-core/src/source/soapy.rs | {model} — {mode}, bias tee {power}; RTL-SDR Blog V4; RTL-SDR Blog V4 Lite; direct sampling; tuner mode; on; off | Scan results and RTL-SDR receiver label; all values reflect the receiver profile. |
| src/controller.rs | Receiver is active, probing or closing; Settings changed. Refresh the source selection.; Window is closing; Receive worker panicked; Applied dial frequency is out of range | Receive command errors displayed in the monitor or settings error region. |
| src/picker.rs | Device selection expired. Scan again.; This build has no native SoapySDR support. Select file or rtl_tcp.; Replay requires a file source; Desktop receive requires bias_tee: false; Device has no sample rate on the supported FT8 DSP grid; Device has no supported whole-Hz RF center | Source selection, scan and receiver configuration errors. |
| src/discovery.rs | jt9 not found: install WSJT-X (https://wsjt.sourceforge.io/wsjtx.html), then add its bin directory to PATH or supply the absolute jt9 path in Settings | Missing decoder startup error. |
| src/controller.rs | {decoder path}: {error} | Runtime session error, prefixed with the actual decoder executable. |
| tdigi-core/src/config.rs | SWL must be true; only the slice offset is adjustable for an IQ file; rtl_tcp requires auto or manual gain; rtl_tcp manual gain must be in whole tenths of a dB; manual gain must be finite; specify only one converter offset unit; converter offset MHz must represent a whole Hz in range; not a regular config file: {path}; source type does not match replay/live command; invalid RF center or dial frequency; invalid Soapy driver/serial selector; invalid or excluded local Soapy driver; desktop receive requires bias_tee: false | Authored config and imported YAML validation diagnostics (in addition to the multi-slice text above). |
| ui/modes.js | SNR; Call; Text | Live-fixes per-mode headings for JS8Call, Olivia, RTTY and CW. |
| ui/ipc.js | {device} · {rate} S/s · Center {grouped Hz} · {gain}; {device} · {rate} S/s · Center {grouped Hz} · {gain} · Requested settings | Compact receiver status and its tooltip; latter indicates unverified retune readback. |
| ui/ipc.js | {source} · {label} · Next: {source} · {grouped Hz} | Source tooltip when requested selection differs from capture; short source/model appears in toolbar. |
| ui/index.html; ui/ipc.js | IQ; UTC {HH:mm}; SGT {HH:mm}; Waiting for backend; Backend · #{sequence} | Collapsible receiver detail, 24-hour clocks, heartbeat accessible label and tooltip. |
| ui/feed.js | {grouped Hz} · {count} decodes; {grouped Hz} · Inactive; No decoded messages yet.; No CQ messages in retained activity | Per-mode activity headers and empty-state copy. |
| src/picker.rs; src/controller.rs | Invalid config path; missing pending receive plan | Saved receiver and retune diagnostics. |
| src/picker.rs | Unknown saved band preset; Invalid saved band center; Missing saved slice layout; Unsupported saved receiver version | Invalid saved receiver layout metadata. |
| tdigi-core/src/session.rs | receiver settings differ from retune request | Failed hardware readback diagnostic. |
| tdigi-core/src/config.rs:323 | the YAML boolean true | YAML SWL field type diagnostic. |
| tdigi-core/src/config.rs | gain must be auto, driver_default or {manual_db: <finite dB>}; SoapySDR is unavailable in this build. Select an IQ file or rtl_tcp. | Imported YAML gain and native-source availability validation. |
| tdigi-core/src/source.rs | unsupported IQ rate {rate_hz}; use a multiple of 50 Hz between 12000 and 3200000; rtl_tcp rate must be in 225001..=300000 or 900001..=3200000 Hz; RF center must be positive | Sample rate and frequency validation. |
| tdigi-core/src/source.rs | converter profile requires a known positive LO; converter offset requires converter profile; IQ inversion requires converter profile; direct-Q bypasses tuner gain; specify auto gain; rtl_tcp endpoint must contain a host and nonzero port; tuner frequency overflow; tuner frequency outside rtl_tcp u32 range | RTL receiver settings validation. |
| tdigi-core/src/slice.rs | USB slice must fit within source Nyquist limits | Reject a slice outside the supported capture bandwidth. |
| tdigi-core/src/source/soapy.rs | selected RTL-SDR is no longer available; scan again; unsupported Soapy driver or invalid serial; no Soapy RX device matches driver {driver:?}, serial {serial:?}; Ambiguous RTL-SDR serial {serial:?}. Dongles need distinct serials; set each one separately with rtl_eeprom -s.; ambiguous Soapy selector for driver {driver:?}, serial {serial:?} | Native device resolution and probing. |
| tdigi-core/src/source/soapy.rs | Soapy device does not advertise requested rate {rate} Hz; Soapy device does not advertise requested frequency {freq_hz} Hz; Soapy device does not support automatic gain; manual gain {db} dB is outside the Soapy device's supported gain range; RX channel {channel} unavailable ({channels} RX channels); RX channel does not advertise CF32 or CS16; no documented CS16 full scale for this receiver | Native receiver capability checks surfaced in Settings. |
| tdigi-core/src/source/soapy.rs | SoapyRTLSDR failed to select tuner mode (direct_samp=0); SoapyRTLSDR failed to disable bias-tee power; Soapy {name}: requested {requested} Hz, driver read back {actual} Hz; select a supported value; Soapy gain mode readback differs from request; Soapy returned nonfinite manual gain | Receiver profile and applied-setting readback errors. |

Raw received messages, station calls, filenames, model/serial/driver identifiers,
actual measured values, numeric frequency ticks, and system or decoder errors
are data, not authored copy. The existing error region forwards the runtime
diagnostic verbatim (ui/ipc.js:17, ui/settings.js:145–149); its diagnostic
wording and all retained backend messages are likewise provisional. There is
no authored placeholder traffic in the actual app or CI screenshots.

## Live receive changes (pending Edmund)

No new static UI wording. Existing “Requested settings” / “rtl_tcp has no readback” and “Inactive” communicate an unverified centre and paused slices.

| Origin | New runtime diagnostic (pending Edmund) |
| --- | --- |
| Core retune | receiver settings differ from retune request |
| Desktop retune | missing pending receive plan |
| Desktop config | Invalid config path |

## Palette decision

Palette follows mockup 1 exactly (Edmund t612u). The permanent SWL banner wording and omission of the second mockup span remain pending Edmund.
