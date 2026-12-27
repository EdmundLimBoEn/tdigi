# Radio and SDR interface research

Research snapshot: 2026-12-09. This is a candidate list, not a claim of TDIGI support or an exhaustive list of radios. A radio with an internal SDR or a spectrum display does not necessarily export I/Q. A CAT connection controls a radio but does not provide samples. A stereo audio codec is not necessarily an I/Q stream. Rates below are complex samples per second unless stated otherwise.

TDIGI currently receives IQ from files, `rtl_tcp`, KiwiSDR, Web-888, [SmartSDR (experimental)](#flexradio-smartsdr), [TCI](#tci-websocket), and SoapySDR when the optional feature is enabled. Linux desktop packages and the Apple Silicon macOS app enable Soapy (macOS needs Homebrew `soapysdr` plus your receiver's module, such as `soapyrtlsdr`; see [macOS SoapySDR](MACOS-SOAPY.md)). The [Windows installer](../.github/workflows/desktop.yml) includes the runtime and CLI. See [Windows SoapySDR](#windows-soapysdr) for driver setup. See [WebSDR inputs](WEBSDR.md), [the WebSDR source](../crates/tdigi-core/src/source/kiwi.rs), and [the Soapy source](../crates/tdigi-core/src/source/soapy.rs). KiwiSDR has been tested on public receivers. Web-888 hardware verification is pending.

## Windows SoapySDR

The x64 installer includes SoapySDR 0.8.1 (BSL-1.0) and both TDIGI executables. **Install your receiver module and its dependencies separately.** Use free, GPL-compatible x64 MSVC builds for ABI 0.8. The installer does not change USB drivers or ship third-party receiver binaries. SDRplay’s closed SDK and Icom’s closed Windows USB I/Q DLL are excluded.

| Receiver | Soapy module | Native library |
| --- | --- | --- |
| RTL-SDR | SoapyRTLSDR | librtlsdr |
| Airspy R2 | SoapyAirspy | libairspy |
| HackRF | SoapyHackRF | libhackrf |
| LimeSDR | SoapyLMS7 | LimeSuite |
| PlutoSDR | SoapyPlutoSDR | libiio and libad9361 |

For a complete installation, set `SOAPY_SDR_ROOT` to the directory containing `bin\SoapySDR.dll` and `lib\SoapySDR\modules0.8`. Add its `bin` directory to `PATH` for driver dependencies. Without an explicit root, TDIGI prefers a runtime with a matching module directory, checking the bundle then absolute directories on `PATH`. Otherwise it uses the bundled DLL first. To use the bundled runtime with standalone modules, point `SOAPY_SDR_PLUGIN_PATH` at trusted module directories separated by semicolons and keep driver DLLs on `PATH`. Soapy loads plugins as native code. Use directories containing only the open-source modules you intend to load.

Restart TDIGI and scan for receivers. From PowerShell in the installation directory, run `.\tdigi.exe --soapy-diagnostics` or `.\tdigi-desktop.exe --soapy-diagnostics | Out-String`. Both report the ABI, search paths, module load errors and devices. “No modules found” means check the plugin installation. A loaded module with no devices means check USB access, driver selection and whether another program owns the radio. A missing or incompatible runtime leaves other inputs available. Builds from source need the SDK’s `bin` on `PATH`, sibling `include` and `lib` directories, and `--features soapy`.

The installer test uses a simulated receiver. Physical Windows reception remains unverified for all five families. The receive-only and sample-rate limits below still apply.

## Reading the matrix

- `UNVERIFIED` means the cited sources reviewed did not establish the particular claim. It does not mean the feature is absent. Where a rate is missing, the output rate or the relation between ADC rate and host stream needs a primary source.
- `H`, `S`, `T`, and other library abbreviations point to the licence and platform audit below. A library listed for CAT is not necessarily an I/Q driver. Hardware support and transmit commands require model-specific testing.
- `L/W/M` means Linux, Windows, and macOS are plausible client platforms through the named cross-platform adapter, not that TDIGI or the device driver has been tested on all three. `UNVERIFIED` platform qualifications identify missing model or driver evidence. Windows serial and USB driver installations are separate from a radio's firmware.
- P0 = day-one target or shared foundation, P1 = near-term candidate, P2 = later or hardware-dependent, P3 = blocked or research candidate. Reasons are for TDIGI's next work, not rankings of radio quality. Multi-band entries describe hardware capability or candidates, not existing TDIGI support.

## Transceivers

| Radio and primary source | Interface, protocol, RX I/Q and rate | TX path and control | Driver, platform and priority | Simultaneous multi-band / multi-receiver decode |
| --- | --- | --- | --- | --- |
| [Icom IC-7760](radios/IC-7760.md) | Controller USB audio/CI-V, deck LAN and dedicated USB 3 I/Q. One Main or Sub I/Q stream at 1.92 Msample/s, 1.66 MHz bandwidth. | USB or LAN audio plus CI-V PTT. I/Q TX **UNVERIFIED**. | H serial model 3092; network model 3099 is Hamlib master 5.x. Icom Windows USB I/Q package; other platforms and licence clearance **UNVERIFIED**. **P0: Edmund's day-one test rig.** | **Yes, radio:** independent Main/Sub on different bands, headphone Main/Sub can be separated. USB and LAN stereo channel mapping **UNVERIFIED**; one I/Q stream selects Main or Sub. [Details](radios/IC-7760.md#hardware-and-signal-paths). |
| Icom IC-7300, [USB settings](https://www.icomjapan.com/support/manual/2574/) | USB audio and serial. Exported RX I/Q and rate **UNVERIFIED**; need an Icom I/Q-port specification. The USB codec is not proof of I/Q. | USB audio plus CI-V PTT is the intended digital-mode path; confirm data-mode routing against the manual. I/Q TX **UNVERIFIED**. | H; L/W/M, model-specific audio/serial setup **UNVERIFIED**; Windows [Icom USB driver](https://www.icomjapan.com/support/firmware_driver/1974/). P1: common CAT plus audio test target. | Separate simultaneously tunable host streams **UNVERIFIED**. |
| Icom [IC-7610](https://www.icomjapan.com/lineup/products/IC-7610/) | USB audio and serial plus separate USB 2 I/Q port. RX I/Q yes, firmware 1.20+; rate **UNVERIFIED**, see [I/Q port guide](https://www.icomjapan.com/support/manual/1792/) and [Icom package](https://www.icomjapan.com/support/firmware_driver/1956/). | USB audio plus [CI-V](https://www.icomjapan.com/support/manual/1745/) PTT; TX I/Q **UNVERIFIED**. LAN remote audio/control also exists. | H for CAT; vendor I/Q package for HDSDR, Windows. Linux/macOS I/Q driver **UNVERIFIED**. P2: a real I/Q port, but its driver and licence constrain portability. | **Yes, radio:** two independent receivers on different bands. Separate host audio/I/Q channels and routing **UNVERIFIED**; [Hamlib](https://github.com/Hamlib/Hamlib/blob/master/rigs/icom/ICOM.md) describes stereo LAN for dual receivers generally. |
| Icom [IC-705](https://www.icomjapan.com/lineup/products/IC-705/) | USB audio, serial, Wi-Fi. RX I/Q export and rate **UNVERIFIED**; Icom describes USB as COM plus audio. | USB audio and [CI-V](https://www.icomjapan.com/support/manual/3064/) PTT; I/Q TX **UNVERIFIED**. | H; L/W/M candidate, individual audio/serial support **UNVERIFIED**; [Windows USB driver](https://www.icomjapan.com/support/firmware_driver/4768/). P1: [native CI-V control](#ic-705-native-control) tested in simulation. Audio and hardware checks pending. | Independent simultaneous band streams **UNVERIFIED**. |
| Icom [IC-9700](https://www.icomjapan.com/lineup/products/IC-9700/) | USB audio/serial and LAN. RX I/Q export and rate **UNVERIFIED**; scope output is not evidence of streamed I/Q. | Audio plus [CI-V](https://www.icomjapan.com/support/manual/2161/) PTT; I/Q TX **UNVERIFIED**. | H; L/W/M candidate, device audio support **UNVERIFIED**; [Windows USB driver](https://www.icomjapan.com/support/firmware_driver/1974/). P1: VHF/UHF CAT and audio. | **Yes, radio:** simultaneous reception on two bands; [Hamlib network guide](https://github.com/Hamlib/Hamlib/blob/master/rigs/icom/ICOM.md) documents stereo dual-receiver streaming. USB mapping **UNVERIFIED**. |
| Icom [IC-905](https://www.icomjapan.com/lineup/products/IC-905/) | USB-C and remote control. RX I/Q export/rate and host audio routing **UNVERIFIED**; the 50 MHz scope is a display span. | Audio TX route **UNVERIFIED**; [CI-V](https://www.icomjapan.com/support/manual/3792/) and PTT capability require model test. | H; L/W/M candidate, device support **UNVERIFIED**; [Windows USB driver](https://www.icomjapan.com/support/firmware_driver/4768/). P2: microwave rig, fewer likely testers. | Independent host streams on separate bands **UNVERIFIED**. |
| Kenwood [TS-890S](https://www.kenwood.com/usa/com/amateur/ts-890s/) | USB/serial and network controls; exact host I/Q output/rate **UNVERIFIED**. [Manuals](https://www.kenwood.com/usa/com/amateur/ts-890s/support.html). | Audio plus Kenwood CAT/PTT is the candidate; exact USB data routing and I/Q TX **UNVERIFIED**. | H; L/W/M candidate; per-OS driver and audio support **UNVERIFIED**. P1: supported CAT rig. | Independent simultaneous band streams **UNVERIFIED**. |
| Kenwood [TS-990S](https://www.kenwood.com/usa/com/amateur/ts-990s/) | USB/serial and LAN; dual receivers. Host RX I/Q output/rate **UNVERIFIED**. | Audio plus Kenwood CAT/PTT candidate; exact routing and I/Q TX **UNVERIFIED**. | H; L/W/M candidate; per-OS driver and audio support **UNVERIFIED**. P2: validate actual PC interfaces first. | **Yes, radio:** simultaneous different-band dual reception; independent host audio routes **UNVERIFIED**. |
| Yaesu [FTDX10](https://www.yaesu.com/product-detail.aspx?Model=FTDX10&CatName=HF%20Transceivers%2FAmplifiers) | USB/serial CAT and audio candidate; host I/Q output/rate **UNVERIFIED**. [CAT reference](https://www.yaesu.com/Files/4CB893D7-1018-01AF-FA97E9E9AD48B50C/FTDX10_CAT_OM_ENG_2308-F.pdf). | Audio plus CAT PTT candidate; TX routing **UNVERIFIED**. | H; L/W/M candidate, vendor driver requirements **UNVERIFIED**. P1: existing CAT backend. | Independent simultaneous band streams **UNVERIFIED**. |
| Yaesu FTDX101D/MP | USB/serial CAT and audio candidate; host I/Q output/rate **UNVERIFIED**. [Hamlib lists both](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios); manufacturer interface manual **UNVERIFIED**. | Audio plus CAT PTT candidate; TX routing **UNVERIFIED**. | H; L/W/M candidate, vendor driver requirements **UNVERIFIED**. P2: shared CAT path, verify audio per model. | Independent receiver and host audio routing **UNVERIFIED**. |
| Yaesu FT-710 | USB/serial CAT and audio candidate; host I/Q output/rate **UNVERIFIED**. [Hamlib model list](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios); manufacturer interface manual **UNVERIFIED**. | Audio plus CAT PTT candidate; TX routing **UNVERIFIED**. | H; L/W/M candidate, vendor driver requirements **UNVERIFIED**. P1: supported CAT model. | Independent simultaneous band streams **UNVERIFIED**. |
| Elecraft K4 | Ethernet and USB/RS232 CAT. [Programmer's reference C10](https://ftp.elecraft.com/K4/Manuals%20Downloads/K4%20Programmer%27s%20Reference%20rev%20C10/K4ProgrammersReferencerev.C10.html) describes network I/Q and RX/TX audio, with stream protocol details available on request. Actual current firmware I/Q availability, rate and remote access **UNVERIFIED**. | LAN or USB audio plus CAT/PTT candidate; I/Q TX **UNVERIFIED**. | H; L/W/M candidate, vendor remote software/driver requirements **UNVERIFIED**. P2: request stream specification and confirm firmware. | **Candidate:** reference describes main/sub receive audio streams; different-band stream availability depends on installed receiver and firmware, **UNVERIFIED**. |
| Elecraft KX3 | I/Q output jack to an external stereo sound interface is a candidate. RX I/Q jack mode and capture rate **UNVERIFIED** pending [Elecraft manual](https://elecraft.com/pages/kx3-high-perofrmance-portable-transceiver-manuals); rate depends on sound interface. Serial CAT: [Hamlib model list](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios). | Analog audio plus CAT/PTT candidate; exact cables and TX I/Q **UNVERIFIED**. | H; L/W/M candidate with separate sound interface; vendor driver requirements **UNVERIFIED**. P2: portable I/Q candidate needs jack documentation. | One captured I/Q span could contain multiple slices; span and different-band capability **UNVERIFIED**. |
| [FlexRadio FLEX-6000 / FLEX-8000](#flexradio-smartsdr) | SmartSDR LAN TCP control and UDP VITA-49. DAX IQ at 24, 48, 96 or 192 ksample/s, or stereo DAX audio at 48 kHz. | Desktop guarded DAX audio and CAT PTT, no TX IQ. | Experimental native Rust client. Linux loopback tests only. Model and firmware compatibility **UNVERIFIED**. | One DAX stream per receive session. Multiple local decode slices within one IQ span. |
| Apache Labs ANAN / OpenHPSDR | Ethernet; [protocol 1](https://github.com/TAPR/OpenHPSDR-Firmware/tree/master/Protocol%201/Documentation) and [protocol 2](https://github.com/TAPR/OpenHPSDR-Firmware/tree/master/Protocol%202) vary by firmware. RX I/Q yes; rates **UNVERIFIED per model/firmware**. | Network TX I/Q and control candidate; confirm model-specific framing, enable and watchdog. T can provide CAT through its own server. | T; L/W/M native protocol client candidate, T is Windows; exact per-model support **UNVERIFIED**. P2: shared protocol after HL2, not interchangeable firmware. | Multiple DDC receivers are a protocol candidate; model, firmware and supported frequency limits **UNVERIFIED**. |
| Apache Labs [ANAN-G2 / Saturn](https://apache-labs.com/product-detail/anan-g2-hf-6m-100w-ultra-high-performance-sdr-without-lcd-display) | Ethernet and onboard host; G2 network mode and host I/Q rates **UNVERIFIED** against the [G2 manual](https://apache-labs.com/). | I/Q TX, CAT/PTT, and network protocol version **UNVERIFIED** for the installed software. | T is an existing application candidate, H for CAT where supported; host OS/client support **UNVERIFIED**. P3: establish Saturn transport and firmware before coding. | Multiple independent DDC streams and host protocol **UNVERIFIED** for Saturn. |
| [Hermes-Lite 2](https://github.com/softerhardware/Hermes-Lite2/wiki/Protocol) | Ethernet UDP, modified OpenHPSDR protocol 1. RX I/Q yes; protocol rate field 48, 96, 192, 384 ksample/s, subject to firmware and receiver count. Wideband ADC blocks are discontinuous, not a continuous I/Q stream. | Host TX I/Q and MOX, frequency and drive via protocol. The hardware watchdog requires recurring commands; keep it enabled. | T is an existing client example; native Rust protocol client candidate; L/W/M **UNVERIFIED** as a TDIGI implementation. P1: documented, accessible network RX then TX. | **Yes:** multiple independent DDC frequencies and receiver count in protocol; capacity depends on gateware and rate. |
| Expert Electronics SunSDR2 and MB1 | ExpertSDR3 exposes [TCI](https://github.com/ExpertSDR3/TCI) over WebSocket, with RX I/Q. Rates and MB1/2 hardware transport **UNVERIFIED** per version. | TCI TX audio plus control; TX I/Q **UNVERIFIED**. | TCI spec `TCI`, T where its server implements the needed version. ExpertSDR3 is vendor software; install and platform/redistribution terms **UNVERIFIED**. TDIGI has a [TCI client](#tci-websocket) tested with a mock server. Hardware checks pending. | TCI receiver streams are a candidate; independent simultaneous bands and model counts **UNVERIFIED**. |
| Xiegu X6100 | CAT, audio and I/Q interfaces/rates **UNVERIFIED** against manufacturer documentation; [Hamlib lists the model](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios). | Audio plus CAT/PTT candidate; exact port and TX I/Q **UNVERIFIED**. | H; L/W/M candidate, driver requirements **UNVERIFIED**. P2: useful portable, verify interface. | Independent simultaneous band streams **UNVERIFIED**. |
| Xiegu G90 | Serial CAT; host I/Q output/rate **UNVERIFIED** pending manufacturer documentation. [Hamlib lists G90](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios). | Audio plus CAT/PTT candidate; exact connector and TX I/Q **UNVERIFIED**. | H; L/W/M candidate, external audio hardware/driver requirements **UNVERIFIED**. P2: CAT first; do not promise I/Q. | Independent simultaneous band streams **UNVERIFIED**. |

## Receivers and general interfaces

| Receiver or interface and primary source | Interface, protocol, RX I/Q and rate | TX path and control | Driver, platform and priority | Simultaneous multi-band / multi-receiver decode |
| --- | --- | --- | --- | --- |
| [RTL-SDR](https://github.com/rtlsdrblog/rtl-sdr-blog) | USB or `rtl_tcp` over TCP. RX I/Q yes; [driver rate checks](https://github.com/rtlsdrblog/rtl-sdr-blog/blob/master/src/librtlsdr.c) allow >225 to 300 ksample/s and >900 ksample/s to 3.2 Msample/s; sustained loss-free rate varies. | RX only; tuning through RTL driver or Soapy, no CAT PTT. | S + RTL, or `rtl_tcp`; L/W/M driver candidates, device USB permissions/Windows driver install vary. P0: existing receive baseline. | Multiple slices inside one contiguous span; distant bands need multiple devices or another source. |
| [Airspy R2](https://airspy.com/airspy-r2/) | USB RX I/Q, 10 Msample/s; 2.5 Msample/s experimental. | RX only; device API tuning, no CAT PTT. | S + AIR; vendor says L/W/M; plugin install required. P1: extend existing Soapy receiver coverage. | Multiple slices inside one span; HF needs a converter. TDIGI's 3.2 Msample/s rate ceiling limits usable host span. |
| [Airspy Mini](https://airspy.com/airspy-mini/) | USB RX I/Q, 3, 6, 10 Msample/s as listed by vendor. | RX only; device API tuning. | S + AIR; vendor says L/W/M; plugin install required. P1: same family as R2. | Multiple slices inside one span; TDIGI's 3.2 Msample/s limit applies. |
| [Airspy HF+ Discovery](https://airspy.com/airspy-hf-discovery/) | USB RX I/Q, vendor specifies 1.475 Msample/s; other HF+ models/rates **UNVERIFIED**. | RX only; device API tuning. | S + AIRHF; vendor says L/W/M; plugin install required. P1: useful HF receiver. | Multiple slices inside one HF or VHF span; distant bands need another source. |
| SDRplay RSP family | USB RX I/Q via [hardware API](https://www.sdrplay.com/hardware-api/); rates **UNVERIFIED by model**, RSPduo dual tuner mode 62.5 ksample/s to 2 Msample/s in [SPlay](https://github.com/pothosware/SoapySDRPlay3). | RX only; API tuning. nRSP-ST uses a separate WebSocket API. | S + SPlay + proprietary SDRplay API; L/W/M downloads, Linux vendor-tested Ubuntu LTS through 24.04. User installs API; see licence caveat below. P3: closed dependency conflicts with v1 policy. | RSPduo has two tuner channels via [SPlay](https://github.com/pothosware/SoapySDRPlay3); simultaneous distant-band limits **UNVERIFIED**. One channel supports in-span slices. |
| [HackRF One](https://greatscottgadgets.com/hackrf/one/) | USB, half-duplex RX I/Q up to 20 Msample/s. | TX I/Q, not an audio/CAT radio; tuning/gain and TX activation via device API. | S + HACK; L/W/M candidate, OS USB driver specifics **UNVERIFIED**. P2: useful TX experiment with external filtering. | Multiple slices within one span; TDIGI's 3.2 Msample/s limit applies. |
| [LimeSDR-USB](https://wiki.myriadrf.org/LimeSDR-USB) | USB 3 RX I/Q; device advertises 61.44 MHz bandwidth, not a host sample-rate guarantee. Supported host rates **UNVERIFIED**. | TX I/Q; device API tuning/gain. | S + LIME; L/W/M, Windows USB driver required according to board docs. P2: TX-capable Soapy device. | Two RX channels and in-span slices; independent LO/band limits **UNVERIFIED**. TDIGI's 3.2 Msample/s limit applies per source. |
| [ADALM-PlutoSDR](https://wiki.analog.com/university/tools/pluto) | USB, optionally network; full-duplex RX I/Q. ADC/interface supports up to 61.44 Msample/s and 20 MHz bandwidth; sustained host rates **UNVERIFIED**. | TX I/Q via libiio/Soapy, no CAT PTT. | S + PLUTO; L/W/M per ADI. Install libiio, libad9361 and plugin; Windows USB driver requirements **UNVERIFIED**. P2: TX-capable test device, stock RF range starts at 325 MHz. | One RX channel permits in-span slices; TDIGI's 3.2 Msample/s limit applies. Stock range excludes HF. |
| [KiwiSDR](https://github.com/jks-prv/Beagle_SDR_GPS) | WebSocket `SND` RX I/Q. Standard rates include 12, 20.25 and 24 ksample/s, depending on firmware. See [protocol research](WEBSDR.md#kiwisdr). | RX only; WebSocket tuning, no CAT/PTT. | TDIGI's [KiwiIqSource](../crates/tdigi-core/src/source/kiwi.rs) is GPL-3.0-or-later; server licence is KIWI. One I/Q channel, no wideband or camping. L/W builds include the source; live FT8 and FT4 verified on KiwiSDR v1.902. | Server has multiple independent user channels; TDIGI deliberately uses one socket with multiple local slices per session. Do not infer permission to consume multiple slots. |
| [Web-888](https://github.com/RaspSDR/server) | Kiwi-compatible WebSocket `SND` RX I/Q. Server configurations advertise 12, 24, 36 or 48 ksample/s; actual rate can vary with firmware. See [protocol research](WEBSDR.md#web-888). | RX only in TDIGI; WebSocket tuning. Hardware CAT **UNVERIFIED**. | Same TDIGI `KiwiIqSource`, GPL-3.0-or-later; server licence **UNVERIFIED**, see [licence notes](WEBSDR.md#licences). L/W builds include the source; public receiver testing pending. P1: validate the existing input with Web-888 firmware. | Server has multiple receiver slots; TDIGI uses one socket with multiple local slices per session. Slot count is firmware-dependent. |
| [SoapySDR](https://github.com/pothosware/SoapySDR/wiki) | Plugin API for USB or remote SDRs. RX I/Q and rate depend on device and module. | Some modules expose TX I/Q; API is not CAT or PTT for conventional audio rigs. | S; L/W/M library, each device plugin and its dependencies installed separately. P0: TDIGI enables RX in Linux, macOS and Windows packages. Windows hardware verification is pending. | Depends on hardware, RX channels, shared LOs and span; Soapy alone does not guarantee independent bands. |
| [Hamlib / rigctld](https://github.com/Hamlib/Hamlib) | Serial, USB serial or TCP control; released rigctld interface provides control, not a general sample path. [Rigctld protocol](https://github.com/Hamlib/Hamlib/wiki/Documentation). | CAT/PTT where supported, requires separate audio or I/Q path. | CAT adapter built and tested against mocks and Hamlib 4.5.5's dummy rig. Not connected to the desktop or tested with radio hardware. [Details](RIGCTLD.md). | CAT alone cannot decode. Unreleased Hamlib 5 network streaming is model-dependent; [network guide](https://github.com/Hamlib/Hamlib/blob/master/rigs/icom/ICOM.md) documents stereo dual-receiver audio. |
| [flrig](https://github.com/w1hkj/flrig) | XML-RPC over TCP to a separately running rig controller; no I/Q or sample rate. [Server source](https://github.com/w1hkj/flrig/blob/master/src/server/xml_server.cxx). | CAT/PTT where model supports it, separate audio path required. | F; [flrig CAT and PTT](#flrig-cat-and-ptt) implemented with mock tests. Live daemon and hardware tests pending. | Control only; multi-band decode needs separate sample paths. |
| [TCI](https://github.com/ExpertSDR3/TCI) | WebSocket over TCP; optional RX I/Q and audio. Exact rates and features depend on server/version. | TX audio and CAT-like control; TX I/Q support **UNVERIFIED**. ExpertSDR3 is a server; [Thetis](https://github.com/ramdor/Thetis) also describes TCI I/Q/audio. | TCI spec, T application; [TDIGI client](#tci-websocket) tested against a local protocol mock. Server OS and capabilities vary. | Receiver count, independent frequencies and per-stream support **UNVERIFIED** for each TCI server. |

## Libraries and licence audit

The licence conclusions below concern the identified files and versions, not every transitive dependency. `Yes` means compatible with GPL-3.0-or-later when its applicable conditions are met. A repository's `COPYING` text alone does not establish whether a particular file is `-only` or `-or-later`; inspect file notices. Rust candidates are listed before C/C++ candidates. Soapy plugins are not automatically covered by the core library's licence.

| Key | Candidate, licence evidence and GPL-3 compatibility | Use and platform notes |
| --- | --- | --- |
| S | Rust [`soapysdr`](https://github.com/kevinmehall/rust-soapysdr), [Apache-2.0](https://github.com/kevinmehall/rust-soapysdr/blob/master/LICENSE) or [BSL-1.0](https://github.com/kevinmehall/rust-soapysdr/blob/master/LICENSE-BSL), **yes**. C/C++ [SoapySDR BSL-1.0](https://github.com/pothosware/SoapySDR/blob/master/LICENSE_1_0.txt), **yes**. | [Rust build instructions](https://github.com/kevinmehall/rust-soapysdr) list L/W/M and separately installed native library/plugins. TDIGI uses the optional Rust crate. |
| H | C [Hamlib LGPL-2.1-or-later](https://github.com/Hamlib/Hamlib/blob/master/COPYING.LIB), confirmed by [source notice](https://github.com/Hamlib/Hamlib/blob/master/src/rig.c), **yes**. Check daemon and backend notices separately when bundling. | FFI or `rigctld` subprocess/TCP; [model list](https://github.com/Hamlib/Hamlib/wiki/Supported-Radios) and [README](https://github.com/Hamlib/Hamlib) document control and platform builds. Rust client can speak TCP without linking. LGPL distribution conditions still apply. |
| F | C++ flrig includes [GPL-2.0 text](https://github.com/w1hkj/flrig/blob/master/COPYING), while [main.cxx says GPL-3.0-or-later](https://github.com/w1hkj/flrig/blob/master/src/main.cxx), **yes** for that file. Project-wide grant and compatibility **UNVERIFIED**. | Independent XML-RPC process; resolve the licence-text/notice mismatch and audit other files if bundled. |
| RTL | C [SoapyRTLSDR MIT](https://github.com/pothosware/SoapyRTLSDR/blob/master/LICENSE.txt), **yes**; RTL-SDR Blog [GPL-2 text](https://github.com/rtlsdrblog/rtl-sdr-blog/blob/master/COPYING) and [driver GPL-2.0-or-later notice](https://github.com/rtlsdrblog/rtl-sdr-blog/blob/master/src/librtlsdr.c), **yes** for that file. | Check the selected fork and all relevant files; do not infer the entire library licence from this one notice. |
| AIR / AIRHF | C++ [SoapyAirspy MIT](https://github.com/pothosware/SoapyAirspy/blob/master/LICENSE.txt) and [SoapyAirspyHF MIT](https://github.com/pothosware/SoapyAirspyHF/blob/master/LICENSE.txt), **yes**. AirspyHF includes [BSD-3-Clause](https://github.com/airspy/airspyhf/blob/master/LICENSE.BSD) and [GPL-2 text](https://github.com/airspy/airspyhf/blob/master/LICENSE.GPL-2.0): **UNVERIFIED** per-file library licence and compatibility; check selected build. Airspy R2 native library licence **UNVERIFIED**. | Plugins also require their native Airspy libraries. Do not bundle until their exact files are audited. |
| HACK | C++ [SoapyHackRF MIT](https://github.com/pothosware/SoapyHackRF/blob/master/LICENSE), **yes**. HackRF [GPL-2 text](https://github.com/greatscottgadgets/hackrf/blob/master/COPYING), **UNVERIFIED** whether the selected `libhackrf` files are GPL-2.0-only or later. | Check per-file notices and transitive dependencies before distribution. |
| LIME | [LimeSuite Apache-2.0](https://github.com/myriadrf/LimeSuite/blob/master/COPYING), **yes** for covered files. Individual SoapyLMS7 files and other dependencies **UNVERIFIED**. | SoapyLMS7 and LimeSuite native components; check notices for the selected release. |
| PLUTO | [SoapyPlutoSDR LGPL-2.1 text](https://github.com/pothosware/SoapyPlutoSDR/blob/master/LICENSE), **yes** for LGPL-2.1 under its linking terms; exact only/or-later grant **UNVERIFIED**. [libiio LGPL-2.1 text](https://github.com/analogdevicesinc/libiio/blob/main/COPYING.txt); file-specific grant and libad9361 **UNVERIFIED**. | [Plugin dependencies](https://github.com/pothosware/SoapyPlutoSDR) include libiio and libad9361. Audit selected versions before bundling. |
| SPlay | [SoapySDRPlay3 MIT](https://github.com/pothosware/SoapySDRPlay3/blob/master/LICENSE.txt), **yes**; [SDRplay API](https://www.sdrplay.com/hardware-api/) is a separately installed proprietary SDK, **not a GPL-compatible open-source library**. Exact SDK redistribution terms **UNVERIFIED**. | The [plugin](https://github.com/pothosware/SoapySDRPlay3) requires the vendor API/service. Its MIT licence does not relicense the API. |
| TCI | [TCI specification MIT](https://github.com/ExpertSDR3/TCI/blob/main/LICENSE), **yes** for the spec repository. | This is a protocol spec, not a client library or a grant for ExpertSDR3 binaries. |
| T | [Thetis GPL-2 text](https://github.com/ramdor/Thetis/blob/master/LICENSE); [example source GPL-2.0-or-later](https://github.com/ramdor/Thetis/blob/master/Project%20Files/Source/Console/console.cs), **yes** for that file. Project-wide compatibility **UNVERIFIED**, because [dual licensing](https://github.com/ramdor/Thetis/blob/master/LICENSE-DUAL-LICENSING) covers only one contributor's changes and other files retain their own terms. | Existing Windows application, not a general Rust driver. Do not copy code until every selected file and dependency is checked. |
| KIWI | [Kiwi server licence index](https://github.com/jks-prv/Beagle_SDR_GPS/blob/master/_LICENSE) explicitly says mixed per-directory and per-file terms. **UNVERIFIED** for a selected client implementation. | No blanket compatibility claim; do not copy server code without a file-level audit. |

GPL-2.0-only code cannot be incorporated into a GPL-3.0-or-later combined work; GPL-2.0-or-later permits choosing GPL-3. The presence of a GPL-2 licence text alone does not establish either grant. Independent programs communicating over a protocol require a separate combination analysis; a subprocess or dynamic load is not an automatic legal exemption.

For SDRplay, a user-installed SDK behind a separately installed Soapy module is a possible operational arrangement. It does **not** by itself establish that distributing a GPL executable designed to load that module and proprietary SDK is compliant, or that TDIGI's free-dependencies policy permits it. Do not bundle the SDK or advertise distribution clearance without checking its actual terms and the complete linkage/distribution arrangement. A truly independent service over a documented protocol is another design to evaluate, not an automatic exemption.

## flrig CAT and PTT

Start flrig separately, connect the radio and enable XML-RPC. Keep the unencrypted endpoint on loopback or a trusted network. In the desktop **USB audio / stereo IQ** picker choose **flrig XML-RPC** under **Follow dial and mode**. The default is `127.0.0.1:12345`. Enter a numeric IP and port to change it. Select the [sound card and channel](RIGCTLD.md#usb-audio-and-stereo-iq) separately.

The receive-only CLI accepts either form below. For YAML, enable just one of the two CAT settings in [the example](../examples/usb-audio-iq.yaml).

```sh
tdigi m1 live --source usb_audio --channel mono --flrig
tdigi m1 live --source usb_audio --channel iq --rate 48000 --flrig 127.0.0.1:12345
```

Tracking reads the active VFO and mode every half second. It follows USB and LSB, including USB-D and LSB-D, without retuning the radio. Unsupported modes or lost CAT stop reception. The core adapter can also set frequency, mode and split with readback. flrig may report a fallback frequency offline, so TDIGI checks for a connected transceiver with `rig.get_xcvr`. See [flrig's XML-RPC methods](https://github.com/w1hkj/flrig/blob/master/src/server/xml_server.cxx).

Desktop transmit has independent audio output and PTT settings. For flrig, set the following in the existing transmit section, using the same endpoint as RX. Omitting the address uses the default. Selecting CAT for RX alone never enables transmission.

```yaml
transmit:
  ptt:
    kind: flrig
    address: "127.0.0.1:12345"
```

Use a duplex audio device and zero decoder offset. Before keying, TDIGI checks that split is off and the dial matches the planned transmission. A missing or invalid split reply blocks keying. Key and release require PTT readback. Release sends PTT off before checking the connection. These calls share an operation deadline but cannot lock the radio against other changes. A timed-out command may have reached the radio. Check the radio directly if release is unconfirmed and use a hardware transmit timeout.

The client uses `httparse` and `roxmltree` (both MIT OR Apache-2.0). TDIGI neither links nor distributes flrig. Tests use a loopback HTTP server. Live flrig, audio routing and radio hardware remain unverified.

## FlexRadio SmartSDR

The experimental `smartsdr` driver targets FLEX-6000 and FLEX-8000 radios with
the modern SmartSDR LAN API. No Flex SDK, virtual sound card or additional
crate is required. No physical radio, firmware, timing or RF output has been
verified. Use a trusted IPv4 LAN. SmartLink, remote audio, reduced-bandwidth
DAX, automatic reconnect, power control, meters and direct IQ transmit are
outside this driver.

Run `tdigi smartsdr-discover` to listen for five seconds on UDP 4992. It
prints model and TCP address. If another client occupies that port, enter
the radio's numeric IPv4 address and TCP port directly. Allow inbound UDP
to the ephemeral port that TDIGI registers with the radio.

In desktop Settings select **FlexRadio SmartSDR (experimental)**. Enter the
sample rate, center frequency in Hz and driver settings as JSON. The same
settings work in a receive YAML source with `type: driver`, `driver: smartsdr`,
`rate`, `freq_hz` and a `settings` mapping.

- **IQ** — assign DAX IQ channel 1 to an existing panadapter in SmartSDR.
  Enter its actual center, choose 24000, 48000, 96000 or 192000 and use
  `{"address":"192.168.1.20:4992","channel":1}`. TDIGI requests the
  rate on that stream. The panadapter center determines IQ frequency.
  Moving a slice alone does not move that center.
- **Audio** — use 48000, offset zero and
  `{"address":"192.168.1.20:4992","audio":true,"slice":0,"channel":1,"mode":"DIGU"}`.
  Opening this source **changes the existing slice dial, mode and DAX assignment**.
  A reassignment can take a channel from another slice. Omit mode to retain
  USB or DIGU. These radio settings persist after disconnect. Stereo is
  mixed to mono. The optional `client_id` binds to an existing GUI client.
  Slice numbers start at zero and channels at one. Model limits vary.
- Both paths check status against the requested center. Stop and reopen
  after changing tuning or routing. Timing uses host arrival UTC. The
  four-bit VITA counter detects discontinuities modulo 16 and starts a new
  sample epoch. There is no packet reordering or retransmission.

Equivalent receive-only CLI examples use the default 48000 rate and zero
offset unless overridden. Use `--flex-client-id` for GUI binding.

```sh
tdigi m1 live --source smartsdr --endpoint 192.168.1.20:4992 --center 14074000 --rate 96000 --dax-channel 1 --offset 0
tdigi m1 live --source smartsdr --endpoint 192.168.1.20:4992 --center 14074000 --dax-audio --flex-slice 0 --flex-mode DIGU
```

**Desktop transmit** requires the audio source and a transmit-enabled desktop
build. In the existing settings file choose `transmit.ptt: {kind: smartsdr}`
(the `ptt` mapping under `transmit`). This path bypasses the local output device.
Keep transmit disabled during RX setup. Before any dummy-load test, configure
the radio timeout, select the same TX slice, disable XIT, enable DAX as the
transmit source and verify filters, power and frequency on the radio. The
existing callsign, band, manual arm, stop shortcut and watchdog checks
apply to FT8/FT4 via the desktop `tx_send` command. The current UI has arm
and stop buttons only. TDIGI opens a dedicated DAX TX stream, checks slice,
transmit frequency, DAX and interlock status before keying and paces stereo
float packets to UDP 4991. A successful UDP send cannot confirm playback.
If control is lost, verify release at the radio. No CLI transmit command.

Protocol references include FlexRadio's [TCP API](https://github.com/flexradio/smartsdr-api-docs/wiki/SmartSDR-TCPIP-API),
[discovery](https://github.com/flexradio/smartsdr-api-docs/wiki/Discovery-protocol),
[slice](https://github.com/flexradio/smartsdr-api-docs/wiki/TCPIP-slice),
[stream](https://github.com/flexradio/smartsdr-api-docs/wiki/TCPIP-stream) and
[interlock](https://github.com/flexradio/smartsdr-api-docs/wiki/TCPIP-xmit)
documentation. Wire details were cross-checked against
[xLib6000](https://github.com/K3TZR/xLib6000) and
[nDAX](https://github.com/kc2g-flex-tools/nDAX). No external source code
or libraries are bundled. Loopback tests cover protocol behavior only.

## IC-705 native control

`tdigi_core::radio::ic705::Ic705` implements `RigControl`, `ReceiverControl`
and `MeterControl`. It appears in `registry::control_manifests()` as `ic705`.
Use a micro-USB data cable and the radio's CI-V serial port (USB A).
With Icom's driver it is named `IC-705 Serial Port A (CI-V)`. The default
radio address is `A4` and TDIGI uses controller `E0`.
See [Icom's CI-V guide](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf)
and [USB and CI-V settings](https://www.icomeurope.com/wp-content/uploads/2024/06/IC-705_ENG_IM_Basic_7.pdf#page=69).

**Before opening the serial port**, check USB SEND, USB Keying (CW) and
USB Keying (RTTY) in the [radio's USB SEND/Keying settings](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf#page=9).
For control-only use, leave those assignments off. In particular, avoid
mapping transmit or keying to USB A's DTR or RTS. [Linux can briefly
assert DTR](https://docs.rs/serialport/4.10.1/src/serialport/lib.rs.html#404-411)
even when the application requests it off at open.

After checking those settings, close other CI-V programs and put the radio
in VFO receive mode. Set `CIV_PORT` to the serial port path. The example
uses [19,200 baud on the host](https://github.com/Hamlib/Hamlib/blob/ba5c3640c8b7873217517c6d4da6d0c1e0828883/rigs/icom/ic705.c#L317-L321).
The [IC-705 has no matching CI-V baud setting](https://www.icomeurope.com/wp-content/uploads/2022/12/RS-BA1_Ver2_ENG_IM_4.pdf#page=14)
to change on the radio. Compare the result with the front panel and leave
the VFO unchanged until all three read-only queries finish.

```sh
CIV_BAUD=19200
cargo run --locked -p tdigi-core --example ic705-read -- "$CIV_PORT" "$CIV_BAUD"
```

For a nondefault radio address, append its two hex digits without a
`0x` prefix. A successful read prints a line such as
`IC-705 selected VFO: 14074000 Hz USB DATA on FIL1`. The example sends
[the transceiver ID query](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf#page=6)
(`19 00`) first. It expects `A4` in the reply data even when the radio
uses a custom address. TDIGI follows [Hamlib's convention for a successful
ID reply](https://github.com/Hamlib/Hamlib/blob/ba5c3640c8b7873217517c6d4da6d0c1e0828883/rigs/icom/icom.c#L10392-L10411)
and compares the returned ID with the
[IC-705 default address](https://github.com/Hamlib/Hamlib/blob/ba5c3640c8b7873217517c6d4da6d0c1e0828883/rigs/icom/ic705.c#L173-L176).
Hamlib's generic lookup table at that revision omits the IC-705.
It then reads mode and frequency. A failed check exits without printing
a reading. No command changes the dial or requests PTT.

The mode and frequency are separate queries. If the radio announces a
conflicting change to the selected VFO while a read is in progress, the
driver returns an error. Read the settings again on the same connection.
Complete announcements remain available through `next_broadcast` up to
the queue limit. A missing terminator can hide a mode or dial announcement
inside another frame. The driver rejects that combined reading even if
the apparent announcement was actually payload. It does not extract a
second frame. Unannounced changes, including changes to the DATA flag,
can still go undetected.

In Rust, `new_verified` checks the reported model. Use `new` only if the
radio is already known and you need to skip the ID query.

```rust
use tdigi_core::radio::{ic705::{ADDRESS, Ic705}, icom::SerialTransport};

fn read_dial(port: &str, baud: u32) -> tdigi_core::Result<u64> {
    let serial = SerialTransport::open(port, baud)?;
    Ic705::new_verified(serial, ADDRESS)?.frequency()
}
```

- Dial and VFO commands support the [published USA, EUR and UK receive
  ranges](https://www.icomeurope.com/wp-content/uploads/2024/06/IC-705_ENG_IM_Basic_7.pdf#page=87)
  of 30,000–199,999,999 Hz and 400,000,000–470,000,000 Hz, inclusive.
  Receive performance varies within those ranges. These limits say
  nothing about permission to transmit.
- The receiver IDs `selected` and `unselected` follow the front-panel VFO
  selection. Either can be A or B. Only the selected VFO has meters. DATA
  uses `Off` and `Data1` for the radio's off/on flag. Enable DATA only
  for [LSB, USB, AM or FM](https://www.icomeurope.com/wp-content/uploads/2024/06/IC-705_ENG_IM_Basic_7.pdf#page=25).
  WFM is receive-only and uses [filter 1 at 200 kHz](https://www.icomfrance.com/uploads/files/produit/not-IC-705_ENG_Basic_3-en.pdf#page=38).
  Other modes accept filters 1, 2 or 3. With `set_receiver_mode`, supply
  both DATA and filter or omit both. Omitting both
  [turns DATA off and selects the mode's default filter](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf#page=27).
  In [DR mode](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf#page=27),
  the radio can reject commands for the unselected VFO with `FA`.
  Power and meter levels range from 0 to 255.
  The split flag cannot represent repeater duplex, so a duplex
  reply returns an error. State reads are separate transactions.
- Each command has one two-second deadline. Interrupted reads and short
  writes resume within that deadline without resending the command.
  A timed-out write
  may have reached the radio. Reconnect and resynchronize before reading back
  state after a timeout, collision, transport error or malformed reply
  to the active query. This includes an addressed reply with the matching
  command and subcommand that exceeds the 4,096-byte parser limit (addresses
  included). Acknowledgements (`FB`) and rejections (`FA`) must
  contain exactly one byte between the addresses and the terminator.
  A normal command rejection or duplex response leaves the connection usable.
- Before sending a command, the serial and TCP transports check for queued
  input. Completed frames enter the unsolicited queue, which retains the
  latest 256 frames. A continuous stream that prevents this check from
  finishing within 50 ms or half the remaining deadline, whichever is
  shorter, stops the command. Reconnect if this happens.
- A frame started before the command can finish afterward. If those new
  bytes alone also form a matching reply, the driver reports an ambiguous
  response and requires reconnection. This also applies if another frame
  starts after the command and its payload contains an addressed status or
  the full reply prefix for this query. The bus cannot distinguish payload
  bytes from a reply following a missing terminator, even in an oversized
  frame. CI-V has no transaction ID. A complete
  late reply arriving after the last input check may still look like a
  current reply. Use a dedicated controller address and a single client.
  Custom asynchronous transports must implement `Transport::buffered_bytes`.
- Linux tests use simulated byte streams, a pseudo-terminal and TCP loopback.
  Run `cargo test --locked -p tdigi-core --lib radio::ic705`. No physical
  IC-705, firmware version, USB connection, audio route or RF operation has
  been verified. The adapter reads TX status only. It supplies no PTT
  provider, audio, I/Q or new source-picker entry. TCP here means a raw
  CI-V bridge. Native Wi-Fi sessions are outside this adapter.

## Recommended build order

1. **P0: IC-7760.** Deliver and test Edmund's radio first, using a modular CAT/PTT adapter and separate audio input/output. Prove receive, then guarded transmit. Resolve the dedicated I/Q driver separately; [radio-specific research](radios/IC-7760.md) covers its alternatives and open questions.
2. **P0/P1:** Finish testing existing Soapy RX across RTL-SDR and Airspy. Add TX I/Q as a separate capability only after the audio/PTT design and radio-independent TX controls are proven.
3. **P1:** Test IC-7300 and IC-705 USB audio plus CI-V, then Yaesu and Kenwood through the same rigctld interface. Verify flrig dial tracking and PTT with a live station.
4. **P1/P2:** Implement HL2 protocol 1 receive first, then guarded TX I/Q. Add ANAN protocol 1/2 only after checking firmware-specific behavior. Verify TCI and SmartSDR network streams with hardware testers.
5. **P2/P3:** Investigate IC-7610 USB I/Q separately from audio CAT. Resolve driver and licence questions before implementation. Fill K4, Xiegu and SDRplay gaps from primary documentation before scheduling them. Test the existing KiwiSDR and Web-888 inputs with real receivers.

## Multi-band decode: which radios can do it

- The IC-7760 has independent Main and Sub receivers that can tune different bands. Its headphone jack can separate them, but USB and LAN Main/Sub audio mapping needs radio-specific proof. The dedicated USB I/Q stream selects one receiver and covers only its 1.66 MHz span.
- Hermes-Lite 2 supports multiple tuned DDCs. Flex 6000 models offer independently tunable slices and DAX channels, with model-dependent limits. IC-7610, IC-9700 and TS-990S have two receivers, but the exact separate host paths must be verified for each interface.
- An SDR's single contiguous I/Q span can be sliced at several frequencies inside that span. Distant bands require a wider supported capture or independent receiver channels. ADC bandwidth is not proof of a continuous host stream, and TDIGI currently caps each IQ source at 3.2 Msample/s.
- KiwiSDR and Web-888 servers have multiple receiver slots, but TDIGI's current WebSDR session uses one socket with multiple local slices. Several radios or remote slots require separate capture paths and application support; do not assume TDIGI already runs them simultaneously. Respect each remote server's slot policy.

## TCI WebSocket

The built-in `tci` driver targets SunSDR2 and MB1 via ExpertSDR3 and OpenHPSDR via
[Thetis](https://github.com/ramdor/Thetis/blob/master/Project%20Files/Source/Console/TCIServer.cs).
It implements the [TCI 2.1 specification](https://github.com/ExpertSDR3/TCI/tree/6cbccdd)
with the existing MIT/Apache-2.0 Rust WebSocket library `tungstenite`. No vendor
SDK is bundled. Only a local mock has been tested. Enable the server, power on
the radio and use a trusted local network. The connection uses plain `ws://`
at the root path with a numeric IP and port. There is no TLS or authentication.

In desktop Settings select **TCI (ExpertSDR / Thetis)** and enter driver settings
such as `{"endpoint":"127.0.0.1:50001","receiver":0,"stream":"iq"}`. Choose
`audio` for demodulated audio. Each connection selects one zero-based receiver.
The initial center field is a planning value. Start receive and tune on the host.
TDIGI follows DDS for IQ and VFO A for audio. While receiving, open Settings →
Receiver → TCI radio control to read or change VFO A and modulation. This
uses a second connection and requires TX to be idle and disarmed. Changing
VFO A need not move the IQ center. IQ accepts 48, 96, 192 or 384 kHz.
Audio accepts 12, 24 or 48 kHz at zero slice offset. Use USB, LSB, DIGU, DIGL
or CW. Stereo audio uses the first channel. A rate mismatch stops capture.
The driver handles 16/24/32-bit signed PCM and float32, including the
64-byte header and interleaved IQ. It resets capture on retune or PTT changes.

```sh
tdigi m1 live --config examples/tci.yaml
tdigi m1 live --source tci --endpoint 127.0.0.1:50001 --tci-receiver 0 --tci-stream iq --rate 48000 --offset 0
tdigi m1 live --source tci --endpoint 127.0.0.1:50001 --tci-stream audio --rate 12000 --offset 0 --mode ft8
tdigi tci-cat --endpoint 127.0.0.1:50001 --tci-receiver 0
```

The last command reads the device, protocol, DDS, VFO A, modulation, split
and PTT state. Add `--frequency 14074000` or `--modulation DIGU` to change
VFO A or mode with readback. The core also supports split control. No power
or meter control, raw TX IQ, automatic sequencing or concurrent receiver bank.

### Manual TCI transmission

Use a dummy load and a radio-side timeout. See the [TX test plan](TX-TEST-PLAN.md).
Start with the disabled [profile](../examples/tci.yaml). In your own version-1
settings file set your station call and region, `transmit.ptt: {kind: tci}`
and explicitly enable transmit. Imported receive files cannot enable desktop
TX. The desktop reads the owned [config.yaml](SETTINGS.md). Start the TCI
receiver on the intended dial, enter a standard message, arm TX and choose
**Send once**. The first FT8 or FT4 slice supplies the mode. The usual encoder,
global stop shortcut, region, licensing and watchdog checks apply. No sound
card output is needed. The CLI schedules one message with the profile's slot
parity, level, offset and watchdog. Use Ctrl+C to stop.

```sh
tdigi tci-send --settings config.yaml --frequency 14074000 --mode ft8 --message 'CQ K1ABC FN42' --licensed
```

Supply your own callsign and an encoder-capable `jt9` (optional `--jt9 PATH`).
The frequency is an expected dial, never an automatic retune. TX requires a
separate TCI connection with matching VFO A, USB or DIGU, split and XIT off,
a transceiver reporting TX permission, and confirmed 12 kHz mono float audio.
TDIGI requests TCI audio with TRX, responds to TX_CHRONO frames, pads the
last frame and checks PTT release. Servers without these capabilities may
still receive. Verify RF output timing and release locally. A disconnected
client cannot guarantee physical unkeying.

## TX safety notes

- RX I/Q, TX I/Q, audio, tuning, PTT, meters and power control are separate capabilities. Refuse TX when the selected backend cannot establish the required path. Start receive-only and test with an appropriate dummy load before an antenna.
- For audio rigs, generate a signal within the actual selected transmit passband. A roughly 3 kHz SSB audio passband is a common planning constraint, **not** a universal radio or legal limit. Verify the selected rig's filter, dial frequency, sideband, occupied bandwidth and regional band edges.
- Start audio and RF drive low. Follow the radio's manual for ALC, digital duty cycle and power; avoid clipping, excess ALC, overdrive and continuous duty beyond the rig's rating. Monitor SWR and temperature. The [IC-7610](https://www.icomjapan.com/lineup/products/IC-7610/) documents adjustable transmit bandwidth and ALC/SWR meters; its rated peak output is not a continuous-duty guarantee.
- IC-7610 I/Q output is an RX path, not proof of an I/Q TX input. Configure USB audio and CI-V PTT independently. For Flex, DAX TX is an audio stream, separate from DAX I/Q RX. For HL2, TX I/Q, MOX, drive, FIFO status and watchdog are separate protocol concerns.
- Explicitly disarm and clear PTT on stop, error, disconnect, underrun and shutdown. Do not disable HL2's watchdog for convenience. Treat a lost control connection as unknown state, not proof that RF stopped. Verify keying and release with real radios before on-air use.
