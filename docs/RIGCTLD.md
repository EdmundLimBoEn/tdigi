# rigctld CAT adapter

`tdigi_core::radio::rigctld::Rigctld` controls a separately running Hamlib `rigctld` daemon over TCP. It reads and sets frequency and mode, reads and sets split while retaining the daemon's reported TX VFO, and reads or sets the normalized RF power setting. It can read PTT state where Hamlib supports it. It does not key PTT or supply audio or I/Q samples.

The adapter uses the current VFO and expects the default rigctld protocol without `--vfo`. Frequency, mode, split, power, and PTT reads are separate operations, not an atomic snapshot. A radio or another client can change the state between reads. Unsupported PTT and power reads return `None`; a transport failure returns an error instead of implying that PTT is off.

The configured timeout covers the whole operation, including connection setup and every command in a state read, a mode change or a split change. After a timeout the next operation opens a new connection so a late reply cannot satisfy a new request. A timed-out write may already have reached the radio. Read back the state before deciding whether to retry.

`set_mode` requests Hamlib's default passband (`M <mode> 0`). After `RPRT 0`, it reads the mode and width once with `m` on the same connection, within the original timeout. The daemon may return a cached value, so success confirms only what rigctld reports.

Mode names must match exactly, including case. The adapter treats each of these Hamlib pairs as equivalent in either direction — `CW-R` and `CWR`, `RTTY-R` and `RTTYR`, `USB-D` and `PKTUSB`, `LSB-D` and `PKTLSB`, `FM-D` and `PKTFM`, and `AM-D` and `PKTAM`. It checks that the reported width is in range (`-1` through `1000000`) without requiring a particular passband. The adapter does not infer Icom DATA1, DATA2, DATA3, or filter settings from a mode token.

The USB audio source uses the adapter for read-only dial and mode tracking. Stop interrupts a pending startup reply and discards incomplete data. It also interrupts a background poll when the input closes. A connection attempt already in progress can take the rest of its 500 ms timeout.

Desktop transmit uses a separate rigctld PTT connection. It has been exercised against a stateful mock server and Hamlib 4.5.5's dummy rig. No real radio has been tested.

Run the dummy-rig test with Hamlib installed:

```sh
cargo test -p tdigi-core radio::rigctld::tests::hamlib_dummy_supports_frequency_and_mode_round_trip --lib -- --ignored --exact
```

## Dial check before PTT

The desktop uses `RigctldPtt::for_dial`. It requires Hamlib's
[Extended Response Protocol](https://manpages.debian.org/trixie/libhamlib-utils/rigctld.1.en.html#Extended_Response_Protocol)
with the default newline separator and no `--vfo`. The split query
(`+s`), frequency query (`+f`), XIT checks and PTT request (`+T 1`) share
one connection and one deadline. TDIGI checks the command name, field
labels and final status. Only the XIT function query allows the specific
error responses described below.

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

## Transmit offset check

Before requesting PTT, TDIGI also checks that the radio reports no
effective transmit offset. A transmitter can shift its output while
leaving the displayed dial unchanged. The [Hamlib protocol](https://manpages.debian.org/trixie/libhamlib-utils/rigctld.1.en.html#Z,_set_xit_'XIT')
reports XIT activation and the stored offset separately.

An explicit XIT off (`+u XIT` returns `0`) permits a stored nonzero offset.
If XIT is active or the backend rejects the function query as invalid
(`RPRT -1`), unimplemented (`RPRT -4`) or unavailable (`RPRT -11`),
the offset read (`+z`) must return zero.
Other errors stop the check. Drivers that cannot confirm either condition
will block guarded PTT, including some radios without XIT. TDIGI does not
change the operator's XIT settings.

These are separate daemon readings. Caching or a subsequent setting
change can make them stale. The queries share the key deadline. Release
and the low-level `RigctldPtt::new` interface do not depend on XIT readback.

Hamlib's [rigctld protocol documentation](https://hamlib.sourceforge.net/html/rigctld.1.html) describes the wire commands and supported daemon options. The adapter speaks that protocol and does not link or bundle Hamlib. Hamlib is LGPL-2.1-or-later; distribution of the daemon or its libraries has separate licence requirements. The daemon has no built-in authentication. Keep it on a trusted interface or use a secured tunnel.

## USB audio and stereo IQ

In desktop Settings, select **USB audio / stereo IQ**, refresh the input list and choose the radio. Use **Mono** for one channel or choose **Left**, **Right** or **Mix left and right** for stereo audio. These inputs use a zero decoder offset. Real audio has a mirrored spectrum. The two halves do not represent independent RF signals.

For a radio such as the QMX+2, configure the radio to send stereo IQ and select **Stereo IQ** at 48000 Hz. I is left and Q is right. If a known signal above the dial appears below it, enable **Swap I and Q**. The waterfall covers ±24 kHz at 48 ksps. Decoder offsets are relative to the dial. Each decoder needs 3,500 Hz above its offset on USB or below it on LSB. For example, at 48 ksps a +22,000 Hz offset fits on LSB only. A stereo IQ plan paired with CAT must fit entirely on one sideband. TDIGI checks the actual mode at startup and after each CAT change. Without CAT, enter the radio dial in Hz and use USB. With CAT, enter the daemon's numeric address and port. TDIGI reads the current VFO every half second, follows USB or LSB (including PKTUSB and PKTLSB), and starts a fresh decoder interval on dial or sideband changes. It does not change the radio mode. A CAT failure stops reception. LSB offsets are negative in the feed and CLI. WSJT-X UDP decode export skips LSB because its frequency offset is unsigned.

List CPAL device IDs with `tdigi audio-inputs`. Substitute the desired ID for `default` in these CLI examples.

```sh
tdigi m1 live --source usb_audio --device default --channel mix --center 14074000
tdigi m1 live --source usb_audio --device default --channel iq --rate 48000 --rigctld 127.0.0.1:4532
tdigi m1 live --config examples/usb-audio-iq.yaml
```

Use `--iq-swap` to reverse I and Q. The default channel is `mono`. The default rate is 48000 Hz. If the input cannot deliver that rate, select a supported rate such as 44100 Hz. TDIGI requests that exact rate and converts the selected passband to 12 kHz for decoding. CPAL must expose a supported PCM format, including 24-bit integer or float. Keep the host clock synchronized for timed modes.

For desktop transmission, select the radio's playback device separately in transmit settings and configure rigctld PTT on the same daemon. Keep the decoder at zero offset for TX. The input stays open during playback, so use a duplex device. A half-duplex radio may supply silence while keyed. Do not route the Listen monitor to the transmitter input. The CLI is receive-only. A real QMX+2 has not been hardware-tested.
