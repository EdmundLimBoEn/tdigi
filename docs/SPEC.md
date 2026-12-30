# TDIGI product spec

> **SPEC.md supersedes [SPEC-v1.md](SPEC-v1.md)** (kept as history). SPEC-v1 was a receive-only slice written when TDIGI was assumed to be a Linux server. This file is the full product, built in milestones. Date: 4 Dec 2026. Times are SGT (UTC+8) unless marked UTC.

TDIGI ("Total Digital", also TDG) is a **desktop app** for amateur radio. It takes one wideband IQ stream (or a narrow IF/audio source), decodes many digital modes from it at once by supervising existing decoders, shows everything in one window with one shared waterfall, logs contacts, and can transmit through the decoders under hard safety rules. Everything runs on the operator's own computer. **edserve is only the T3 build machine and hosts nothing.**

Mockups: `/workspace/tdigi-mockups/` (8 HTML drafts + `NOTES.md`). Default waterfall: one shared. SWL (listen-only) mode exists throughout. Station call in the mockups: K0EDL.

## Contents

1. Build setup
2. Overview and principles
3. Decisions needed from Edmund
4. Architecture
5. Components and stack
6. Inputs
7. Decoders and interfaces
8. Desktop UI (mockup mapping)
9. Logging integrations
10. Transmit and safety
11. Remote browser client
12. Config
13. Milestones M0 to M13, with acceptance tests
14. Risks
15. Unverified items
16. Sources

---

## 1. Build setup

Run in **T3 Code on edserve**. Orchestrator: **Opus 5.5 medium through Cursor**. Work is done by **Codex 6.2 Astra** and **Codex 6.2 Sol** subagents, which can spin up their own subagents. (As Edmund asked, 4 Dec 2026.)

Notes for the orchestrator:
- edserve builds and runs CI-style tests only. It never hosts TDIGI. Mac and Windows builds need their own build runners (see M0); Edmund works on a Mac.
- One milestone per branch. A milestone is done only when its acceptance tests pass and are scripted (re-runnable without a person).
- Any step that would transmit RF is blocked until M12 and needs Edmund present (section 10).
- Never put a password or key in chat or in the repo. Online-service credentials go in the OS keychain (section 9).

## 2. Overview and principles

**What it is.** One desktop window that listens to a whole band section, decodes FT8, FT4, JS8, CW, RTTY, PSK and more at once, logs what you work or hear, and (later milestones) can key a transceiver through the decoders.

**What it is not.** It does not implement new weak-signal decoders. It supervises WSJT-X Improved (now "WS"), fldigi and JS8Call as local processes and reads their output over their published interfaces. Writing its own decoders is a possible far-future step, not in this spec.

**Principles**
1. **Receive first.** The RX core (M1 to M5) is testable with no transmitter. Transmit is compiled out (`tx` feature off) until M11.
2. **SWL is a real mode.** SDR and network sources are RX-only and force SWL on. SWL cannot be turned off from the UI while the source cannot transmit.
3. **One enforcement point for TX.** All decoder rig control goes through a TDIGI-hosted rig gateway (section 10), so safety does not depend on each decoder behaving.
4. **Free and open source first.** Closed or paid parts are listed in section 3 and flagged `[closed]`/`[paid]` where used.
5. **One UI codebase.** The desktop UI and the remote browser client are the same web UI.

**Platforms (open decision, section 3).** Recommendation: macOS (Apple Silicon) and Windows 11 first-class, Linux supported.

## 3. Decisions needed from Edmund

Short list. Each has a recommendation so work can start; none of 1 and 2 blocks M0 if you say "go with the recommendation".

| # | Decision | Recommendation | Blocks |
|---|---|---|---|
| 1 | **Platforms.** macOS (Apple Silicon, maybe Intel), Windows 11, Linux. | macOS + Windows first-class (you work on a Mac; the IC-7760 IQ path is Windows-official). Linux best-effort (the dev build on edserve runs here). | M0 |
| 2 | **UI framework.** Tauri 2 vs Qt 6 vs Electron (section 5). | **Tauri 2** with a Rust core sidecar; reuse the HTML mockups. Fall back to Electron if the M0 waterfall spike fails on a system webview. | M0 |
| 3 | **Where is the transmitter, and under which licence?** The TX guard follows the rules where the transmitter sits. A US licence (FCC Part 97 privileges) does not itself cover a station in Singapore: 47 CFR 97.301 limits those bands to stations "outside any area where the amateur service is regulated by any authority other than the FCC". In Singapore the rules are IMDA's. Also: what on-air call do you use (for example `9V1/K0EDL` under an IMDA temporary licence)? Do you transmit from Singapore, or from a station in the US? | Tell me the answer. Until then the TX guard ships with no TX band profile enabled. | M11, M12 |
| 4 | **Closed/paid pieces you are willing to use.** FTDI D3XX library `[closed]` (IC-7760 IQ), SDRplay API `[closed]` (optional plugin), VB-Cable `[paid/donationware]` (Windows/Mac audio routing), QRZ Logbook API (subscription, section 9). | Allow D3XX and VB-Cable. SDRplay stays an optional plugin, off by default. | M3, M7, M9 |
| 5 | **TDIGI's own licence.** | GPL-3.0-or-later (compatible with the GPL decoders it launches and with Hamlib). Decoders are launched as separate programs, not bundled, in v1. | M0 |
| 6 | **IC-7760 on a Mac.** Official support is Windows only. Is a Windows PC available for the 7760, or do you want the FOSS libusb spike to try to get it working on macOS? | Windows first (M7a), FOSS spike in parallel (M7b). Do not promise 7760-on-Mac until the spike passes. | M7 |
| 7 | **Test hardware you actually have.** RTL-SDR (which version?), Airspy, HackRF, IC-7760, G90, IC-7300? | Acceptance tests use recorded IQ and an rtl_tcp replay server so nothing is blocked if hardware is missing. | M2, M7, M8 |
| 8 | **Contest logging role.** Does TDIGI log contests itself, or feed N1MM Logger+ (a Windows program) over UDP, or both? | Both: built-in simple contest logger plus N1MM-format UDP output. | M10 |

## 4. Architecture

```mermaid
flowchart LR
  subgraph IN[IQ and narrow sources]
    R7760[IC-7760 USB3 IQ]
    G90[G90 IQ via stereo sound card]
    SOAPY[SoapySDR: RTL-SDR / Airspy / HackRF / SDRplay optional]
    RTLTCP[rtl_tcp network IQ]
    FILE[IQ file replay]
    IF7300[IC-7300 12 kHz IF via sound card]
  end
  subgraph APP[TDIGI desktop app]
    subgraph CORE[Rust core sidecar]
      SRC[Source drivers]
      DSP[Channelizer, USB demod, FFT]
      AR[Audio router: per-OS virtual audio or WAV slots]
      SUP[Decoder supervisor]
      BUS[Event bus: decodes, spectrum, status]
      LOG[Logbook, QTH rules, contest, dupes]
      GATE[Rig gateway and TX guard]
      WEB[Optional web server, off by default]
    end
    UI[Desktop UI in webview]
  end
  subgraph DEC[Local decoder processes]
    WS[WS / WSJT-X Improved x N]
    FL[fldigi]
    JS[JS8Call]
  end
  subgraph EXT[Outside services]
    LOTW[LoTW via TQSL]
    QRZ[QRZ Logbook API]
    EQSL[eQSL ImportADIF]
    N1MM[N1MM Logger+ UDP]
  end
  RIG[Transceiver CAT: Hamlib / CI-V]
  IN --> SRC --> DSP
  DSP --> AR --> WS
  AR --> FL
  AR --> JS
  WS -->|UDP| SUP
  FL -->|XML-RPC| SUP
  JS -->|JSON API| SUP
  SUP --> BUS
  DSP -->|spectrum| BUS
  BUS --> UI
  BUS --> LOG
  LOG --> LOTW
  LOG --> QRZ
  LOG --> EQSL
  LOG <--> N1MM
  WS -->|rigctl NET| GATE
  FL -->|rigctl NET| GATE
  JS -->|rigctl NET| GATE
  GATE -->|only if all guards pass| RIG
  BUS --> WEB
  WEB -.->|Tailscale| BROWSER[Browser client]
```

**Process model.** The desktop shell (webview UI) launches one **core sidecar** process. The core owns sources, DSP, the event bus, the logbook, the rig gateway and the optional web server. Decoders are separate processes the core starts, monitors and restarts. The UI talks to the core over a local WebSocket (loopback). The remote client talks to the same API through the optional web server.

**Data flow.** Source IQ goes into a **channelizer**: for each configured slice, mix to baseband, filter, decimate, USB-demodulate to 48 kHz mono 16-bit audio (WSJT-X wants a 48 kHz 16-bit audio device, per its guide). Audio goes to that slice's decoder instance. Decodes come back as events. A single wide FFT feeds the shared waterfall; each slice can also get a zoomed FFT.

**Timing.** FT8-family decoders work on UTC time slots. JS8Call's guide warns that a clock more than 2 seconds off UTC can stop messages decoding. The app shows clock offset (NTP check) and the pipeline latency, and records it as a known DT bias.

**Trust boundaries.** (1) Decoders are untrusted for TX: they can only reach the radio through the gateway. (2) The remote client is untrusted: read-only API unless TX is explicitly enabled locally. (3) Credential storage follows section 9.7.

## 5. Components and stack

### 5.1 UI framework and platforms (open decision 1 and 2)

| | **Tauri 2** | **Qt 6** | **Electron** |
|---|---|---|---|
| UI tech | Web (HTML/JS) in the OS webview: WKWebView on macOS, WebView2 on Windows, WebKitGTK on Linux | C++/QML or Widgets | Web (HTML/JS) in bundled Chromium |
| Reuses the mockups | **Yes** | No (rewrite all 8 drafts) | Yes |
| Same UI for remote browser client | **Yes** | No (second UI needed) | Yes |
| Sidecar / helper processes | Documented: `externalBin` sidecar, per-target-triple binaries | Normal QProcess | Node child_process |
| Size | Small (no bundled browser engine) | Medium | Typically over 100 MB (Chromium bundled) |
| Rendering consistency | Three different webview engines: the waterfall canvas must be tested on each | One engine, native | One engine everywhere |
| Licence | Open source | Qt Community under LGPLv3 needs dynamic linking and relink/notice obligations, GPL-only modules avoided; commercial licence otherwise | Open source |
| Risk | Webview differences (esp. WebKitGTK) | Most work; UI skills not shared with the web client | Heavy; security hygiene needed (context isolation, no Node in remote content) |

**Recommendation: Tauri 2 + Rust core sidecar.** One web UI serves the desktop window and the remote client, the mockups are reused, and the core stays native. **M0 includes a waterfall spike** (canvas/WebGL at 25 fps on WKWebView and WebView2). If it fails, switch the shell to Electron; the UI code does not change.

**Platform notes**
- WSJT-X ships installers for Windows (10+), macOS 13+ (Intel and Apple silicon) and Linux (AppImage); JS8Call ships Linux, Windows and Mac builds; so decoders exist on all three targets (their official guides).
- Windows is mandatory for the IC-7760 unless the FOSS spike (section 6.1) passes.

### 5.2 Core language and DSP

| Layer | Choice | Why |
|---|---|---|
| Core language | **Rust** | One native language for DSP, USB, process supervision and the web server; ships as a sidecar. |
| Device access | [SoapySDR](https://github.com/pothosware/SoapySDR/wiki) via the `soapysdr` Rust crate (BSL-1.0 or Apache-2.0) | Vendor-neutral; module per device (SoapyRTLSDR, SoapyAirspy, SoapyHackRF; SoapySDRPlay3 `[closed]` API). Packages exist: Homebrew formulae on macOS, PothosSDR installer on Windows. |
| DSP | In-house channelizer on `rustfft` (MIT or Apache-2.0): mix, polyphase low-pass/decimate, USB demod, FFT | Small, self-contained, no Python or GNU Radio to ship on three OSes. |
| Prototype/fixtures | GNU Radio and `csdr` kept as lab tools for generating fixtures and cross-checking the Rust channelizer; **not shipped** | Engineering judgement: bundling GNU Radio and Python on Mac and Windows is heavy. Re-evaluate only if the Rust channelizer misses its accuracy tests. |
| Sound-card sources | `cpal` (Apache-2.0) | G90 and IC-7300 inputs. |
| USB | `rusb`/libusb for the FOSS 7760 spike; FTDI D3XX library `[closed]` for the supported path | Section 6.1. |
| Rig control | **Hamlib** `rigctld` (child process) behind TDIGI's own gateway | Section 10. |
| Web server | Rust HTTP+WebSocket, loopback by default | Section 11. |
| Storage | SQLite for the logbook plus ADIF import/export | Easy dupe queries; ADIF is the interchange. |

## 6. Inputs

One **input source picker** in Settings (as in the mockups). Choosing an RX-only source turns SWL on and locks it, with the note "RX-only source: pair with a transceiver to transmit". Status bar shows e.g. `SRC: RTL-SDR - 2.048 MS/s - SWL`.

| Source | Interface | RX/TX | Platforms | Notes |
|---|---|---|---|---|
| **Icom IC-7760** | USB 3.0 IQ from the RF-deck USB port, 1.92 MHz sample rate, 16-bit, 1.66 MHz bandwidth, Main or Sub selectable | RX IQ; TX via the radio's other USB port (CI-V + audio codec) | **Windows supported by Icom**; macOS/Linux unverified (6.1) | First-class. Section 6.1. |
| **Xiegu G90** | Rear I/Q port, a 3.5 mm 3-wire jack, sampled by a stereo sound card (48 or 96 kHz) | RX IQ; TX via ACC audio/CAT | All | Pinout, level and bandwidth are **unverified** (6.2). |
| **SoapySDR devices** | RTL-SDR, Airspy, HackRF via `driver=rtlsdr/airspy/hackrf` | RX only | All (packaging per OS) | SDRplay: optional non-FOSS plugin (6.3). |
| **rtl_tcp** | osmocom TCP IQ server, default port 1234, 8-bit IQ; 12-byte `RTL0` header then 5-byte commands | RX only | All | Reach it over Tailscale. Also used by the test replay server. |
| **IQ file replay** | cf32 or s16 interleaved, with sample rate and centre frequency | RX only | All | Test and demo source. |
| **IC-7300 IF** | 12 kHz IF on ACC/USB (`ACC/USB Output Select = IF`), via sound card | RX narrow | All | No IQ on the IC-7300. A narrow source only (6.4). |

### 6.1 IC-7760 (first-class)

**Facts from Icom's own documents**
- IQ comes from the **[USB] port on the RF deck's rear panel** (USB 3.0 cable). Spec: 1.92 MHz sampling, 16-bit, 1.66 MHz bandwidth, Main or Sub band ([IQ Output Reference Guide](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_I_Q_Supp_0.pdf)).
- Access is through FTDI's **D3XX** driver. Device description `IC-7760 SuperSpeed-FIFO Bridge`. Endpoints: IQ data IN `0x84`; control IN `0x82`; control OUT `0x02`, all bulk. Data is 16-bit little-endian I then Q.
- Icom's supported package is the **USB I/Q Package for HDSDR v1.00** (FTDI driver + `ExtIO_IC7760.dll`), **Windows 10/11 only** ([Icom download](https://www.icomjapan.com/support/firmware_driver/4190/), [setup guide](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_ExtIO_Inst_0.pdf)). Icom gives no support for other software.
- The radio's normal USB port (CI-V serial + USB audio codec) is separate from the IQ port (from Icom's setup articles, search-summarised, **verify against the Advanced Manual**).

**Supported path (M7a, Windows):** install Icom's package (it installs the D3XX driver), then TDIGI calls FTDI's D3XX library `[closed]` directly with the documented endpoints. This is better than loading `ExtIO_IC7760.dll`, which is built for HDSDR. TDIGI reads the IQ pipe; the centre frequency comes from CAT (CI-V via Hamlib, where the IC-7760 backend is **Alpha**) or from the control endpoint (command set to be read from the IQ guide in M7).

**FOSS path (M7b spike, any OS):** the "SuperSpeed-FIFO Bridge" is an FTDI SuperSpeed FIFO chip. Two routes: (1) FTDI's D3XX library, which FTDI publishes for Windows and Linux (D3XX 1.1.8, 2026-07-21) and, per a search summary I could not confirm on FTDI's page, macOS x64 and ARM; (2) raw libusb against the documented endpoints, with no vendor library. **No open-source IC-7760 driver was found.** Route 2 is unproven: the FT60x may need a vendor-specific setup sequence. The spike's pass criterion: 30 minutes of continuous IQ at 1.92 MS/s with no dropped buffers on macOS Apple Silicon. Until it passes, the spec promises Windows only.

### 6.2 Xiegu G90
Official manual (Radioddity v5, June 2025): item 16 is the **I/Q signal output port**, "a 3.5mm connector (3 wires) used for IQ signal output". The manual excerpt does not give pinout, level, or sample rate. Third-party notes say baseband IQ about 50-100 mV p-p, with 48 kHz giving about +-24 kHz and 96 kHz about +-48 kHz. **Treat all of that as unverified** until measured in M8 with a stereo sound card and a scope or the app's own level meter.

### 6.3 SoapySDR devices
RTL-SDR, Airspy and HackRF have official `pothosware` Soapy modules; SDRplay has SoapySDRPlay3 but needs SDRplay's own API, which is **proprietary, free, and not redistributable** (users install it themselves). TDIGI's SDRplay support is an **optional plugin, off by default, flagged for Edmund**. SDRplay macOS support is reported for the current API (secondary source).

HF reception with a V3-class RTL-SDR needs direct sampling or an upconverter; the plain tuner range starts around 24 MHz (typical R820T2 spec, **not verified here**). The Blog V4 and V4L are exceptions: a V4-aware librtlsdr handles their built-in HF upconverter in normal tuner mode. Edmund's V4 with Arch Extra's rtl-sdr 1:2.0.3-1 driver is the target for the 20 m (14.074 MHz) test. The native Arch build uses the Soapy RTL module. See the [Arch test guide](ARCH-TEST.md) for the supported driver evidence and qualification steps.

### 6.4 IC-7300 12 kHz IF
Icom's full manual: `MENU > SET > Connectors > ACC/USB Output Select` offers **AF** or **IF** ("A 12 kHz IF signal is output"); ACC pin 12 carries it; the manual says it is meant for Digital Radio Mondiale listening, and has **no IQ output**. TDIGI treats it as a narrow, real-valued source of about one passband (a few kHz): one or two slices, not a wide waterfall. Source picker entry: "IC-7300 (12 kHz IF)".

## 7. Decoders and interfaces

TDIGI supervises installed decoders. It does not bundle them in v1 (setup wizard finds or links them).

| Program | Modes | Interface TDIGI reads | Multi-instance |
|---|---|---|---|
| **WS** (WSJT-X Improved), also upstream WSJT-X | FT8, FT4, FT2*, JT4, JT9, JT65, Q65, FST4, MSK144, WSPR, FST4W, Echo (WS adds FT2; upstream list: FST4, FT4, FT8, JT4, JT9, JT65, Q65, MSK144, JTTY, WSPR, FST4W, Echo) | **UDP** (QDataStream, schema 2/3). Decode = type 2 (new flag, time, SNR, DT, DF, mode, message, low-confidence, off-air). WSPR decode = type 10. QSO-logged messages come from the same header. | `--rig-name=NAME` per instance: separate settings, lock and data dir |
| **fldigi** | CW, RTTY, PSK31 and other PSK, Olivia, MFSK, DominoEX, THOR, Contestia, Hell, MT-63, THROB, WEFAX | **XML-RPC** over HTTP, default `127.0.0.1:7362`: `rx.get_data` (RX bytes since last query), `text.get_rx`, `main.get_frequency`, `modem.get_name`, `main.rx_only` | Separate `--xmlrpc-server-port` per instance |
| **JS8Call** | JS8 (Slow, Normal, Fast, JS8 40) | **JSON over UDP and TCP**, default `localhost:2242`: asynchronous `RX.ACTIVITY` (fragments) and `RX.DIRECTED` (call, snr, dial, offset, text, utc) | One instance per profile (to be checked in M3) |

\* FT2 appears in the WS home page mode list but not in upstream WSJT-X's list; verify before offering it as a preset.

**Interface guard rails (RX)**
- WSJT-X: listen only. Leave "Accept UDP requests" off in SWL/RX-only use. The official TX Inhibit feature (WSJT-X 3.2, DTR/RTS PTT only) needs it on, so it is a second layer only when TX is enabled.
- fldigi: start with `--xmlrpc-deny 'main\.(tx|tune|run_macro)'` (the pattern the manual gives) in RX/SWL; TX build uses a narrower deny list.
- JS8Call: never call `TX.*`, `RIG.SET_TUNE`; the core filters the outgoing API.

**Unified decode event** (core to UI/log/web):
`{ts_utc, slice, mode, decoder, dial_hz, audio_hz, rf_hz, snr_db, dt_s, text, call, grid, low_confidence, source:live|replay, raw}`. Spectrum and status events share the bus.

### 7.1 Audio routing (the key risk)
Each slice's USB-demodulated audio must reach the right decoder instance, normally as a "microphone" device. Per OS:

| OS | Tool | Verified | Not verified / cost |
|---|---|---|---|
| **Linux** | PipeWire or PulseAudio `module-null-sink` per slice; decoder input = the sink's **monitor** ([PipeWire docs](https://docs.pipewire.org/page_pulse_module_null_sink.html)) | Yes (official docs) | Programmatic create/cleanup via `pactl load-module` |
| **macOS** | **BlackHole** (2ch and 16ch versions, all standard sample rates, macOS 10.10+; source GPL-3.0, separate licence if shipped inside non-GPL app) | Page and licence read | How many independent BlackHole devices can coexist for N slices; how WSJT-X maps channels on the 16ch device; mic-permission prompts; latency. **Alternative:** VB-Cable for Mac (donationware). |
| **Windows** | **VB-Cable** (donationware; base cable plus A+B and C+D packs = up to 5 cables; install as administrator, reboot) | Vendor page read | Donation price, driver signing, multi-instance behaviour |

A real practice guide (secondary, not official) uses BlackHole 2ch as WSJT-X input and 16ch as output on macOS.

**Path B: no virtual audio for RX (spike in M1/M3).** FT8/FT4 decoding by the `jt9` command-line decoder from slot-cut WAV files (`jt9 -8 file.wav`; secondary sources say 12 kHz 16-bit mono, named `YYMMDD_HHMMSS.wav`). That would remove virtual cables for those modes. fldigi and JS8Call have no equivalent known CLI, so Path B only covers part of the matrix. **`jt9` usage is unverified against official docs; confirm with `jt9 --help` in M1.**

**Per-instance configuration.** WSJT-X and JS8Call keep audio device and UDP port in their own settings files. Writing those files programmatically is fragile (key names unverified). Plan: a first-run **setup wizard** per decoder instance, then verify with the interface (UDP heartbeat, XML-RPC `fldigi.version`, JS8Call `PING`). A template-settings approach is tried in M3.

**TX audio** goes from the decoder to a **real** device (radio USB codec or sound card), not through the virtual RX cable.

### 7.2 Virtual rig per slice
Each decoder instance is pointed at a TDIGI-hosted "Hamlib NET rigctl" rig (WSJT-X and fldigi both offer it; WSJT-X shows a Network Server field; JS8Call support is **unverified**). In RX/SWL it simply reports the slice's dial frequency and mode, so decoders log the right frequency, and it **rejects PTT**. When TX is enabled it forwards to the real rig after the guard (section 10). This also stops decoders fighting over one serial port.

## 8. Desktop UI (mockup mapping)

| Mockup | Role in the product |
|---|---|
| `tdigi-1-contest` | Contest layout: band map, shared waterfall, 3x2 mode panes, QSO strip, dupe/mult counters |
| `tdigi-2-monitor` | Monitor layout: tall waterfall, unified activity feed with filters |
| `tdigi-3-split` | Split layout: waterfall left, tabbed mode panes right; FT8 tab in WSJT-X Improved style |
| `tdigi-4-sdr-console` | Dark instrument layout: large waterfall, docked decoder panels (docks are tight at six columns: fix in M4) |
| `tdigi-5-cards` | Light-density card layout |
| `tdigi-6-daylight` | High-contrast daylight theme |
| `tdigi-7-remote-client` | Remote client (viewer/operator, phone width) |
| `tdigi-8-logging` | Dedicated logging view |

The product ships **one** UI with switchable layouts (contest, monitor, split, console, cards) and themes (dark, light, daylight), matching the mockups' Settings. Must-haves:
- **Waterfall modes**: one shared waterfall (default); one per mode; wide waterfall + zoomed digital slice (for 1.66 MHz IQ from the 7760).
- **Unified activity feed**: SGT, UTC, mode, frequency, SNR, call, grid, message; filter chips; click a row to tune/zoom the slice.
- **Settings drawer**: input source, waterfall mode, theme, decode engines on/off per mode, SWL, time display (UTC and SGT / UTC / SGT), web server, logging, contest, QTH rules, TX guard, decoder paths.
- **Status bar**: source, sample rate, clock offset, SWL, TX state, web-server state.
- **SWL banner**: "SWL MODE - RX ONLY, TX DISABLED"; no tune/TX controls enabled.

## 9. Logging integrations

### 9.1 Local logbook and ADIF
- Storage: SQLite; interchange: **ADIF 3.1.8** (current, updated 12 Oct 2026; [adif.org](https://www.adif.org/318/ADIF_318.htm)). `.adi` always, `.adx` optional.
- Fields used (verified present in 3.1.8): `STATION_CALLSIGN`, `OPERATOR`, `MY_GRIDSQUARE`, `MY_STATE`, `MY_CNTY`, `SUBMODE`, `CONTEST_ID`, `LOTW_QSL_SENT`, `EQSL_QSL_SENT`, `QRZCOM_QSO_UPLOAD_STATUS`, `SWL`, and `APP_TDIGI_*` for private fields.
- **Heard-station / SWL records** use the ADIF `SWL` boolean ("QSO information pertains to an SWL report"). Local ADIF for heard stations is always on. LoTW and QRZ contact uploads are disabled in SWL mode (as in the mockups).
- Import and dedupe from WSJT-X (`QSO Logged` and `Logged ADIF` UDP messages; message numbers to be taken from `NetworkMessage.hpp`) and from fldigi/JS8Call logs.

### 9.2 QTH rules (matches Edmund's habit)
Default logged QTH: **Oregon, state OR, grid CN85**. Rules are an ordered list; first match wins:

```yaml
qth_default: { state: OR, grid: CN85, tqsl_location: "K0EDL OR CN85", eqsl_nickname: "<oregon nickname>" }
qth_rules:
  - name: "HHH net (NY)"
    match: { freq_khz: [7188.0, 7192.0], tag: "HHH" }   # 7.190 MHz; width and tag are config
    qth: { state: NY, grid: FN30, tqsl_location: "K0EDL NY FN30", eqsl_nickname: "<NY nickname>" }
```
Match fields: frequency range, mode, net tag, time window, contacted-call pattern. A per-contact manual override is always available in the log table (the mockup shows an example row). 7.188 and the 3905 net stay on the default Oregon QTH (from `NOTES.md`); only 7.190 HHH is New York FN30.

Each service needs the QTH carried differently, so the rule outputs a bundle:
- **ADIF**: `MY_GRIDSQUARE`, `MY_STATE`.
- **LoTW**: the TQSL **Station Location** chosen with `-l` (one Station Location per QTH, created once in TQSL). Third-party notes say LoTW ignores the ADIF locator and uses the Station Location; so TDIGI splits uploads by location.
- **eQSL**: separate accounts for separate QTHs are selected per record with `APP_EQSL_QTH_NICKNAME` (eQSL's recommended method).
- **QRZ**: a QRZ logbook serves one callsign; QTH comes from the ADIF fields. Whether QRZ needs separate logbooks per QTH: **open**.

### 9.3 LoTW (via TQSL)
- Official command line ([TQSL CLI help](https://lotw.arrl.org/lotw-help/cmdline/?lang=en)): `tqsl -d -u -a compliant -x -l "<Station Location>" file.adi` signs and uploads. `-l` selects the Station Location, `-u` uploads, `-x`/`-q` batch mode. Final line of stderr: `Final Status: ... (Code)`; code 0 = success, 8/9 = duplicates, 11 = LoTW unreachable.
- TQSL is free, for Windows, macOS (Apple silicon) and Linux ([ARRL](https://www.arrl.org/tqsl-download)); not bundled. It needs a **Callsign Certificate** (for US calls, a postcard code mailed to the FCC address).
- Certificate password: never on a command line in logs; TQSL's `-p` exists but TDIGI prefers the certificate with no password stored in the OS keychain or the TQSL prompt.

### 9.4 QRZ Logbook API
- `POST https://logbook.qrz.com/api`, form fields `KEY`, `ACTION` (`INSERT`, `STATUS`, `DELETE`, ...), `ADIF`, `OPTION=REPLACE`. Response `RESULT=OK|FAIL|AUTH|REPLACE`, `LOGID`, `COUNT`, `REASON` ([QRZ docs](https://docs.qrz.com/development/logbook-api/)).
- **The INSERT and STATUS docs say "subscription required"** (Decision 4: Edmund's account status). Without it, TDIGI falls back to exporting ADIF for manual import.
- The access key gives full read/write access to the logbook. See section 9.7 for storage.

### 9.5 eQSL
- `POST https://www.eQSL.cc/qslcard/ImportADIF.cfm` (HTTPS, because the password is sent in the clear otherwise), fields `Filename`, `ADIFData`, `EQSL_USER`, `EQSL_PSWD`. Success: `Result: x out of y records added`. Several fatal error strings are documented (spec revised 1 Mar 2026; [ImportADIF.txt](https://www.eqsl.cc/QSLCard/ImportADIF.txt)).
- Per-QTH accounts: `APP_EQSL_QTH_NICKNAME` per record. Attached accounts share the callsign and password.
- SWL/heard-station eQSL reports are optional (mockup toggle). Scope to be checked against eQSL's SWL rules before enabling.

### 9.6 Contest hooks and dupe checking
- **N1MM Logger+ UDP** ([N1MM docs](https://n1mmwp.hamdocs.com/appendices/external-udp-broadcasts/)): N1MM sends XML on UDP, default port **12060**: `<contactinfo>` (also Replace and Delete variants), `<lookupinfo>`, `<RadioInfo>` every 10 seconds, `AppInfo`, score and spot packets. Open both ways: **TDIGI emits `contactinfo` (and `RadioInfo`) in the N1MM format** to 127.0.0.1:12060 so other tools see its QSOs; **TDIGI ingests N1MM `contactinfo`** to stay in sync when N1MM is the primary logger. N1MM is a Windows program (to confirm), and can share rig control with WSJT-X via the WSJT-X UDP protocol on port 2237, per the N1MM docs.
- **Cabrillo V3** ([WWROF spec](https://wwrof.org/cabrillo/)): first line `START-OF-LOG: 3.0`, last `END-OF-LOG:`, `QSO:` lines in chronological order. TDIGI writes headers (`CALLSIGN`, `CONTEST`, `CATEGORY-*`, `GRID-LOCATOR`, `LOCATION`, `CREATED-BY`, ...) and per-contest QSO templates. Contest sponsors define their own formats, so the first contest list stays short (Field Day, ARRL/CQ digital contests; chosen with Edmund).
- **Dupe check**: per contest, per band and mode rules; live in the QSO strip (dupe/mult counters as in draft 1). Country/zone multipliers via `cty.dat` ([country-files.com](https://www.country-files.com/)).
- WSJT-X contest message formats (Field Day, Roundup and others) stay inside WSJT-X; TDIGI reads the resulting logged QSOs.

### 9.7 Credentials
Passwords and keys live in the OS keychain. If the credential store is unavailable on Linux or macOS, the QRZ Logbook key can fall back to a separate mode-0600 file in the application config directory. Keys never appear in logs, YAML profiles, or chat. Setup uses a masked field in the Settings UI.

## 10. Transmit and safety

TX is built last (M11, M12) and is **off at compile time** until then (`tx` Cargo feature). It reaches the radio only through the **rig gateway**.

### 10.1 How TX works
1. Decoders (WSJT-X, fldigi, JS8Call) do the modulation and the sequencing. The decoder's audio output goes to the radio's audio device.
2. Each decoder's rig control points at the TDIGI gateway (rigctl NET protocol: ASCII commands over TCP, default port 4532; `T` sets PTT, `F` sets frequency; responses end with `RPRT n`). The gateway talks to the real rig through Hamlib (`rigctld`). Hamlib backends: IC-7300 Stable, Xiegu G90 Stable, **IC-7760 Alpha** (a missing-spectrum issue was reported against 4.6.2; recheck on the Hamlib version we pin), plus the Dummy rig for tests.
3. The gateway checks every `PTT on` and frequency set against the guards below and refuses otherwise. It also drops PTT if the TX timer expires.
4. Split operation: the guard checks the **actual transmit frequency**, i.e. the TX VFO if split is on, so a slice QSY never silently moves the IQ centre.

WSJT-X's own guide says that with a proxy application doing rig control, PTT Method should be CAT, so this arrangement is the intended one. **Limit:** VOX, or DTR/RTS PTT wired outside TDIGI, bypasses the gateway. TDIGI refuses to "arm" TX unless every decoder instance is configured for CAT PTT via the gateway, and says so in the UI. It cannot stop someone running a decoder separately with a different PTT.

### 10.2 Guards (all must pass)
1. **SWL hard-lock.** Any RX-only source, or SWL on, means the gateway returns an error to every PTT and tune request. The UI has no enabled TX controls. SWL cannot be turned off while the source cannot transmit.
2. **Arm per session.** TX needs an explicit "Arm TX" in the **local** desktop UI. The arm expires after a configurable idle period (default 15 min) with no operator activity. Remote clients cannot arm.
3. **Licence and band guard.** The TX frequency plus the mode's occupied bandwidth must lie inside an allowed segment for the **active TX profile**. Profiles are configurable lists of segments with the emission types allowed (below). **No profile is enabled by default.**
4. **Mode/band-plan guard.** Outside the legal envelope, TDIGI also warns or blocks per the **IARU Region 3 band plan** (R3-004 Rev. 2, Nov 2024): FT8 on 1840, 3573, 7074, 10136, 14074, 18100, 21074, 24915, 28074 kHz and 50.313 MHz; WSPR 14095.6 kHz; the plan also lists JT65 and RTTY DX calling frequencies. Block or warn is a setting.
5. **TX timeout.** Max continuous TX per mode (defaults: FT8/FT4 one slot plus margin, JS8 per JS8 speed, tune 10 s, other modes 60 s) and a duty-cycle cap. Violations drop PTT.
6. **Identification.** FCC 97.119: call sign at the end of each communication and at least every 10 minutes during one. FT8/FT4/JS8 messages carry calls; for fldigi modes TDIGI shows an ID reminder at 8 minutes. The on-air call is configurable (see Decision 3: it can differ from K0EDL).
7. **No unattended TX.** The operator must be present: arm expiry plus a dead-man timer. (FCC 97.221 allows automatic control only in listed segments and under conditions; TDIGI does not rely on it.)
8. **Remote TX off by default** and off at compile time until M12 (section 11).

### 10.3 Rules relied on (cited)
- **FCC 47 CFR 97.301(d)**, General class HF bands. Region 2 (the US mainland): 80 m 3.525-3.600; 40 m 7.025-7.125 and 7.175-7.300; 30 m 10.100-10.150; 20 m 14.025-14.150 and 14.225-14.350; 17 m 18.068-18.168; 15 m 21.025-21.200 and 21.275-21.450; 12 m 24.890-24.990; 10 m 28.000-29.700; 60 m five channels; 160 m 1.800-2.000 ([eCFR 97.301](https://www.ecfr.gov/current/title-47/section-97.301)). Note the section's own scope: stations "outside any area where the amateur service is regulated by any authority other than the FCC".
- **97.305(c)** emission types per segment: RTTY/data on 80 m (entire band), 40 m 7.000-7.125, 30 m entire, 20 m 14.00-14.15, 17 m 18.068-18.110, 15 m 21.0-21.2, 12 m 24.89-24.93, 10 m 28.0-28.3; phone-only above those ([eCFR 97.305](https://www.ecfr.gov/current/title-47/section-97.305)). So for a General class operator, **data segments** are the overlap of 97.301(d) and 97.305(c), for example 20 m data 14.025-14.150.
- **97.307(f)(3)**: RTTY/data must use a code listed in 97.309(a); authorised bandwidth 2.8 kHz in these bands ([97.307](https://www.ecfr.gov/current/title-47/section-97.307), [97.309](https://www.ecfr.gov/current/title-47/section-97.309)).
- **97.119(a)** station identification ([97.119](https://www.ecfr.gov/current/title-47/section-97.119)).
- **97.221** automatic control ([97.221](https://www.ecfr.gov/current/title-47/section-97.221)).
- **97.107** reciprocal authority is for non-US persons operating in the US, not for a US licensee abroad ([97.107](https://www.ecfr.gov/current/title-47/section-97.107)).
- **Singapore (IMDA)**: [Amateur Radio Handbook, 5th ed., 21 Nov 2025](https://www.imda.gov.sg/-/media/imda/files/regulations-and-licensing/licensing/telecommunication/amateur-station/amateur-handbook.pdf). Appendix 1 HF bands: 1.8-2.0, 3.5-3.9, 7-7.2, 10.1-10.15, 14.0-14.35, 18.068-18.168, 21.0-21.45, 24.890-24.990, 28.0-29.7 MHz (the table's cells are garbled in text extraction; confirm against the PDF image). The listed classes of emission are A1A..J3E, F1A..G3E, pulse types; **data-emission designators such as J2D or F1D are not listed**, so whether FT8, JS8 and PSK are covered must be confirmed with IMDA or the licence conditions. Visiting radio amateurs can get a Temporary Amateur Station Licence, call sign `9V1/<home call>`, three months, apply 3 weeks ahead. The written exam is suspended; SARTS says IMDA accepts a valid FCC licence (Technician, General or Extra), and reciprocal licensing for resident expatriates is at IMDA's discretion ([SARTS](https://www.sarts.org.sg/getting-a-9v-ham-license/)).
- **IARU Region 3** band plan R3-004 Rev. 2 (Nov 2024; a 40 m revision proposal is in draft, not adopted): [PDF](https://www.iaru-r3.org/wp-content/uploads/2025/01/R3-004-Band-Plans-IARU-Region-3.pdf).

### 10.4 Profiles shipped (all disabled until Edmund picks one)
- `us_general_fcc`: General class data segments above. Valid only for a station located where the FCC regulates.
- `sg_imda_general`: IMDA Appendix 1 HF bands, with emission types **unconfirmed** for data modes.
- `custom`: Edmund's own segments.

TDIGI will not enable a profile on its own or guess from the IP address.

## 11. Remote browser client

- **Built-in web server inside the desktop app, off by default.** Settings (as in draft 7): enable, bind address, port, "Tailscale only (recommended)" vs LAN (not recommended), masked auth token, read-only default for viewers, TX lock.
- **Recommended exposure:** bind to `127.0.0.1` and publish with `tailscale serve --https=<port> localhost:<port>`. Tailscale's docs say Serve proxies only `http://127.0.0.1` targets and terminates HTTPS with an automatic certificate within the tailnet. TDIGI shows the exact command and a button to run it only with the user's click. On the Mac App Store or standalone Tailscale variants, Serve shares ports, not files (not an issue for us).
- **Auth.** Per-device token required by the web server even on the tailnet. Whether Tailscale identity headers can be used as a second factor is **unverified**.
- **Roles.** Viewer (read-only, default) and Operator. Operator can change view, filters and log entries but **cannot change the source or arm TX**. TX over remote exists only behind its own setting, off by default, requires a local confirmation each session, and passes the same gateway guards. It is not built before M12.
- **Phone layout** (390 x 844 as in `tdigi-7-remote-client`): the same UI with the single-column layout.
- **Bandwidth.** Spectrum is sent as compressed binary frames at a throttled rate; decode events as small JSON. The server shows viewer count and bandwidth, as in the mockup.
- SWL on by default for the remote client.

## 12. Config

One file per profile, plain text, no secrets:

```yaml
station: { call: K0EDL, on_air_call: "K0EDL", tz: Asia/Singapore, show_utc: true }
swl: true                         # forced true for RX-only sources
source:
  type: soapy                     # soapy | rtl_tcp | file | ic7760 | g90 | ic7300_if
  args: "driver=rtlsdr"
  rate: 2048000
  center_hz: 28074000
  gain: auto
slices:
  - { name: ft8, mode: FT8,  offset_hz: 0,    bw_hz: 3000, decoder: wsjtx,   rig_name: tdigi-ft8, udp: 2237, rigctl: 4532 }
  - { name: ft4, mode: FT4,  offset_hz: 6000, bw_hz: 3000, decoder: wsjtx,   rig_name: tdigi-ft4, udp: 2238, rigctl: 4533 }
  - { name: js8, mode: JS8,  offset_hz: 4000, bw_hz: 3000, decoder: js8call, api_port: 2242,      rigctl: 4534 }
  - { name: psk, mode: PSK31, offset_hz: -3000, bw_hz: 3000, decoder: fldigi, xmlrpc: 7362,      rigctl: 4535 }
waterfall: { mode: shared, zoom_hz: [28070000, 28130000] }   # shared | per_mode | wide_zoom
ui: { layout: monitor, theme: dark }
web: { enabled: false, bind: "127.0.0.1", port: 8443, read_only: true, tx_lock: true }
reporting: { qrz_upload: false }
logging:
  adif_path: "~/TDIGI/log.adi"
  qth_default: { state: OR, grid: CN85, tqsl_location: "K0EDL OR CN85" }
  qth_rules: [ { name: "HHH net (NY)", match: { freq_khz: [7188, 7192], tag: HHH }, qth: { state: NY, grid: FN30, tqsl_location: "K0EDL NY FN30" } } ]
  lotw: { enabled: false, tqsl_path: auto }
  eqsl: { enabled: false, swl_reports: false }     # password in keychain
  contest: { id: "", n1mm_udp: "127.0.0.1:12060", dupe_check: true }
tx: { compiled: false, profile: none, arm_idle_min: 15, tune_max_s: 10, id_reminder_min: 8, bandplan: warn, remote_tx: false }
```

Offsets are relative to the source centre; presets fill them from the decoders' own frequency tables. The slice-offset and decoder-port values are examples.

## 13. Milestones

Rules for all milestones: scripted acceptance tests; no transmit before M12; fixtures live in `tests/fixtures/` (small ones committed, large ones downloaded by a script with checksums). CI runs on Linux (edserve) for everything not OS-specific; M0 adds Mac and Windows runners (GitHub Actions or Edmund's own machines).

### M0 Scaffold and decisions
Repo, licence, Tauri shell with the mockup UI on fake data, Rust core sidecar with a heartbeat, config loader, CI, signing plan (macOS notarisation, Windows signing) written up.
**Tests:** app builds and launches on macOS and Windows; sidecar starts and the UI shows its heartbeat; **waterfall spike**: a canvas waterfall at 25 fps on WKWebView and WebView2 with under 15% CPU on an Apple-silicon Mac; the choice of Tauri vs Electron is recorded with the numbers.

### M1 RX core: one slice, file in, decodes out
File-replay source, one channelizer slice, USB demod, WSJT-X Improved fed (virtual audio or `jt9` WAV, A/B tested), UDP Decode parsed, printed in a terminal.
**Tests:** (1) Official WSJT-X sample `210703_133430.wav` from [samples/FT8](https://sourceforge.net/projects/wsjt/files/samples/FT8/) decoded by WS directly gives the golden list. (2) A fixture tool up-converts that WAV into synthetic IQ (known offset, known noise); the TDIGI pipeline must reproduce at least 90% of the golden messages, with SNR within 2 dB and the DT bias recorded. (3) A run with SWL on shows no PTT or CAT traffic (the build has no `tx` feature). (4) Choose Path A (virtual audio) vs Path B (`jt9`) per OS with measured numbers.

### M2 Live and network sources, source picker
SoapySDR (RTL-SDR first), rtl_tcp client, picker in Settings, RX-only sources force SWL, sample-rate and gain controls, dropped-sample counters.
**Tests:** live RTL-SDR on 28.074 MHz FT8 (10 m, within the plain tuner range; if hardware is missing, skip with a logged reason) gives at least one decode in 10 slots on an active day; an **rtl_tcp replay server** (test tool, speaks the documented 12-byte header and 5-byte commands) streams a fixture and TDIGI decodes it; source switching (file, rtl_tcp, Soapy) does not leak threads or devices (run 50 switches); the SWL lock UI test.

### M3 Multi-slice, multi-decoder
Several slices at once: two WS instances (FT8, FT4, distinct `--rig-name`, ports), JS8Call, fldigi; supervisor with restart, health, version checks, per-slice virtual rig (RX); audio routing on Linux (PipeWire) and macOS (BlackHole or VB-Cable) and Windows (VB-Cable).
**Tests:** a mixed fixture (FT8 + FT4 + JS8 + PSK31 on different offsets of one IQ file) gives per-mode decodes tagged to the right slice; killing a decoder restarts it without stalling others; fldigi is started with the TX deny regex; JS8Call API filter test (outgoing `TX.*` blocked); CPU/RAM budget measured on the Mac (target: four slices under 60% of one core for DSP; record the actual number); audio routing smoke test on each OS (decode count equals Linux baseline).

### M4 Desktop UI: waterfalls, feed, settings, SWL
Shared waterfall (default), per-mode and wide+zoom modes, unified feed with filters, settings drawer, layouts, themes, UTC/SGT display, SWL banner, status bar. Fix the draft-4 dock density.
**Tests:** UI snapshot tests for each layout and theme; waterfall shows a fixture's known carrier at the right frequency within one FFT bin; feed shows SGT and UTC correctly for a fixed timestamp (SGT = UTC+8); clicking a feed row re-centres the zoom; keyboard-only operation of Settings.

### M5 Local ADIF logbook, QTH rules, heard-station log
SQLite log, ADIF 3.1.8 import/export, heard-station (`SWL`) logging, QTH rule engine, dupe basics, import from WSJT-X logged messages.
**Tests:** golden ADIF round trip (export then import equals input) on a sample file; ADIF validated against the 3.1.8 schema (`adx318.xsd` for ADX); QTH rules: a QSO at 7.190 MHz tagged HHH gets `MY_STATE=NY`, `MY_GRIDSQUARE=FN30`; 7.188 and 3905 get OR/CN85; manual override wins; heard-station records carry `SWL=Y`.

### M6 Remote browser client over Tailscale (read-only)
Optional web server, per-device token, viewer/operator roles, phone layout, `tailscale serve` helper.
**Tests:** server off by default (port closed on a fresh run); with it on, loopback-only bind unless configured; a second tailnet device opens the UI and sees live decodes and the waterfall; every mutating API call as a viewer returns 403; the phone layout passes a 390x844 screenshot test; disconnecting Tailscale drops access; no endpoint exists that can key the radio (checked by the `tx`-less build).

### M7 IC-7760 IQ (first-class)
**M7a (Windows):** D3XX reader using the documented endpoints, centre frequency from CAT or the control endpoint, 1.92 MS/s into the channelizer, wide+zoom waterfall, Main/Sub select. **M7b (FOSS spike, any OS):** libusb route to the same endpoints, with a go/no-go report.
**Tests:** recorded 7760 IQ fixture (captured once on Windows) replays on every OS; live IQ for 60 minutes at 1.92 MS/s with zero dropped buffers; 10 FT8 decodes across a 1.66 MHz span against the radio's own decode (if the radio's data mode is available) or against WS on the radio's audio; M7b passes or is closed as "not feasible" with notes.

### M8 G90 and IC-7300 sources
Stereo sound-card IQ for the G90 (48 and 96 kHz, I/Q swap and phase balance controls), IC-7300 12 kHz IF source, level meters.
**Tests:** measured G90 jack levels and pinout recorded in `docs/` (closes the unverified item); image-rejection measurement with a signal generator or a known beacon; IC-7300 IF source decodes a known FT8 sample played through a sound loopback; I/Q-swap flag flips sideband as expected.

### M9 Online log services: LoTW, QRZ, eQSL
Queued uploads with retry, dry-run mode, status in the log table, credentials in the keychain.
**Tests (no real uploads in CI):** TQSL wrapper tested with a fake `tqsl` executable returning each documented status code (0, 8, 9, 11); QRZ client tested against a local mock of the documented `RESULT/REASON` replies, including `AUTH` and a duplicate `REPLACE`; eQSL client tested against a local mock for "x out of y records added" and each documented fatal error; SWL mode blocks contact uploads; the **one real manual run** per service, with Edmund, on a single test QSO, using a dry run first; logs contain no secrets (grep test).

### M10 Contest support
Contest definitions, exchange and dupe/mult rules, N1MM-format UDP output and input, Cabrillo V3 export, `cty.dat` lookups.
**Tests:** N1MM `contactinfo` output parsed by a reference listener on 127.0.0.1:12060 matches the documented XML fields; ingest of recorded N1MM packets creates the same log as the original; Cabrillo output has `START-OF-LOG: 3.0`, chronological `QSO:` lines and `END-OF-LOG:`, and passes a syntax check; dupe tests per contest; multiplier counts match a hand-checked sample log.

### M11 TX foundation (no RF in tests)
`tx` feature, rig gateway (rigctl NET protocol), Hamlib `rigctld` child, guards (SWL, arm/expiry, profile segments, band plan, timeouts, ID reminder), audit log of every TX decision, TX profiles, UI TX panel. Remote TX stays absent.
**Tests (Hamlib Dummy rig, no radio, no RF):** PTT denied when SWL on, source RX-only, not armed, arm expired, out-of-profile frequency, split TX VFO out of band, frequency plus bandwidth crossing a segment edge, timeout exceeded; PTT allowed only in the pass case; command fuzzing on the gateway port; WSJT-X GUI pointed at the gateway shows a clean error on refusal; decoders configured for VOX/DTR PTT make "Arm TX" refuse; the web API has no TX route; a unit test per cited rule row (section 10.3), generated from the profile data.

### M12 TX on real hardware
**Prerequisite: Decision 3 answered and a licence profile picked by Edmund.** Supervised bring-up on a dummy load at low power (not into a receiver or SDR input), IC-7300 first (Hamlib Stable), then G90, then IC-7760 (Hamlib Alpha). Remote TX (M12b) only if Edmund still wants it: behind its own setting, a local confirmation each session, and the same gateway.
**Tests:** a written checklist run with Edmund present: ID and timing check; timeout drops PTT; band-edge refusal; guards re-verified on the live radio's reported frequency; spectral check with a proper attenuated pick-up; no unattended TX across a 10-minute idle test; remote TX attempts refused when the setting is off.

### M13 Hardening and release
Installers and signing/notarisation for macOS and Windows, Linux package, crash reporting off by default, logs scrub test, docs, accessibility pass, licence notices (GPL, LGPL, third-party), update path.
**Tests:** clean-machine install on macOS and Windows; first-run wizard completes decoders setup; secrets-grep over a full session log; 24-hour soak (RX, SWL) with stable memory; full regression of M1-M11 on all three OSes.

## 14. Risks

- **Audio routing (highest).** Virtual audio differs by OS, needs installs, and may be limited in device count (BlackHole instance count and VB-Cable pack count unverified). Mitigation: Path B (`jt9` WAV slots), a setup wizard, and measurements in M1/M3. A far-future fix is embedded decoders.
- **Decoder configuration drift.** WSJT-X, fldigi and JS8Call settings are not designed for programmatic setup. Mitigation: wizard plus interface health checks; pin tested versions; keep adapters thin.
- **WSJT-X vs WS vs upstream.** WS is a fork with extras (FT2). The UDP protocol is shared; version skew in schema handling must be tested.
- **IC-7760 off Windows.** FTDI D3XX is closed; macOS availability unconfirmed; raw libusb unproven; Hamlib IC-7760 backend is Alpha. Mitigation: Windows-first plan, spike with a go/no-go.
- **Legal and licensing.** TX band profiles depend on where the transmitter is and which authority regulates it; IMDA's emission list does not obviously cover data modes; the TDIGI call (K0EDL vs 9V1/K0EDL) needs a decision. Mitigation: TX off at compile time until M11, no profile enabled by default, Decision 3 gates M12.
- **Webview consistency (Tauri).** Three engines; waterfall performance. Mitigation: M0 spike, Electron fallback.
- **Timing.** Pipeline latency shifts DT; a wrong system clock breaks decoding. Mitigation: show clock offset; measure latency; document tolerance.
- **CPU.** Wide stream plus several decoders. Mitigation: default 2.4 MS/s cap, slice count limits, measurements at M3.
- **Third-party service changes.** QRZ needs a subscription for the logbook API; LoTW needs a callsign certificate; eQSL stores passwords in clear text in the form POST (HTTPS only). Mitigation: mocks in CI, dry runs, keychain.
- **Remote exposure.** A web server on a radio-control machine. Mitigation: off by default, loopback plus `tailscale serve`, tokens, read-only roles, no TX route before M12.
- **Scope.** This is large. Mitigation: milestones are independently useful; RX core (M1-M5) is useful before logging services, 7760 or TX exist.

## 15. Unverified items

Marked `unverified` in the text above, collected here:
1. **IC-7760 IQ on macOS/Linux**: no Icom support; FTDI D3XX macOS availability came from a search summary, not FTDI's page; the libusb route is untested; the exact control-command set was not read.
2. **IC-7760 USB-B port** (CI-V + audio codec) description: from Icom setup articles via search summary; check the Advanced Manual.
3. **Hamlib** IC-7760 status is Alpha (confirmed on the supported-radios page); spectrum issue in 4.6.2 reported in an issue (not re-checked for later versions).
4. **G90 IQ jack** pinout, level and bandwidth: official manual says only "3.5mm connector (3 wires)".
5. **BlackHole / VB-Cable** multi-device behaviour, WSJT-X channel mapping, mic permission prompts, latency, donation price.
6. **`jt9` command line** usage and WAV format: from secondary sources only.
7. **JS8Call** support for Hamlib "NET rigctl"; one-instance-per-profile behaviour.
8. **WSJT-X / JS8Call settings keys** for programmatic setup; WS "FT2" mode status.
9. **Message type numbers** for WSJT-X QSO Logged and Logged ADIF (Decode = 2, Clear = 3, WSPR Decode = 10 are confirmed from the header excerpts).
10. **IMDA**: Appendix 1 table cells were garbled in text extraction; emission classes do not list data types such as J2D/F1D, so data-mode coverage is unconfirmed; SARTS note on FCC-licence-based IMDA licensing is a club page, not IMDA.
11. **LoTW** ignores the ADIF locator and uses the TQSL Station Location: from third-party notes. The TQSL `-l` behaviour itself is official.
12. **QRZ**: whether one logbook can hold both QTHs, and Edmund's subscription status.
13. **eQSL** SWL/heard-station report rules.
14. **N1MM Logger+** being Windows-only (not stated on the pages read).
15. **RTL-SDR** tuner lower limit (about 24 MHz) and direct-sampling needs: typical spec, not checked in the SoapyRTLSDR docs. Also the **rtl_tcp** wire details (12-byte `RTL0` header, 5-byte commands): from a search summary of osmocom's source, not read directly; only the man page was.
16. **SDRplay API** platform support (macOS) and licence: search summaries; not read on SDRplay's site.
17. **Tailscale** identity headers as a second factor.
18. **fldigi**: running several instances (separate config dirs and XML-RPC ports) and its multi-signal Signal Browser behaviour, from earlier research; not re-checked here.
19. **Performance numbers** (CPU, fps, dropped-buffer targets) are targets, not measurements.
20. **No stable public wideband FT8 IQ recording** found; official WSJT-X WAVs are audio, so the fixture generator makes synthetic IQ.

## 16. Sources

**Decoders and interfaces**
- WSJT-X User Guide 3.2.0-rc1 (UDP server, modes, install, rig control, audio): https://wsjtx.github.io/wsjtx/guide-full.html
- WSJT-X `NetworkMessage.hpp`: https://sourceforge.net/p/wsjt/wsjtx/ci/master/tree/Network/NetworkMessage.hpp
- `wsjtx(1)` (`--rig-name`, `--mode`, `--config`): https://manpages.debian.org/unstable/wsjtx/wsjtx.1.en.html
- WS (WSJT-X Improved): https://wsjt-x-improved.sourceforge.io/
- Official WSJT-X sample WAVs: https://sourceforge.net/projects/wsjt/files/samples/FT8/
- fldigi XML-RPC: https://www.w1hkj.org/FldigiHelp/xmlrpc_control_page.html
- fldigi menus/modes: https://www.w1hkj.org/FldigiHelp/menus_page.html
- JS8Call user guide: http://js8call.com/downloads/JS8Call_User_Guide.pdf ; API: https://js8call.com/JS8Call-improved/d7/d15/md_docs_2API.html
- Hamlib supported radios: https://github.com/Hamlib/Hamlib/wiki/Supported-Radios ; network device control: https://github.com/Hamlib/Hamlib/wiki/Network-Device-Control

**Inputs**
- SoapySDR: https://github.com/pothosware/SoapySDR/wiki ; SDRplay module: https://github.com/pothosware/SoapySDRPlay3 ; SDRplay API: https://www.sdrplay.com/downloads/
- rtl_tcp (osmocom): https://osmocom.org/projects/rtl-sdr/wiki ; man page: https://man.archlinux.org/man/rtl_tcp.1.en
- Icom IC-7760 IQ guide: https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_I_Q_Supp_0.pdf ; HDSDR package: https://www.icomjapan.com/support/firmware_driver/4190/ ; setup: https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_ExtIO_Inst_0.pdf
- FTDI D3XX: https://ftdichip.com/drivers/d3xx-drivers/
- Icom IC-7300 Full Manual (ACC/USB IF output): https://www.icomeurope.com/wp-content/uploads/2023/04/IC-7300_ENG_IM_Advanced_11a_web.pdf
- Xiegu G90 manual (Radioddity v5): https://radioddity.s3.amazonaws.com/Radioddity_G90_User_Manual_V5_June_2025.pdf

**Platform and audio**
- Tauri sidecar: https://v2.tauri.app/develop/sidecar/ ; webviews: https://v2.tauri.app/reference/webview-versions/
- Electron: https://www.electronjs.org/docs/latest ; Qt licensing: https://doc.qt.io/qt-6/licensing.html
- PipeWire null sink: https://docs.pipewire.org/page_pulse_module_null_sink.html
- BlackHole: https://existential.audio/blackhole/ ; licence: https://github.com/ExistentialAudio/BlackHole/blob/master/LICENSE
- VB-Cable: https://vb-audio.com/Cable/
- Tailscale Serve: https://tailscale.com/kb/1242/tailscale-serve

**Logging**
- ADIF 3.1.8: https://www.adif.org/318/ADIF_318.htm
- TQSL command line: https://lotw.arrl.org/lotw-help/cmdline/?lang=en ; TQSL download: https://www.arrl.org/tqsl-download
- QRZ Logbook API: https://docs.qrz.com/development/logbook-api/
- eQSL ImportADIF: https://www.eqsl.cc/QSLCard/ImportADIF.txt ; content specs: https://www.eqsl.cc/QSLCard/ADIFContentSpecs.cfm
- N1MM Logger+ external UDP: https://n1mmwp.hamdocs.com/appendices/external-udp-broadcasts/
- Cabrillo V3: https://wwrof.org/cabrillo/ ; header: https://wwrof.org/cabrillo/cabrillo-v3-header/
- Country files (cty.dat): https://www.country-files.com/

**Rules**
- 47 CFR 97.301: https://www.ecfr.gov/current/title-47/section-97.301
- 47 CFR 97.305: https://www.ecfr.gov/current/title-47/section-97.305
- 47 CFR 97.307 / 97.309: https://www.ecfr.gov/current/title-47/section-97.307 , https://www.ecfr.gov/current/title-47/section-97.309
- 47 CFR 97.119 / 97.221 / 97.107: https://www.ecfr.gov/current/title-47/section-97.119 , https://www.ecfr.gov/current/title-47/section-97.221 , https://www.ecfr.gov/current/title-47/section-97.107
- IMDA Amateur Radio Handbook (5th ed., 21 Nov 2025): https://www.imda.gov.sg/-/media/imda/files/regulations-and-licensing/licensing/telecommunication/amateur-station/amateur-handbook.pdf
- SARTS 9V licence page: https://www.sarts.org.sg/getting-a-9v-ham-license/
- IARU Region 3 band plan R3-004 Rev. 2: https://www.iaru-r3.org/wp-content/uploads/2025/01/R3-004-Band-Plans-IARU-Region-3.pdf

*Mockup notes: `/workspace/tdigi-mockups/NOTES.md`. Earlier slim draft: `SPEC-v1.md`.*
