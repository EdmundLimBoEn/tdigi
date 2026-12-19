# rigctld CAT adapter

`tdigi_core::radio::rigctld::Rigctld` controls a separately running Hamlib `rigctld` daemon over TCP. It reads and sets frequency and mode, reads and sets split while retaining the daemon's reported TX VFO, and reads or sets the normalized RF power setting. It can read PTT state where Hamlib supports it. It does not key PTT or supply audio or I/Q samples.

The adapter uses the current VFO and expects the default rigctld protocol without `--vfo`. Frequency, mode, split, power, and PTT reads are separate operations, not an atomic snapshot. A radio or another client can change the state between reads. Unsupported PTT and power reads return `None`; a transport failure returns an error instead of implying that PTT is off.

Each operation has a bounded timeout. A timed-out write may already have reached the radio. Read back the state before deciding whether to retry. `set_mode` uses Hamlib's default passband value `0`. The adapter does not infer Icom DATA1, DATA2, DATA3, or filter settings from a mode token.

The adapter is not connected to the desktop source picker or an audio-input path. It has been exercised against a stateful mock server and Hamlib 4.5.5's dummy rig. No real radio has been tested.

Run the dummy-rig test with Hamlib installed:

```sh
cargo test -p tdigi-core radio::rigctld::tests::hamlib_dummy_supports_frequency_and_mode_round_trip --lib -- --ignored --exact
```

## Dial check before PTT

The desktop uses `RigctldPtt::for_dial`. It requires Hamlib's
[Extended Response Protocol](https://manpages.debian.org/trixie/libhamlib-utils/rigctld.1.en.html#Extended_Response_Protocol)
with the default newline separator and no `--vfo`. The split query
(`+s`), frequency query (`+f`) and PTT request (`+T 1`) share one
connection and one deadline. Each reply must carry the right command
name, labeled values and a successful final status.

TDIGI requires split off, a recognized TX VFO name and the expected
frequency in Hz. A missing field, wrong command or timeout stops the
check. A daemon that only implements the short replies cannot pass it.
Release always uses `T 0` on a fresh connection, even after a failed
check. The unguarded `RigctldPtt::new` API still uses short replies.

The queries do not lock the rig. Another client or the operator can still
change its state between commands. The dummy test exercises the protocol
without a physical radio.

```sh
cargo test --locked -p tdigi-core --lib transmit::rigctld::tests::real_rigctld_dummy_reports_key_and_release -- --ignored --exact
```

Hamlib's [rigctld protocol documentation](https://hamlib.sourceforge.net/html/rigctld.1.html) describes the wire commands and supported daemon options. The adapter speaks that protocol and does not link or bundle Hamlib. Hamlib is LGPL-2.1-or-later; distribution of the daemon or its libraries has separate licence requirements. The daemon has no built-in authentication. Keep it on a trusted interface or use a secured tunnel.
