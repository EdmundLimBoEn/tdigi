# rigctld CAT adapter

`tdigi_core::radio::rigctld::Rigctld` controls a separately running Hamlib `rigctld` daemon over TCP. It reads and sets frequency and mode, reads and sets split while retaining the daemon's reported TX VFO, and reads or sets the normalized RF power setting. It can read PTT state where Hamlib supports it. It does not key PTT or supply audio or I/Q samples.

The adapter uses the current VFO and expects the default rigctld protocol without `--vfo`. Frequency, mode, split, power, and PTT reads are separate operations, not an atomic snapshot. A radio or another client can change the state between reads. Unsupported PTT and power reads return `None`; a transport failure returns an error instead of implying that PTT is off.

The configured timeout covers the whole operation, including connection setup and every command in a state read or a split change. After a timeout the next operation opens a new connection so a late reply cannot satisfy a new request. A timed-out write may already have reached the radio. Read back the state before deciding whether to retry. `set_mode` uses Hamlib's default passband value `0`. The adapter does not infer Icom DATA1, DATA2, DATA3, or filter settings from a mode token.

The adapter is not connected to the desktop source picker or an audio-input path. It has been exercised against a stateful mock server and Hamlib 4.5.5's dummy rig. No real radio has been tested.

Run the dummy-rig test with Hamlib installed:

```sh
cargo test -p tdigi-core radio::rigctld::tests::hamlib_dummy_supports_frequency_and_mode_round_trip --lib -- --ignored --exact
```

Hamlib's [rigctld protocol documentation](https://hamlib.sourceforge.net/html/rigctld.1.html) describes the wire commands and supported daemon options. The adapter speaks that protocol and does not link or bundle Hamlib. Hamlib is LGPL-2.1-or-later; distribution of the daemon or its libraries has separate licence requirements. The daemon has no built-in authentication. Keep it on a trusted interface or use a secured tunnel.
