# rigctld CAT adapter

`tdigi_core::radio::rigctld::Rigctld` controls a separately running Hamlib `rigctld` daemon over TCP. It reads and sets frequency and mode, reads and sets split while retaining the daemon's reported TX VFO, and reads or sets the normalized RF power setting. It can read PTT state where Hamlib supports it. It does not key PTT or supply audio or I/Q samples.

The adapter uses the current VFO and expects the default rigctld protocol without `--vfo`. Frequency, mode, split, power, and PTT reads are separate operations, not an atomic snapshot. A radio or another client can change the state between reads. Unsupported PTT and power reads return `None`; a transport failure returns an error instead of implying that PTT is off.

Each operation has a bounded timeout. A timed-out write may already have reached the radio. Read back the state before deciding whether to retry. `set_mode` uses Hamlib's default passband value `0`. The adapter does not infer Icom DATA1, DATA2, DATA3, or filter settings from a mode token.

The adapter is not connected to the desktop source picker or an audio-input path. It has been exercised against a stateful mock server and Hamlib 4.5.5's dummy rig. No real radio has been tested.

Run the dummy-rig test with Hamlib installed:

```sh
cargo test -p tdigi-core radio::rigctld::tests::hamlib_dummy_supports_frequency_and_mode_round_trip --lib -- --ignored --exact
```

## Transmit offset check

The desktop uses `RigctldPtt::for_dial`. Before requesting PTT it checks
that split is off, the dial matches, and the radio reports no effective
transmit offset. A transmitter can shift its output while leaving the
displayed dial unchanged. The [Hamlib protocol](https://manpages.debian.org/trixie/libhamlib-utils/rigctld.1.en.html#Z,_set_xit_'XIT')
reports XIT activation and the stored offset separately.

An explicit XIT off (`u XIT` returns `0`) permits a stored nonzero offset.
If XIT is active or the backend rejects the function query as invalid,
unimplemented or unavailable, the offset read (`z`) must return zero.
Other errors stop the check. Drivers that cannot confirm either condition
will block guarded PTT, including some radios without XIT. TDIGI does not
change the operator's XIT settings.

These are separate daemon readings. Caching or a subsequent setting
change can make them stale. The queries share the key deadline. Release
and the low-level `RigctldPtt::new` interface do not depend on XIT readback.

Hamlib's [rigctld protocol documentation](https://hamlib.sourceforge.net/html/rigctld.1.html) describes the wire commands and supported daemon options. The adapter speaks that protocol and does not link or bundle Hamlib. Hamlib is LGPL-2.1-or-later; distribution of the daemon or its libraries has separate licence requirements. The daemon has no built-in authentication. Keep it on a trusted interface or use a secured tunnel.
