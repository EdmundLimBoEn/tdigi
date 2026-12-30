# Desktop decisions

## Settled for the desktop increment (4 December 2026)

Linux and Windows are required. macOS is desirable, but this increment has no macOS CI requirement. TDIGI runs on the operator's own computer. Edserve is a build and test machine, not a deployed host.

The desktop app uses Tauri 2.13.0 with a static HTML, CSS and JavaScript UI based on the mockups. The executable and native Arch package are named `tdigi-desktop`; the application name is TDIGI. The existing CLI remains `tdigi`. Both use `tdigi-core`, including its strict YAML receive configuration loader.

The app links the Rust core in-process. Passing typed samples, cancellation tokens and structured decodes directly avoids a second executable, an IPC transport for the samples, and sidecar supervision. The independent `jt9` decoder process remains. One worker owns a receive session and can be cancelled on Stop or window close. A faulty native driver could still affect the whole app. In particular, we cannot guarantee bounded shutdown for a native call that does not return.

M0 adds the shell, real backend heartbeat, minimal session controller and packaging. SWL is permanently locked on. M2 adds source selection and native SoapySDR capture. M4 adds the complete activity feed and spectrum. There are no transmit paths, no audio routing for external decoder GUIs, and no remote service in this increment.

### Receivers and antenna

Edmund has an RTL-SDR Blog V4 and a passive antenna. Keep bias power off. Use normal tuner mode on the V4 with a V4-aware librtlsdr, rather than the V3's direct-sampling profile. The driver handles the V4's internal HF frequency translation.

Use SoapySDR and installed hardware-specific modules as the native-device layer, retaining file replay and rtl_tcp. This covers RTL-SDR, Airspy, HackRF, LimeSDR and other supported receivers without adding a separate IQ adapter for each. SDRplay's closed API is operator-optional and off by default. Do not bundle it.

The design's 4 December 2026 package inspection found that Arch Extra's [rtl-sdr 1:2.0.3-1](https://archlinux.org/packages/extra/x86_64/rtl-sdr/), [soapysdr 0.9.0-1](https://archlinux.org/packages/extra/x86_64/soapysdr/) and [soapyrtlsdr 0.3.4-2](https://archlinux.org/packages/extra/x86_64/soapyrtlsdr/) form a compatible stack. The native RTL driver has support for [both the V4 and V4L](https://github.com/osmocom/rtl-sdr/blob/v2.0.3/src/tuner_r82xx.c#L1138-L1145), so the conflicting AUR rtl-sdr-blog package is unnecessary. SoapyRTLSDR 0.3.4 has a [V4-specific HF-range check](https://github.com/pothosware/SoapyRTLSDR/blob/soapy-rtlsdr-0.3.4/Settings.cpp#L400-L499); M2 checks the identified hardware and verifies RF tuning readback. This evidence establishes driver support, not physical reception on Edmund's dongle. See [Arch test guide](ARCH-TEST.md).

### Later decoder GUIs and virtual audio (M3)

M1 and M0 use the existing session-owned jt9 subprocess and pass local 12 kHz PCM WAV slots through a private working directory. M3’s FT8/FT4 increment gives each configured slice its own channelizer, UTC framer, private jt9 directory and decoder worker. FT8 uses 15 s slots (jt9 -8 -p 15); FT4 uses 7.5 s slots (jt9 -5 -p 7, integer CLI period, 90,000 PCM samples). Fractional UTC is retained in records; jt9’s filename timestamp truncates to whole seconds. Replay waits for bounded lossless queues and fails the session on a decoder error rather than claiming a complete replay. Live capture drops the oldest queued slot only on the overloaded slice; drop warnings are best effort when the event channel is full, with exact per-slice counters. A live decoder error or timeout counts as a failed slot for that slice and is reported with its name and mode. The worker retries with a fresh jt9 subprocess on the next queued slot, without cancelling healthy slices. All slices reset DSP and discard partial slots at IQ gaps. This deliberately replaces SPEC-v1's GUI/null-sink/UDP pipeline for now. It removes display, audio-device and wall-clock playback dependencies from deterministic FT8 tests. The receive-only UDP Decode parser and timed audio blocks are seams for later decoder work, not an active network collector. The 20 m and 40 m picker presets use FT8 and FT4 working dials from the [WSJT-X default frequency table](https://github.com/WSJTX/wsjtx/blob/master/models/FrequencyList.cpp): 14.074/14.080 MHz and 7.074/7.0475 MHz respectively.

For the later WS, JS8Call and fldigi GUI path, Linux uses a PipeWire or Pulse-compatible named null sink and its monitor. Edmund chose Faderust Cable (MIT) for Windows. Signed-driver installation, Secure Boot and decoder input routing still need qualification in M3. WASAPI loopback alone does not create a recording endpoint for an unmodified decoder GUI. Closed-source VB-CABLE is not the chosen path.

### Decoder lookup and package profiles

The desktop resolves jt9 from its bundled decoder resources first, then searches PATH, then standard installation locations (including `/usr/local/bin`, `/usr/bin`, the WS registry values and WS/WSJT-X default locations on Windows), then checks an optional absolute custom fallback path. The selected executable is reported. The CLI keeps its original explicit `--jt9` behavior.

During a live band change, the capture worker checks the active jt9 path before tuning. A failure leaves the receiver on the current band. If the running plan has no jt9 path, the worker uses the same search order when the new band needs jt9. Stop cancels either launch probe without changing the band or saving the pending settings.

- Native Arch: system wsjtx supplies jt9. Build the pinned AUR qt5-websockets and wsjtx recipes before the native TDIGI package. The package enables the native SoapySDR adapter and installs the RTL module. The `tdigi-arch-x86_64` workflow artifact includes the package, PKGBUILD and exact source archive.
- Linux Debian package: Ubuntu 24.04 build and installed-package smoke with native SoapySDR, system GTK/WebKitGTK and wsjtx dependencies, no bundled native libraries or decoder. Tauri 2.13 automatically adds a prebuilt GStreamer asset media plugin; M0 does not use it, so the package recipe removes it and rejects any other bundled ELF besides TDIGI before installation and upload. The separate AppImage uses the portable file/rtl_tcp profile.
- macOS Apple Silicon app and DMG: ad hoc signed, Hardened Runtime, private WS decoder (see above). SoapySDR is enabled but not bundled: the app links Homebrew's libSoapySDR weakly, so it opens on a Mac without it and says how to install it. Plugins must come from the same Homebrew prefix as that library (two copies of libSoapySDR would each hold a separate device registry), and Homebrew's plugins are signed by someone else, so the app carries `com.apple.security.cs.disable-library-validation`. Details and checks: [macOS SoapySDR](MACOS-SOAPY.md).
- Windows x64 NSIS: private rebuilt WS 3.2.0 build 260924 jt9.exe and its required DLLs under `decoders/ws/`. File replay and rtl_tcp; Evergreen WebView2 remains a platform prerequisite. The installer does not install the WS GUI.
- Linux AppImage: private rebuilt WS decoder and its library closure under `usr/lib/TDIGI/decoders/ws/`, separate from the bundled GTK/WebKitGTK runtime. The build uses digest-pinned Jammy, exact signed-archive package versions and SHA-256 locks, installing the build dependency closure offline. The lock avoids unavailable Ubuntu snapshot index requests; downloads from either the ordinary signed archive pools or snapshot pool are accepted only at the exact pinned size and digest. The result uses the host glibc/graphics boundary. File replay and rtl_tcp; use Arch/.deb for direct SoapySDR USB.


The M0 desktop Settings can start a file or rtl_tcp receive session from an existing M1 YAML configuration. The command-line startup flag `--replay` accepts file configurations only. The dedicated source picker also accepts a live rtl_tcp endpoint or a scanned native device. The native driver reports applied settings. rtl_tcp settings are unacknowledged requests. Receiver changes take effect on the next Start.

### Build and CI

M1's Ubuntu and Windows core and CLI checks remain headless. Desktop CI builds and tests the Tauri build and launch path separately, including Ubuntu native WebKit smoke, a native Debian package, native Arch makepkg, portable AppImage and Windows NSIS. Rust is pinned to 1.100.1, Tauri to 2.13.0, tauri-build to 2.8.0 and Tauri CLI to 2.13.0. Build commands use the shared Cargo.lock.

CI produces unsigned artifacts, not GitHub Releases. Download the artifact for your platform and check SHA256SUMS before installation. See [Arch test guide](ARCH-TEST.md) for the install and replay steps.

Apply to [SignPath Foundation](https://signpath.org/terms) for free open-source Windows signing before public releases. Establish a verified build and provenance workflow and independent approval. Sign TDIGI's own PE binaries before building the final installer, sign the installer, and verify Authenticode on the distributed files. There is no plan to buy a code-signing certificate. Linux can sign its package and checksum manifest with GPG at release.

### Licence and redistribution

PR #2 owns the change from CC BY-NC 4.0 to GPL-3.0-or-later. Desktop work inherits that change without editing the licence files. It permits linked GPL-compatible libraries and redistributed GPL decoders with their applicable notices and corresponding source. M1 still runs external jt9, ft8sim and rtl_tcp programs independently. Do not redistribute the official WSJT-X sample WAV until permission is established.

**Decision for Edmund:** Rebuild jt9 from WS (formerly WSJT-X Improved) 3.2.0 build 260924 on both platforms rather than ship the stock binaries. The stock executables incorporate a SuperFox table restricted to WSJT-X; that is incompatible with the FOSS-only requirement. The derivative excludes SuperFox and the unused Numerical Recipes `bessi0` routine and substitutes independently written sorting routines for `indexx` and `shell`, whose provenance is unresolved. Preserve FT8 and FT4 file decode. A Jammy file-only decoder build passed the independently generated golden, silence, weak, crowded and FT4 fixtures against the pinned stock decoder, with the same messages and completion counters and tolerances of ±2 dB SNR, ±0.1 s DT and ±4 Hz DF. The modified source pack also rebuilt in a network-disabled Jammy container. The reference binaries are used privately for comparison, never in an installer. Arch and .deb retain system wsjtx, and external WS or WSJT-X installations remain user-provided.

CI source delivery is alongside the matching binary in the same build run, with identical access and retention, not a three-year written offer. A binary distributed outside CI must have equivalent access to the matching source for as long as the binary is offered. Native dependencies are accounted for separately from Cargo crates; the original WS tarball is pinned for build provenance, but the corresponding source bundle must exclude restricted/unused unrelated files.

Each package includes `RUST-NOTICES.html`, generated from the locked desktop dependency graph for that target with cargo-about 0.9.3 and the actual custom-protocol feature. Generation is fail-closed against the GPL-compatible FOSS allowlist; see `packaging/about.toml`. The corresponding TDIGI source archive includes the dependency lockfile and recipes.

### Open questions for Edmund

- The default Tauri Windows build uses [webview2-com-sys 0.39.1](https://docs.rs/crate/webview2-com-sys/0.39.1/source/src/lib.rs), which statically links Microsoft's WebView2LoaderStatic.lib. Skipping runtime download does not remove this linked SDK component. CI uses the default loader. Before public distribution, decide whether to accept it as a platform component or use a source-built shim based on the [MIT webview loader](https://github.com/webview/webview/blob/master/core/include/webview/detail/platform/windows/webview2/loader.hh). The shim would need an ABI audit and a clean Windows launch test.
- Official WSJT-X sample WAV redistribution permission remains unresolved. M1 uses its own ft8sim-generated fixture instead.
- Other radios, TX jurisdiction and on-air call, and logging preferences remain decisions for their original milestones. M0 has no TX paths.

[docs/SPEC.md](SPEC.md) is the current product spec. Where its original recommendations conflict with the settled decisions above, this document records the later decision. [docs/SPEC-v1.md](SPEC-v1.md) is historical.

The Unix SIGCHLD residual documented in PR #1 is accepted for later work. M1 does not add pidfd signalling or a reaping supervisor.

### Product scope and extension points

TDIGI is receive-only in v1, not an exclusively receive-only project.
The planned later contesting station is outlined in [ROADMAP.md](ROADMAP.md).
No transmit paths, TX stubs or CAT writes are implemented in v1.

### CW (streaming Morse reception)

CW uses the existing receive-only USB channelizer and a linked Rust decoder,
not a jt9 process or a virtual audio device. A YAML slice uses `mode: CW`,
`decoder: cw`, and an offset measured from the source's RF centre. The CW
search window is 350–1100 Hz above that slice's USB dial; place the intended
RF activity frequency 700 Hz above the dial. The band-preset table and dedicated panel are included from PR #6.

Each contiguous 12 kHz audio stream is analysed using a Hann-windowed,
20 ms short-time FFT with 5 ms hops and a 512-point zero-padded transform
([RustFFT 6.4.1](https://docs.rs/rustfft/6.4.1/rustfft/), MIT OR Apache-2.0,
already in the lockfile). Peak interpolation estimates the tone; a local
search tracks within ±85 Hz of the running estimate, and reopens the full
search window after two seconds of idle and reacquires timing independently
for the next station while retaining the word boundary. A broadband noise-power estimate,
decaying peak envelope and two-frame deglitcher separate marks and spaces.
No third-party decoder source or runtime dependency is added.

The timing lattice follows [ITU-R M.1677-1](https://www.itu.int/rec/R-REC-M.1677-1-200910-I/en):
one/three-unit marks, one/three/seven-unit spaces. Fit the most recent
32 durations to the lattice by bounded least-squares search over 24–240 ms
per dit (50–5 WPM). Buffer the initial symbols until enough observations or
a long idle gap; do not assume the initial mark is a dit. The alphabet
includes digits, punctuation and common amateur procedural symbols
([ARRL operating aids](https://www.arrl.org/quick-reference-operating-aids)).
Identical on-air patterns are inherently ambiguous: display AR rather than
'+' and BT rather than '='. A single initial mark cannot uniquely identify
speed, and clipped characters or unrecognised patterns are not fabricated
into text. Farnsworth spacing, multiple simultaneous carriers in one CW
window, QRM, fading, real receiver noise and human-keyed CW are not yet
qualified. Confidence is a heuristic from spectral prominence and timing
fit, not a calibrated probability or an extra on-air character.

Each CW slice owns its decoder; it runs immediately on contiguous audio
blocks while FT8/FT4 slots use their existing workers. At a source gap the
CW state (including pending letters) is discarded and the new UTC anchor
used. No fake slots are counted. At EOF only captured, sufficiently
delimited characters are emitted; no synthetic gap or extra capture time is
appended. CW-only reception does not resolve or launch jt9.

The controller publishes each decoded character/prosign or word separator
using the existing bounded record feed. CW records have mode `CW`,
`slotUtc` (character end time, not a UTC slot), `markStartUtc` (first mark),
slice name, dial Hz, rounded
`dfHz`, fractional `toneHz`, `wpm`, `confidence`, `message`, and
provenance; `snrDb` and `dtS` are null, and `lowConfidence` is omitted.
The CW panel assembles those records into UTC, frequency and text lines per
slice. A segment change, a frequency change or a long silence between marks
starts a new line. When KiwiSDR receivers decode the same CW character, each
slice whose copy is suppressed starts a new segment. Otherwise, skipping the
X in CXQ could make the panel show CQ. Confidence remains in
the raw records; the CQ filter only affects message-based modes. The default
slice uses the preset activity frequency minus 700 Hz. Core API: `Session::run_received`
delivers distinct `ReceiveRecord::Digital` and `ReceiveRecord::Cw` variants;
the legacy digital-only callbacks explicitly reject CW configurations.


The session-owned channel is the internal typed event bus. Slot and streaming
decoders publish `SessionEvent::Decode`; the capture pipeline publishes
`SessionEvent::SliceState` on capture, gap and capture end. The controller
subscribes through `Session::run_events`, retaining the latest state per
configured slice name and decoding records in the existing bounded feed.
Capture end is not a guarantee that queued slotted decoding has completed.
Live CW may occupy at most 32 queued events; digital results have separate
allowances of two complete slot batches per slice. Surplus records increment
the per-slice `cwEventsDropped` or `digitalEventsDropped` counter. Pending
state coalesces to the latest phase per slice. Each accepted digital batch
with RF context can also retain one earlier slice or VFO state in its
original position. This keeps a gap from moving behind a late decode when
the subscriber is busy. Gap and overflow counters remain independent.
Neither capture nor decoding waits on live event capacity. Replay is
lossless. The CLI reports drop totals even if capture ends with an error.
The session slice states determine decoder availability.
Slice names are unique within a session; the controller's session ID scopes
that identity. There is no global source or radio singleton.

The separate A2 research prototype used fixed-tone Goertzel detection and
adaptive timing and passed at 20 WPM/700 Hz and 17 WPM/704 Hz through the
USB channelizer. This implementation uses the already-linked FFT to search
and track the tone without a fixed receiver pitch. No prototype or external
decoder code was copied.

The decoder gates character emission on a sustained spectral tone-to-noise
ratio. Three consecutive mark frames must reach 40× the mean out-of-lobe
noise-bin power to open the squelch; once open, 24× refreshes a two-second
hold. This is a tone SNR proxy, not a calibrated RF SNR measurement. The hold
only selects the threshold; at least one independently confirmed mark in the
current character and character confidence of 0.05 are required. The gate
prefers omissions to weak-signal false copy. Timing observations still
contribute to reacquisition, and pending word boundaries are emitted only
immediately before an accepted character. The fixed 384-clip benchmark (manifest SHA-256
`a02a7768359690a551a0f97f371106beddd245d80a159f39639c8479a6342a07`)
retained +10 dB selected-carrier CER of 1.33%, and reduced −5 dB insertions
from 932 (selected) / 929 (auto) to zero, at the cost of 1,195 deletions and
five substitutions per tuning mode. This is a receiver squelch trade-off,
not improved weak-signal recovery. Eight minutes of noise still yielded no
false characters. The PR body contains full paired measurements.

Reproduce the deterministic receiver evidence with
`cargo test --release -p tdigi-core cw::tests -- --nocapture`. The fixture
generator is test-only; it supplies independent Morse patterns, ideal keyed
tones, ±4% uniform timing jitter and seeded Gaussian noise. SNR is mark
power divided by noise power in 500 Hz bandwidth (not whole-IQ bandwidth).

Local release results (i7-10510U, Rust 1.100.1):

- Real 24 kS/s CF32 IQ file → shared multi-slice session → USB → CW:
  exact `CQ TEST 0123456789? <AR> <SK> <BT> <KN>` at all eight speeds
  (8, 12, 15, 20, 25, 30, 35, 40 WPM), clean and +12 dB SNR/500 Hz; offsets
  493–1060 Hz, ±4% jitter. Tests check each event within 35 Hz.
- Clean direct audio: exact at 5–50 WPM across the tested speed grid.
  Shorter direct-audio SNR sweep (`CQ TEST 123`, same seven speeds):
  7/7 exact at +12 and +9 dB, 0/7 at +6, +3, 0 and −3 dB. Lowest
  tested all-speed audio point was +9 dB, not a receiver sensitivity
  guarantee; the IQ test qualifies +12 dB.
- Wrong IQ slice dial (+1500 Hz) and a forced wrong dit length failed
  exact decode; another slice seeing the tone outside the CW window
  emitted no records in the IQ sweep. An initial far-out-of-passband
  noiseless fixture did produce a spurious record in a second slice;
  finite USB rejection in an ideal infinite-SNR fixture is not qualified
  as station isolation. Pure seeded white noise (60 s) emitted zero
  characters in the audio test; no general noise-only false-positive
  bound is claimed.
- Decoder-only CPU per CW slice: standalone 60 s white-noise test measured
  0.07 user + 0.00 system CPU seconds (`/usr/bin/time`, includes fixture
  generation; ~0.12% of one logical core). This excludes USB channelizer
  cost and desktop rendering; busy-host wall time is not a CPU estimate.
- Additional tests cover the complete Latin alphabet, digits, punctuation,
  prosigns, drifting tone, invalid/discontinuous audio and gap-induced
  reset with a fresh UTC anchor and typed slice-state events.

### Region 3 receive presets

The 40 m Region 3 chip ends at 7.200 MHz; 7.250 MHz must not activate it.
The ten HF presets in `tdigi-core/src/bands.rs` are listening defaults, not a
licence or transmission plan. Selecting a band with a live receiver sets a
2.048 MS/s requested rate, RF centre and supported decoder slices; hardware
capability and receiver-profile validation still apply. The complete planned
slice list is available to later decoder integrations; unsupported modes
are not inserted into the active session. File capture metadata cannot be
retuned. The selected-band indicator follows the observed session; changes
after a completed capture apply to the next session.

- FT8/FT4 dials checked against [WS 3.2.0 source wrapper](https://sourceforge.net/projects/wsjt-x-improved/files/WS_v3.2.0/Source%20code/),
  embedded `src/ws.tgz`, `ws/models/FrequencyList.cpp` (lines 68–304).
  Region 3's alternate 80 m FT4 dial is 3.568 MHz; the all-region default is
  3.575 MHz. WS lists provisional FT2 at 3.578 MHz in Region 3, overlapping
  the JS8 dial. There is no WS 160 m FT4 preset. On 60 m the two JT modes
  share 5.357 MHz; on 17 m FT4 and JS8 share 18.104 MHz.
- JS8 dials use the operator-requested [JS8Call User Guide v4.0 frequency table](https://js8call.com/JS8Call-improved/d6/d14/md_docs_2user__guide_2JS8Call__User__Guide.html)
  (Frequency Selection). [FrequencyList.cpp at a455f08](https://github.com/JS8Call-improved/JS8Call-improved/blob/a455f086c3b80aadeb7c66a8e68fb2ae31d52a18/JS8_Main/FrequencyList.cpp#L30-L42)
  agrees except for the more recent 160 m 1.8435 MHz and 60 m 5.353 MHz
  entries. Per the brief we retain 1.842 MHz and omit 60 m JS8.
- CW segments and centres of activity are from [IARU R3 document R3-004,
  rev. 2, November 2024](https://www.iaru-r3.org/wp-content/uploads/2025/01/R3-004-Band-Plans-IARU-Region-3.pdf)
  pp. 5–11 (QRP centres, or QRS centre for 10 m). At 160, 80 and 40 m
  the CW segment extends into the adjacent shared portion containing the QRP centre.
  R3 does not name a 60 m CW centre; [NZART HF Band Usage, July 2021, p. 2](https://www.nzart.org.nz/assets/info/band-plans/HF-Band-Usage-2021-a.pdf)
  documents SOTA CW at 5.353 MHz, within R3's 5.3515–5.354 MHz CW/narrowband segment.
  The CW preset slice's USB dial is 700 Hz below the published activity
  frequency, so that the CW signal falls at 700 Hz in the audio passband.
  On 40 m the 7.030 MHz carrier corresponds to a 7.0293 MHz USB dial
  (+19,300 Hz at the 7.010 MHz receive centre).
  The integrated CW decoder is activated in the default receive plan when the
  actual capture bandwidth covers that offset. JS8Call remains a planned slice.
- 5 MHz is not a Singapore amateur transmit allocation under the brief's
  IMDA restriction (see [IMDA Amateur Radio Handbook, 5th ed., Appendix 1](https://www.imda.gov.sg/-/media/imda/files/regulations-and-licensing/licensing/telecommunication/amateur-station/amateur-handbook.pdf), transcribed in [SPEC.md](SPEC.md)).
  The 60 m preset is strictly receive-only, as is the entire app.
- Centre values are TDIGI receiver choices, not upstream calling frequencies.
  All planned slice offsets must be 5–900 kHz from the centre; unit tests
  also reject changes moving a centre onto a dial or outside the usable span.

### Listening VFO (receive-only in v1)

The desktop session has a separate software VFO and viewport; neither is
a decoder slice. Capture owns source reads and centre tuning. Listen queues
up to 16 shared IQ blocks and zoom queues eight. At 2.048 MS/s the default
SoapyRTLSDR transfer of 262,144 bytes supplies eight 8 ms reads together.
Listen can accept two such transfers while the worker is busy. Monitor
loss resets that branch, never counts as RF loss, and never waits on live
capture. Offline null/WAV tests can drain the same tap deterministically.
File playback paces at the RF sample clock only while listening is enabled.
No TX code is introduced.

Live capture coalesces pending VFO state by receiver and VFO and wakes the subscriber without waiting. Decoder records retain their own queue allowances. Band changes prepare all required decoder backends before capture ends or the receiver tunes.
Completed slotted jobs retain the capture epoch, session and slice identity,
even if processed after a hardware tune. Absolute decoder dials remain
unchanged; retuning recomputes offsets and reacquires full UTC slots. Source
gaps and intentional tuning discards are distinct. For Soapy RTL, teardown,
new stream, readback and sample-count discard qualify the software fence
(physical receiver qualification remains outstanding). Generic Soapy and
stock rtl_tcp retunes have requested-only centre provenance: they can feed
the listener but labelled decoding is paused. File sources cannot change
hardware centre. The pure centre planner retains the most feasible
configured slice passbands.

An accepted Listen Off or zero-volume request survives RF gaps and band
changes. Stale coordinates can silence the current VFO but cannot retune
or enable it. A rejected tune leaves pending silence in effect. After the
last source read, the audio worker checks for Stop, Listen Off and mute
while decoders finish and the speaker drains its queue.

AM, NFM, mono WFM (240 kS/s minimum source IQ), USB, LSB and CW share a
phase-continuous frequency mixer, complex channel filter, anti-aliased
rational rate conversion, demodulator and audio conditioner. WFM supports
50/75 µs de-emphasis. CW adds a positive BFO, independent from the CW text
decoder. CPAL 0.18.2 on the desktop plays receive PCM only, with ALSA
(or a PipeWire ALSA bridge) on Linux, Core Audio on macOS and WASAPI on
Windows. Live playback prefills to the greater of 96 ms and one device
period. Its FIFO holds twice that target so a 64 ms burst fits on either
side of the target with 32 ms to spare. A fractional resampler adjusts by
up to 300 ppm to track the speaker clock. The desktop reports short
callbacks, missing frames, device xruns and full IQ and PCM queues in the
session counters and warning log. Retune discards are excluded.

Replay prefills to the greater of 25 ms and one period. Its FIFO holds
at least 60 ms or two periods, whichever is larger. At replay EOF, the
worker releases prefill and feeds the remaining filter output in order as
the callback frees space. The drain stops on cancellation, device failure
or a 100 ms deadline. Setup uses the negotiated period or measures it
from a silent startup callback. Null/WAV sinks exercise the same DSP
without hardware. On device error decoding continues.

Full scope uses the established 2,048-bin FFT; zoom mixes and anti-aliases
before the FFT, preserving true RF bin coordinates and reset on
viewport/epoch changes. The UI sends independently revisioned VFO and view
commands, renders only current epoch/view frames and retains absolute
slice markers. Physical audio output, actual SDR settling/clock drift,
and sustained real-time CPU/latency are separate hardware qualification
checks, not inferred from simulated test success.
### Spectrum history and intensity

The accelerated file receiver generates one actual 2048-bin FFT per 125 ms
of captured IQ, but the wall-clock IPC gate used to publish only its newest
frame. A 15-second recording decoded in less than a second could therefore
leave only three painted waterfall rows. The fixed -110 to 0 dBFS display
span also left signals and receiver noise relatively close in colour.

File replay now retains up to 256 contiguous sample-time FFT frames and
publishes the unseen rows in bounded batches using the existing 125 ms IPC
gate. A gap clears the history; the real frame order is preserved. The live
source continues publishing at the original gate rate. The UI paints every
received FFT row, estimates the median quantized bin noise floor per row,
and maps a ~40 dB span starting ~2 dB below the median to a mockup 1 classic blue–cyan–yellow palette. The latest row's displayed dBFS limits follow the actual range.
A captured row occupies a CSS-pixel-height line using rounded device pixel
ratio (two pixels on a DPR 2 display), and the actual trace has a mockup 1 mint
gradient area fill. There is no synthetic fill or repeated time history.
At 2.048 MS/s, 2048 bins provide 1 kHz/bin, so narrow mode tones cannot
be resolved individually in the full-band view. The default zoomed
~96 kHz digital-slice FFT is deferred to the listen/zoom PR (#10).

The wide spectrum smoke generates 15 seconds (30,720,000 complex samples)
at 2.048 MS/s and 14.050 MHz RF centre. Independent ft8sim and checked-in
ft4sim audio bursts are translated to the 20 m FT8/FT4 dials and additional
test offsets, with different amplitudes, independent Gaussian IQ noise,
two synthetic CW carriers and a wider amplitude-modulated carrier. It is
offline test data; nothing is transmitted. The actual 1440×900 app screenshot
and comparison use this capture. The canvas oracle requires at least 80
non-background lines, multiple real palette colours, and frequency-selective
brightness at known offsets over neighbouring noise. A flat-spectrum
mutation sends zeroed FFT bins through the production painter to a separate
WebKit canvas and must be rejected; the observed replay screenshot remains
untouched. The separate golden replay still proves the exact
two FT8 and two FT4 messages.
