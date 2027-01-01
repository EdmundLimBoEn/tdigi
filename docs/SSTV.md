# Receiving SSTV

Open **SSTV** beside the other mode tabs. With receive stopped, choose a dial and **Add slice** to keep the existing decoders running on the same stream. The entire channel must fit the current receiver span. **SSTV only** selects a single slice and centers a live receiver on that preset. On an IQ file it preserves the recorded center. Start receive with the main transport. These controls change the current plan in memory. Use a profile for a persistent setup.

| Dial (MHz) | Demodulation |
| --- | --- |
| 14.230, 14.233, 21.340, 28.680 | USB |
| 7.171 | LSB |
| 145.800 | FM (ISS), requires 9 kHz of IQ on each side |

For audio inputs, tune and demodulate on the radio. Set the slice offset to zero. A WAV already contains demodulated audio, including for ISS.

**Auto · VIS** uses the leader, break, start, seven data bits, even parity and stop tones. Choose Robot36, Scottie S1, Martin M1 or PD120 before starting to override VIS or acquire a headerless signal from line sync. The receiver estimates tuning error from the leader and follows sync timing and frequency throughout the picture. Sync SNR estimates the ratio of the fitted sync tone to the residual audio during sync. Robot36 and PD120 share chroma between two lines, so their previews advance in pairs.

Completed pictures appear in **Gallery** under `Downloads/TDIGI Sessions/SSTV`. Select a row to open a saved picture, then **Back to receive** to follow the current one. **Delete** asks for confirmation. The PNG text fields are `UTC` (capture start of the picture), `FrequencyHz`, `Mode` and `SNRdB`. Replaying a signal creates a separate copy. A capture gap resets the receiver.

## Command line

Decode a mono PCM16 or float32 recording with its original UTC start and dial.

```sh
tdigi m1 replay-wav --wav picture.wav --start-utc 2026-12-31T12:34:56Z \
  --dial-hz 14230000 --mode sstv --sstv-dir pictures
```

Use the regular live or IQ replay commands with a profile such as [the two-slice example](../examples/sstv-rtl-tcp.yaml). Set the endpoint and receiver profile for the actual device.

```sh
tdigi m1 live --config examples/sstv-rtl-tcp.yaml --sstv-dir pictures
tdigi m1 replay --config recording.yaml --sstv-mode robot36
```

Direct live and IQ replay commands also accept `--mode sstv` with the usual `--offset`. The default PNG destination is the current CLI recording directory when using `--record`, otherwise the desktop gallery. Use `--sstv-mode robot36|scotties1|martinm1|pd120` to force a format. In an explicit profile, use `decoder: sstv` for automatic detection or e.g. `decoder: "sstv:martinm1"` for a manual slice.

## Reproduction

Timing references include the [Dayton SSTV mode tables](https://www.classicsstv.com/downloads/daytonpaper.pdf) and [PySSTV color formats](https://github.com/dnet/pySSTV/blob/master/pysstv/color.py). The signal generator is compiled only in tests. It synthesizes a continuous-phase waveform with independent timing and color conversion, and compares the decoded RGB pixels against the source image. To export the Robot36 test recording, run the following from the workspace root.

```sh
TDIGI_SSTV_TEST_WAV="$PWD/picture.wav" cargo test -p tdigi-core --release --lib sstv:: -- --nocapture
```

For a CPU comparison, build `cargo build -p tdigi-core --release --example sstv-cpu`. Time the resulting executable with and without `--sstv`. It replays 60 seconds of deterministic 192 kHz noise through CW and RTTY, optionally adding a third SSTV slice searching for VIS. Divide user plus system CPU seconds by 60 to obtain the fraction of one core.
