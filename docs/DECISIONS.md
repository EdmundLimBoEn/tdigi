# Desktop decisions

- **Platforms:** Windows and Linux only; no macOS. Edserve is a build machine, not a deployed host.
- **Product:** Tauri with a Rust IQ core when the desktop shell arrives. Existing HTML mockups inform that shell. M1 is a portable core library and thin terminal CLI; no Tauri, HTTP/WebSocket server or daemon.
- **M1 decoder:** Session-owned jt9 subprocess reads local 12 kHz PCM WAV slots and returns records. This is an intentional staging change from SPEC-v1’s GUI/null-sink/UDP pipeline: it removes device, display, and wall-clock playback dependencies from deterministic CI. The tested, receive-only UDP Decode parser and timed audio blocks are M2 seams, not an active network collector. M2 restores the GUI/48 kHz virtual-audio/UDP path.
- **M2 audio:** Linux PipeWire/Pulse-compatible named null sink and its monitor. Windows needs a virtual playback/recording endpoint pair. VB-CABLE is closed-source donationware, not approved under the FOSS rule; Faderust Cable (MIT) with usbip-win2 is an experimental FOSS candidate awaiting a signed-driver/Secure Boot and WS input test. Synchronous Audio Router (GPLv3) is another candidate with ASIO host/signing overhead. WASAPI loopback alone is not a recording endpoint for the unmodified GUI.
- **CI:** ubuntu-latest and windows-latest, native Rust build, lint, unit tests and external decode replay. No physical RF or desktop audio routing in CI.
- **License boundary:** All GPL components run separately: jt9 and test-only ft8sim through files/stdout, rtl_tcp through TCP (librtlsdr links in that program only). Future WS, JS8Call, fldigi and GNU Radio are external processes only. No soapysdr crate, librtlsdr FFI, or in-process SoapyRTLSDR plugin (would load GPL librtlsdr); any linked feature or bundled binary needs separate licensing review under CC BY-NC. Do not redistribute the official sample WAV until permission is established.


## Edmund's preferences (recorded, not started in M1)

- TDIGI should be FOSS: “build our own if we have to.”
- Ship a GitHub Release installer someone else can download and run.
- Eventually support built-in RTL-SDR and other SDR devices in the vein of SDR++.

[docs/SPEC.md](SPEC.md) is the current product spec; [docs/SPEC-v1.md](SPEC-v1.md) is historical.

## Conflicts with docs/SPEC.md (pending Edmund, not resolved)

1. **Platforms:** Edmund chose Windows + Linux only, no macOS; SPEC.md §3 #1 recommends macOS + Windows first-class, Linux best-effort. M1 stays Windows + Linux.
2. **Licence:** The repository is CC BY-NC 4.0, which is not an OSI/FSF free licence; SPEC.md §3 #5 recommends GPL-3.0-or-later, and Edmund wants FOSS. No relicensing in M1.
3. **Closed/paid pieces:** SPEC.md §3 #4 recommends allowing FTDI D3XX and VB-Cable. Edmund wants FOSS / build our own; M1 dependencies stay FOSS-only. Windows virtual audio (Faderust vs building our own vs other) is pending; VB-Cable has not been chosen.
4. **M1 fixture:** SPEC.md M1 calls for the official WSJT-X sample WAV golden list with at least 90% recovery and SNR within 2 dB. M1 retains in-tree ft8sim-generated fixtures because WAV redistribution permission is unconfirmed.
5. **Example frequencies/input:** SPEC.md sample config uses 28.074 MHz and Soapy; M1 live defaults stay 20 m / 14.074 MHz via rtl_tcp per kevin, with 40 m fallback.
6. **Milestone scope:** M0, Tauri, signing and macOS CI are out of scope; M1 remains Rust core + CLI.
7. **TX:** TX, on-air call and Singapore vs US rules remain later decisions (M11+); M1 has no TX paths.

All SPEC.md section 3 decisions remain pending Edmund's confirmation where they conflict with these preferences. The Unix SIGCHLD residual documented in PR #1 is accepted for later work; M1 does not add pidfd signalling or a reaping supervisor.
