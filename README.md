# TDIGI

TDIGI decodes FT8, FT4, CW, JS8Call, RTTY, PSK31 and Olivia from live
receivers or recorded IQ. One wideband input can feed several decoder
slices at different dial frequencies.

**Transmission is off by default.** The desktop can send a single FT8 or
FT4 message on supported live radios. Arming alone sends nothing. See
[desktop transmission](docs/SETTINGS.md#desktop-transmission) for the
requirements and the distinction between a saved profile and permission
to send. The `tdigi m1` commands receive only. The separate
`tdigi openhpsdr-tx` and `tdigi tci-send` commands can transmit.

See [USB audio and stereo IQ](docs/RIGCTLD.md#usb-audio-and-stereo-iq)
for sound-card reception, CAT tracking and desktop transmit audio settings.

- [Original receive-only roadmap](docs/ROADMAP.md)
- [Product goals and milestones](docs/SPEC.md)
- Historical spec: [`docs/SPEC-v1.md`](docs/SPEC-v1.md)
- Mockup notes: [`docs/NOTES.md`](docs/NOTES.md), drafts in [`docs/mockups/`](docs/mockups/)
- Radio and SDR interface research: [`docs/RADIOS.md`](docs/RADIOS.md)

TDIGI supports IQ files, `rtl_tcp`, [KiwiSDR and Web-888](docs/WEBSDR.md),
[OpenHPSDR](docs/OPENHPSDR.md), TCI and SmartSDR.
The Debian, Arch, Windows and Apple Silicon macOS desktop packages enable
SoapySDR. The Linux AppImage omits it. To use an RTL-SDR through SoapySDR
on a Mac, run `brew install soapysdr soapyrtlsdr` first.

For the IC-7760, choose controller CI-V and receive audio or the experimental
[RF deck USB 3 I/Q source](docs/radios/IC-7760.md#rf-deck-usb-3-probe-hardware-unverified).
Run `tdigi probe ic7760-iq` first, then `tdigi m1 live --source ic7760-iq`.
Hardware status is **UNVERIFIED**. See the [IC-7760 hardware checklist](docs/radios/IC-7760-CHECKLIST.md).

See [M1 quick start](docs/M1.md) for installation, fixture replay, live configuration and tests, and the [Arch desktop guide](docs/ARCH-TEST.md) for USB receiver setup and live FT8 testing.

### Record a receive session

During receive, click **Record**. **Stop recording** leaves the receiver running.
Stopping receive also closes the recording. Each run gets its own folder under
**Downloads/TDIGI Sessions**, named by UTC minute and dial frequency.

Add `--record` to `tdigi m1 live`, `replay` or `replay-wav`. An optional
directory replaces the parent folder, for example
`tdigi m1 replay --config examples/m1-file.yaml --record ./captures`.

- `ALL.TXT` and `decodes.csv` include all modes before display filters.
  The CSV uses signal frequency in Hz. Set My Grid or pass `--own-grid`
  for distances. Missing signal or station details are blank in CSV.
- Each receive slice has a mono 12 kHz PCM WAV. Use the slice's
  `audio_start_utc` and `audio_dial_hz` in `session.json` with
  `replay-wav --start-utc` and `--dial-hz` for FT8 or FT4.
- For the next recording only, check **Include raw IQ** in General settings
  or add `--record-iq` to `--record`. SigMF signed 16-bit complex samples
  use about 8.2 MB/s at 2.048 Msps. Allow 16 MB/s of disk bandwidth.
- The writer checkpoints about once per second. If storage falls behind,
  `dropped_writes` counts discarded blocks or records. After an interruption,
  TDIGI repairs WAV lengths on startup or when recording to the same custom
  directory. The last checkpoint supplies the estimated end time.

### Listen and tune

Start a receive session, then enable **Listen** in the spectrum bar. Click
the scope to tune the listener, drag the empty plot to pan, and use the
wheel to zoom around the pointer. The audio controls select AM, NFM, mono
WFM, USB, LSB or CW and adjust frequency, volume, AGC, squelch and filter
width. WFM requires at least 240 kS/s of IQ. Background FT8/FT4/CW slices
retain their independent RF dials during listening.

File replay only permits in-span tuning; audible replay runs at the sample
clock. A live SDR can request an off-edge centre change. If its transport
cannot verify the new centre (such as stock rtl_tcp), the app pauses
frequency-labelled decodes rather than attributing IQ to an unverified
frequency. Speaker playback and physical tuner settling are not yet
hardware-qualified.

[SSTV receive](docs/SSTV.md) decodes Robot36, Scottie S1, Martin M1 and PD120 into a live desktop preview and PNG gallery. The CLI accepts WAV, IQ and live sources.

For the added modes, see the [JS8/continuous receiver guide](helpers/js8/README.md)
and [mixed-mode RTL-TCP example](examples/m4-a2-rtl-tcp.yaml). JS8 requires a
separately installed, pinned JS8Call 2.2 WAV decoder and receive text adapter.
RTTY (US Baudot 45.45/170), BPSK31 and Olivia (8/500 or 16/500) are built in;
each uses a tuned, independently configured 1500 Hz audio channel.

Dependencies must be free and open source. The IC-7760's dedicated I/Q driver still requires licence review. SDRplay's closed API and Xiegu G90 I/Q input remain out of scope for v1.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).

Copyright (C) 2026 Edmund Lim (EdmundLimBoEn).

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.

Third-party decoders, SDR drivers and libraries keep their own licences.
