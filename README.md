# TDIGI

Receive-only (SWL) multi-decoder desktop app for amateur radio. Its bundled local IQ core takes wideband IQ from an SDR, `rtl_tcp`, or a recorded file, cuts it into narrow USB audio slices, feeds each slice to an existing decoder (WS / WSJT-X Improved, JS8Call, fldigi), and collects the decodes.

**v1 has no transmit code paths.** No PTT, no CAT-TX, no TX audio, no decoder TX APIs.

- Build spec: [`docs/SPEC-v1.md`](docs/SPEC-v1.md)
- Mockup notes: [`docs/NOTES.md`](docs/NOTES.md), drafts in [`docs/mockups/`](docs/mockups/)

Status: scaffold only. Milestone work (M1 to M4) lands through pull requests.

Dependencies must be free and open source. SDRplay (closed API) and the IC-7760 / Xiegu G90 IQ inputs are out of scope for v1.

## License

CC BY-NC 4.0, see [LICENSE](LICENSE). Third-party decoders and DSP tools (for example GPLv3 WSJT-X and GNU Radio) run as separate processes and keep their own licenses.
