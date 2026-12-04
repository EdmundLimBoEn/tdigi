# TDIGI

Receive-only (SWL) multi-decoder desktop app for amateur radio. Its bundled local IQ core takes wideband IQ from an SDR, `rtl_tcp`, or a recorded file, cuts it into narrow USB audio slices, feeds each slice to an existing decoder (WS / WSJT-X Improved, JS8Call, fldigi), and collects the decodes.

**v1 has no transmit code paths.** No PTT, no CAT-TX, no TX audio, no decoder TX APIs.

- Current product spec: [`docs/SPEC.md`](docs/SPEC.md)
- Historical spec: [`docs/SPEC-v1.md`](docs/SPEC-v1.md)
- Mockup notes: [`docs/NOTES.md`](docs/NOTES.md), drafts in [`docs/mockups/`](docs/mockups/)

M1 provides a Rust core and a terminal FT8 decoder for recorded IQ and RTL-SDR via rtl_tcp. Hardware reception is pending operator testing; the automated live adapter test uses a loopback receiver. Windows and Linux only.

See [M1 quick start](docs/M1.md) for installation, fixture replay, live configuration and tests, and [desktop decisions](docs/DECISIONS.md) for the M2 path.

Dependencies must be free and open source. SDRplay (closed API) and the IC-7760 / Xiegu G90 IQ inputs are out of scope for v1.

## License

CC BY-NC 4.0, see [LICENSE](LICENSE). Third-party decoders and DSP tools (for example GPLv3 WSJT-X and GNU Radio) run as separate processes and keep their own licenses.
