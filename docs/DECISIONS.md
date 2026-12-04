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

M1 and M0 use the existing session-owned jt9 subprocess and pass local 12 kHz PCM WAV slots through a private working directory. This deliberately replaces SPEC-v1's GUI/null-sink/UDP pipeline for now. It removes display, audio-device and wall-clock playback dependencies from deterministic FT8 tests. The receive-only UDP Decode parser and timed audio blocks are seams for later decoder work, not an active network collector.

For the later WS, JS8Call and fldigi GUI path, Linux uses a PipeWire or Pulse-compatible named null sink and its monitor. Edmund chose Faderust Cable (MIT) for Windows. Signed-driver installation, Secure Boot and decoder input routing still need qualification in M3. WASAPI loopback alone does not create a recording endpoint for an unmodified decoder GUI. Closed-source VB-CABLE is not the chosen path.

### Decoder lookup and package profiles

The desktop resolves jt9 from its bundled decoder resources first, then searches PATH, then standard installation locations (including `/usr/local/bin`, `/usr/bin`, the WS registry values and WS/WSJT-X default locations on Windows), then checks an optional absolute custom fallback path. The selected executable is reported. An existing decoder that fails to start is an error, not a reason to silently try another decoder. The CLI keeps its original explicit `--jt9` behavior.

- Native Arch: system wsjtx supplies jt9. Build the pinned AUR qt5-websockets and wsjtx recipes before the native TDIGI package. The package enables the native SoapySDR adapter and installs the RTL module. The `tdigi-arch-x86_64` workflow artifact includes the package, PKGBUILD and exact source archive.
- Linux Debian package: Ubuntu 24.04 build and installed-package smoke with native SoapySDR, system GTK/WebKitGTK and wsjtx dependencies, no bundled native libraries or decoder. Tauri 2.13 automatically adds a prebuilt GStreamer asset media plugin; M0 does not use it, so the package recipe removes it and rejects any other bundled ELF besides TDIGI before installation and upload. The separate AppImage uses the portable file/rtl_tcp profile.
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
