# TDIGI

TDIGI is a multi-decoder amateur radio desktop app intended to grow into a contesting station. Reception is enabled by default. Its local IQ core takes wideband IQ from an SDR, `rtl_tcp`, or a recorded file, splits it into narrow USB audio slices, and collects FT8, FT4, CW, JS8Call, RTTY, PSK31 and Olivia decodes.

See [USB audio and stereo IQ](docs/RIGCTLD.md#usb-audio-and-stereo-iq) for sound-card RX, CAT tracking and separate desktop transmit audio settings.

- Extensibility and later milestones: [`docs/ROADMAP.md`](docs/ROADMAP.md)
- Current product spec: [`docs/SPEC.md`](docs/SPEC.md)
- Historical spec: [`docs/SPEC-v1.md`](docs/SPEC-v1.md)
- Mockup notes: [`docs/NOTES.md`](docs/NOTES.md), drafts in [`docs/mockups/`](docs/mockups/)
- Radio and SDR interface research: [`docs/RADIOS.md`](docs/RADIOS.md)

TDIGI receives recorded IQ, `rtl_tcp`, and KiwiSDR or Web-888 I/Q. Linux and macOS (Apple Silicon) desktop builds also support native receivers through SoapySDR; on a Mac, run `brew install soapysdr soapyrtlsdr` first. The packaged Windows build does not enable SoapySDR. Hardware reception is pending operator testing. See [WebSDR inputs](docs/WEBSDR.md) for remote receiver constraints.

See [M1 quick start](docs/M1.md) for installation, fixture replay, live configuration and tests, and the [Arch desktop guide](docs/ARCH-TEST.md) for USB receiver setup and live FT8 testing.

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

For the added modes, see the [JS8/continuous receiver guide](helpers/js8/README.md)
and [mixed-mode RTL-TCP example](examples/m4-a2-rtl-tcp.yaml). JS8 requires a
separately installed, pinned JS8Call 2.2 WAV decoder and receive text adapter.
RTTY (US Baudot 45.45/170), BPSK31 and Olivia (8/500 or 16/500) are built in;
each uses a tuned, independently configured 1500 Hz audio channel.

Dependencies must be free and open source. IC-7760 integration is the first planned radio target; its dedicated I/Q driver requires further licence review. SDRplay's closed API and Xiegu G90 I/Q input remain out of scope for v1.

## License

GPL-3.0-or-later, see [LICENSE](LICENSE).

Copyright (C) 2026 Edmund Lim (EdmundLimBoEn).

This program is free software: you can redistribute it and/or modify it under the terms of the GNU General Public License as published by the Free Software Foundation, either version 3 of the License, or (at your option) any later version. This program is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.

Third-party decoders, SDR drivers and libraries keep their own licences.
