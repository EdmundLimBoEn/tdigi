# rigctld CAT adapter

`tdigi_core::radio::rigctld::Rigctld` controls a separately running Hamlib `rigctld` daemon over TCP. It reads and sets frequency and mode, reads and sets split while retaining the daemon's reported TX VFO, and reads or sets the normalized RF power setting. It can read PTT state where Hamlib supports it. It does not key PTT or supply audio or I/Q samples.

The adapter uses the current VFO and expects the default rigctld protocol without `--vfo`. Frequency, mode, split, power, and PTT reads are separate operations, not an atomic snapshot. A radio or another client can change the state between reads. Unsupported PTT and power reads return `None`; a transport failure returns an error instead of implying that PTT is off.

Each operation has a bounded timeout. A timed-out write may already have reached the radio. Read back the state before deciding whether to retry.

`set_mode` requests Hamlib's default passband (`M <mode> 0`). After `RPRT 0`, it reads the mode and width once with `m` on the same connection, within the original timeout. The daemon may return a cached value, so success confirms only what rigctld reports.

Mode names must match exactly, including case. On readback the adapter also accepts `CW-R` for `CWR`, `RTTY-R` for `RTTYR`, `USB-D` for `PKTUSB`, `LSB-D` for `PKTLSB`, `FM-D` for `PKTFM` and `AM-D` for `PKTAM`. It checks that the reported width is in range (`-1` through `1000000`) without requiring a particular passband. The adapter does not infer Icom DATA1, DATA2, DATA3, or filter settings from a mode token.

The adapter is not connected to the desktop source picker or an audio-input path. It has been exercised against a stateful mock server and Hamlib 4.5.5's dummy rig. No real radio has been tested.

Run the dummy-rig test with Hamlib installed:

```sh
cargo test -p tdigi-core radio::rigctld::tests::hamlib_dummy_supports_frequency_and_mode_round_trip --lib -- --ignored --exact
```

Hamlib's [rigctld protocol documentation](https://hamlib.sourceforge.net/html/rigctld.1.html) describes the wire commands and supported daemon options. The adapter speaks that protocol and does not link or bundle Hamlib. Hamlib is LGPL-2.1-or-later; distribution of the daemon or its libraries has separate licence requirements. The daemon has no built-in authentication. Keep it on a trusted interface or use a secured tunnel.
