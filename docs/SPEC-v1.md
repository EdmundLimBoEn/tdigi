# TDIGI v1 build spec (receive-only / SWL)

**Desktop app** with a bundled local IQ host (runs on the operator's own computer) that takes wideband IQ, cuts it into narrow USB audio slices, feeds existing decoders, and shows all decodes in one app window with a single shared waterfall. Optional built-in web server (off by default) serves the read-only browser client over Tailscale (M4).

> **Correction (4 Dec 2026):** an earlier draft assumed a Linux server on edserve. That was wrong. TDIGI is a desktop app; edserve is only the T3 build machine and hosts nothing. Target platforms and UI framework are Edmund's call (open question, section 9).

**No transmit code paths in v1.** Free / open-source dependencies only.

Mockups and notes: `/workspace/tdigi-mockups/` (default: one shared waterfall; SWL always on for SDR and network sources). Station call in the UI remains K0EDL; times in SGT and UTC (SGT is UTC+8).

## Build setup

Run in **T3 Code on edserve**. Orchestrator: **Opus 5.5 medium through Cursor**. Work is done by **Codex 6.2 Astra** and **Codex 6.2 Sol** subagents, which can spin up their own subagents.

## 1. Goals

- Ingest IQ from SoapySDR devices (RTL-SDR, Airspy, HackRF; SDRplay only if the closed vendor API is explicitly waived — see Risks), from `rtl_tcp`, and from a recorded IQ file (for tests).
- Tune N slices (default: FT8, FT4, JS8, and one CW/RTTY/PSK window), USB-demodulate each to ~48 kHz audio, and route it to a decoder instance: **WS (formerly WSJT-X Improved)** for FT8/FT4, **JS8Call** for JS8, **fldigi** for CW/RTTY/PSK.
- Collect decodes over each program’s published interface and present them in a unified, read-only app UI with **one shared waterfall** (the mockup default).
- Support a live RTL-SDR and file replay with no transmitter attached. SWL is hard-on: no PTT, no CAT-TX, no TX audio, no “Accept UDP requests” / TX API calls.

## 2. Non-goals (v1)

- Any transmit path, remote TX, CAT-TX, or PTT.
- Writing new mode decoders.
- Logging (ADIF, LoTW, QRZ, eQSL) and contest hooks (N1MM / Cabrillo) — later phases.
- **IC-7760 IQ on Linux** as a v1 requirement (official stack is Windows-only; see Sources). Leave a stub and document the gap.
- **Xiegu G90** sound-card IQ and **IC-7300** 12 kHz IF as v1 inputs (documented below; add later).
- Closed-source deps (Icom HDSDR IQ package, FTDI D3XX, SDRplay API) unless Edmund explicitly waives the FOSS-only rule.

## 3. Architecture

```mermaid
flowchart LR
  subgraph sources [IQ sources]
    SDR[SoapySDR device]
    TCP[rtl_tcp]
    FILE[IQ file replay]
  end
  sources --> HOST[IQ host: tune, slice, USB demod, FFT]
  HOST -->|48 kHz USB audio| VA[PipeWire / Pulse null sinks]
  VA --> WS[WS / WSJT-X Improved FT8 and FT4]
  VA --> JS8[JS8Call]
  VA --> FL[fldigi CW RTTY PSK]
  WS -->|UDP Decode| COL[Decode collector + web API]
  JS8 -->|JSON RX.ACTIVITY / RX.DIRECTED| COL
  FL -->|XML-RPC rx.get_data| COL
  HOST -->|spectrum| COL
  COL --> UI[Read-only web UI: shared waterfall + activity]
  UI -.->|M4 Tailscale| REM[Browser client]
```

The host is a supervisor plus an IQ pipeline. Decoders are **separate processes**; TDIGI does not link their code. Decoders run on the same desktop as TDIGI with its normal display; the app launches and supervises them as local processes.

## 4. Suggested stack

| Layer | Choice | Why |
| --- | --- | --- |
| Device I/O | [SoapySDR](https://github.com/pothosware/SoapySDR/wiki) + [SoapyRTLSDR](https://github.com/pothosware/SoapyRTLSDR), [SoapyAirspy](https://github.com/pothosware/SoapyAirspy), [SoapyHackRF](https://github.com/pothosware/SoapyHackRF) | Vendor-neutral, plugin modules, C/Python/Go/Rust bindings, Boost Software License 1.0. |
| Network IQ | osmocom [`rtl_tcp`](https://osmocom.org/projects/rtl-sdr/wiki) (default port 1234, default 2.048 MS/s). Optional later: [SoapyRemote](https://github.com/pothosware/SoapyRemote) | `rtl_tcp` matches the mockup; both are FOSS. |
| DSP | **GNU Radio 3.10** + [Soapy Source](https://wiki.gnuradio.org/index.php/Soapy) + [Frequency Xlating FIR Filter](https://wiki.gnuradio.org/index.php/Frequency_Xlating_FIR_Filter) + USB demod + audio sink, with a **File Source** for replay | Fastest path to M1: packaged on Debian/Ubuntu, already has device, slice, file, and audio blocks. Run the flowgraph as a **subprocess** so the controller is not forced to GPLv3 by linking (or license the host GPLv3 and embed it). Lighter fallback if GNU Radio is too heavy to bundle in a desktop app: SoapySDR + [liquid-dsp](https://github.com/jgaeddert/liquid-dsp) or a [csdr](https://github.com/ha7ilm/csdr) pipeline. Do not write a new DSP library. |
| Supervisor, collector, HTTP | Python 3 (FastAPI or equivalent) + WebSocket | Decoder clients and Soapy/GNU Radio Python bindings are straightforward; iterate quickly. Rust/Go is a later rewrite option (Soapy has official bindings). |
| Virtual audio | [PipeWire `module-null-sink`](https://docs.pipewire.org/page_pulse_module_null_sink.html) (PulseAudio-compatible) | One sink per slice; the decoder’s input is the sink’s **monitor**. Officially documented. |
| Frontend | Static web UI in the mockup spirit (contest/monitor layout is fine) | One shared waterfall, unified activity feed, SWL banner, source in the status bar. No enabled TX controls. |

## 5. Input sources

**v1 required**

- SoapySDR: `driver=rtlsdr`, `driver=airspy`, `driver=hackrf`. Probe with `SoapySDRUtil --probe`.
- `rtl_tcp` client (host:port, as in the mockup placeholder `sdr-host.tailnet-name.ts.net:1234`).
- IQ file replay (cf32 or s16 interleaved, with sample rate and center frequency in config) for tests.

**SDRplay:** [SoapySDRPlay3](https://github.com/pothosware/SoapySDRPlay3) exists, but it needs SDRplay’s **closed** Hardware API. Out of v1 unless the FOSS-only rule is waived.

**IC-7760 — unverified on Linux, not a v1 gate.** Icom’s supported path is **Windows 10/11** plus the [USB I/Q Package for HDSDR v1.00](https://www.icomjapan.com/support/firmware_driver/4190/) (FTDI D3XX driver + `ExtIO_IC7760.dll`). The [I/Q Output Reference Guide](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_I_Q_Supp_0.pdf) specifies 1.92 MHz, 16-bit little-endian I then Q, 1.66 MHz bandwidth, device name `IC-7760 SuperSpeed-FIFO Bridge`, IQ bulk IN endpoint `0x84`, control OUT `0x02` / IN `0x82`. Icom lists no Linux support. FTDI publishes a **closed** [D3XX Linux library](https://ftdichip.com/drivers/d3xx-drivers/). I found **no** official or verified open-source Linux/SoapySDR driver. A later FOSS attempt could try libusb against the published endpoints; that is unverified and must not block M1–M4.

**Not v1 (documented for later)**

- **Xiegu G90:** official Radioddity manual v5 (June 2025) lists a rear “I/Q signal output port”: “A 3.5mm connector (3 wires) used for IQ signal output.” It does **not** state pinout, level, or sample rate. Sound-card 48/96 kHz and millivolt figures from third-party notes stay **unverified**.
- **Icom IC-7300:** official Full Manual (`MENU » SET > Connectors > ACC/USB Output Select`) offers AF or **IF**: “A 12 kHz IF signal is output” on ACC pin 12 and USB. The manual has no I/Q output. A later “IF audio” input is possible; it is not a wideband IQ source.

## 6. Decoder interfaces (verified)

Treat decoders as RX-only. Never enable transmit-side APIs.

**WS / WSJT-X Improved — UDP “Decode” messages**

- Product: [WS](https://wsjt-x-improved.sourceforge.io/) (formerly WSJT-X Improved), GPLv3, Linux packages available. The UDP protocol is the upstream WSJT-X one.
- Official protocol: [WSJT-X User Guide § Reporting / UDP Server](https://wsjtx.github.io/wsjtx/guide-full.html) points at [`Network/NetworkMessage.hpp`](https://sourceforge.net/p/wsjt/wsjtx/ci/master/tree/Network/NetworkMessage.hpp). Default endpoint is a UDP server (commonly `127.0.0.1:2237`). Message type 2 **Decode** carries new/replay flag, time, SNR, Δt, Δf, mode, message, low-confidence, off-air.
- Multiple instances: official `--rig-name` (Debian `wsjtx(1)`): unique name per instance, separate settings and data dirs. Use e.g. `--rig-name=tdigi-ft8` and `--rig-name=tdigi-ft4`, each with its own UDP port and audio device.
- v1 listens only. Do **not** check “Accept UDP requests” (that is how external apps send TX/QSO commands).

**fldigi — XML-RPC**

- Official: [Fldigi Users Manual, Xmlrpc Control](https://www.w1hkj.org/FldigiHelp/xmlrpc_control_page.html). Default `127.0.0.1:7362`. Poll `rx.get_data` (bytes since last query) and/or `text.get_rx`. Start with `main.rx_only` and `--xmlrpc-deny 'main\.(tx|tune|run_macro)'` as the manual shows.

**JS8Call — JSON over UDP/TCP**

- Official user guide: “JS8Call uses a JSON API offered over UDP and TCP.” Detailed method list: [JS8Call API documentation](https://js8call.com/JS8Call-improved/d7/d15/md_docs_2API.html) (default `localhost:2242`). Collect asynchronous `RX.ACTIVITY` and `RX.DIRECTED` (call, SNR, dial/offset, text). A reference client is still in the original tree: [`udp.py`](https://github.com/js8call/js8call/blob/main/udp.py).
- Do not call `TX.SEND_MESSAGE`, `TX.SET_TEXT`, `RIG.SET_TUNE`, or other TX methods. *Note: js8call.com now hosts the JS8Call-improved line, which renamed back to JS8Call in v2.5.0 (January 2026). Use that current build unless a reason appears to pin the older KN4CRD tree.*

## 7. Config (sketch)

A single YAML (or TOML) file, no secrets required in v1. Suggested keys:

```yaml
station: { call: K0EDL, tz: Asia/Singapore }
swl: true                    # required, not overridable in v1
source:
  type: soapy                # soapy | rtl_tcp | file
  args: "driver=rtlsdr"
  rate: 2048000
  freq_hz: 14074000
  gain: auto
slices:
  - { name: ft8,  mode: FT8,  offset_hz: 0,     bw_hz: 4000, decoder: wsjtx,  rig_name: tdigi-ft8,  udp: 2237 }
  - { name: ft4,  mode: FT4,  offset_hz: 6000,  bw_hz: 4000, decoder: wsjtx,  rig_name: tdigi-ft4,  udp: 2238 }
  - { name: js8,  mode: JS8,  offset_hz: 4000,  bw_hz: 4000, decoder: js8call, port: 2242 }
  - { name: fldigi, mode: PSK, offset_hz: -3000, bw_hz: 3000, decoder: fldigi, xmlrpc: 7362 }
web: { bind: "127.0.0.1", port: 8443, read_only: true }
```

Offsets are relative to the source center (example only; set so each amateur sub-band lands in-slice). Default waterfall mode: `shared`. No TX, PTT, or radio-control keys.

## 8. Milestones and acceptance tests

All tests must pass with **no transmitter**. Do not key any radio.

**M1 — One SDR + one FT8 slice, decodes in a terminal**

- Pipeline: source → one USB slice → null sink → one WS instance → UDP Decode lines printed to a terminal (time, SNR, Δt, Δf, mode, message).
- Tests:
  1. **Decoder path:** play an official WSJT-X FT8 sample WAV ([Help → Download samples](https://wsjtx.github.io/wsjtx/guide-full.html) / [samples/FT8](https://sourceforge.net/projects/wsjt/files/samples/FT8/), e.g. `210703_133430.wav`) into the null sink; collector prints the expected decodes. These files are **audio**, not IQ.
  2. **IQ path, recorded:** replay a local IQ capture (record once with an RTL-SDR on an FT8 frequency; no TX). At least one Decode, or a documented “no activity in recording” with a non-zero RMS and a visible spectrum.
  3. **IQ path, live:** RTL-SDR on a standard FT8 frequency during activity; at least one Decode in a few 15 s cycles.
- Pass: no TX audio, no PTT, no CAT. A public **wideband FT8 IQ** corpus was **not** found as a stable official fixture; do not block M1 on one. Optional later: a test helper that USB-modulates the official WAV into synthetic IQ (helper would be in-tree, not a third-party standard).

**M2 — Multiple slices and decoders**

- Two WS instances (FT8 + FT4, distinct `--rig-name` and ports), one JS8Call, one fldigi (CW or PSK), all fed from the same IQ source (live or file).
- Tests: concurrent decodes tagged with slice/mode; fldigi started with `main.rx_only` and the official `--xmlrpc-deny` TX filter; killing one decoder does not stall the host; CPU/RAM noted on the target desktop.
- Pass: still no TX code paths or TX API calls.

**M3 — Web UI with one shared waterfall**

- UI shows the shared waterfall (center frequency + span from the host FFT), a combined activity feed (SGT, UTC, mode, freq, SNR, message), source in the status bar, and a visible **SWL MODE — RX ONLY, TX DISABLED** state. Settings can change source/center/slices (host only). Theme may follow the mockups; function beats finish.
- Tests: IQ file replay produces moving waterfall + decodes in the feed; live RTL-SDR does the same; no enabled Tune/TX controls; `GET`/`WS` only from the UI — no endpoint starts TX.

**M4 — Browser access over Tailscale, read-only**

- Bind to the Tailscale interface or localhost; reach `https://<magicdns>:8443` (or HTTP on the tailnet if TLS is deferred — say so). Optional shared-secret token. Remote client cannot change source, cannot enable TX (hard-locked, as in `tdigi-7-remote-client.html`).
- Tests: open from another tailnet node; confirm read-only (settings are display-only); confirm it is not exposed on a public WAN address; disconnecting Tailscale drops access.

## 9. Risks and open questions

- **IC-7760 on Linux:** official support is Windows + closed drivers. Unverified on Linux; out of v1.
- **FOSS-only vs SDRplay / D3XX:** those vendor libraries are not open source. Skip them in v1.
- **No official public FT8 IQ fixture** found; rely on official WAVs (audio path), local recordings, and live RTL-SDR.
- **Per-OS audio routing:** slices must reach each decoder as an audio device. Linux: PipeWire/Pulse null sinks; macOS and Windows need a virtual audio driver (e.g. BlackHole, VB-Cable). Unverified which works best; check in M2.
- **Platforms / framework:** not decided; Edmund's call.
- **GNU Radio weight vs liquid-dsp/csdr:** start with GNU Radio; switch if it is too heavy. Decision in M1.
- **Slice CPU:** four audio decoders + a 2 MS/s FFT may stress a small host. Measure in M2 before adding slices.
- **Audio clock / 48 kHz:** WSJT-X requires 48 kHz / 16-bit OS audio ([system requirements](https://wsjtx.github.io/wsjtx/guide-full.html)). Pulse/PipeWire resampling must not wreck FT8; verify in M1.
- **G90 IQ electrical specs** (pinout, level, sample rate): not in the official manual section cited; unverified.
- From the mockups, still later decisions: whether remote TX is ever offered (v1: no); contest-logger hook choice.

## 10. Later phases (not v1)

1. **Logging:** local ADIF (including heard-station / SWL), then LoTW via TQSL, QRZ Logbook, optional eQSL. Upload QTH default remains Oregon, OR, CN85, with the 7.190 HHH net as a New York / FN30 override — see `NOTES.md`.
2. **Contest hooks:** N1MM Logger+ UDP, Cabrillo export, dupes/mults.
3. **More inputs:** G90 sound-card IQ (after measuring the jack), IC-7300 12 kHz IF as a narrow audio source, IC-7760 if a FOSS Linux path is proven.
4. **Transmit last**, and only after legal checks (US Part 97 / ID, no unattended TX, explicit operator control, SWL default on the remote client). No remote TX unless Edmund later decides to offer it.

## 11. Primary sources

- WSJT-X User Guide (UDP Server, sample WAVs, 48 kHz audio): https://wsjtx.github.io/wsjtx/guide-full.html
- WSJT-X `NetworkMessage.hpp`: https://sourceforge.net/p/wsjt/wsjtx/ci/master/tree/Network/NetworkMessage.hpp
- Official FT8 sample WAVs: https://sourceforge.net/projects/wsjt/files/samples/FT8/
- `wsjtx(1)` `--rig-name`: https://manpages.debian.org/unstable/wsjtx/wsjtx.1.en.html
- WS (WSJT-X Improved): https://wsjt-x-improved.sourceforge.io/
- fldigi XML-RPC: https://www.w1hkj.org/FldigiHelp/xmlrpc_control_page.html
- JS8Call User Guide (API over UDP/TCP): http://js8call.com/downloads/JS8Call_User_Guide.pdf
- JS8Call API (RX.ACTIVITY / RX.DIRECTED, port 2242): https://js8call.com/JS8Call-improved/d7/d15/md_docs_2API.html
- SoapySDR: https://github.com/pothosware/SoapySDR/wiki
- rtl_tcp (osmocom): https://osmocom.org/projects/rtl-sdr/wiki
- PipeWire null sink: https://docs.pipewire.org/page_pulse_module_null_sink.html
- GNU Radio Soapy Source / Frequency Xlating FIR Filter: https://wiki.gnuradio.org/index.php/Soapy , https://wiki.gnuradio.org/index.php/Frequency_Xlating_FIR_Filter
- Icom IC-7760 USB I/Q Package (Windows, v1.00): https://www.icomjapan.com/support/firmware_driver/4190/
- Icom IC-7760 I/Q Output Reference Guide: https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_I_Q_Supp_0.pdf
- Icom IC-7300 Full Manual (ACC/USB Output Select = AF or 12 kHz IF): https://www.icomeurope.com/wp-content/uploads/2023/04/IC-7300_ENG_IM_Advanced_11a_web.pdf
- Xiegu G90 official manual v5 (I/Q 3.5 mm 3-wire jack only): https://radioddity.s3.amazonaws.com/Radioddity_G90_User_Manual_V5_June_2025.pdf
