# JS8, RTTY and Olivia transmission

**Hardware qualification is pending.** All development checks use file audio,
a fake PTT provider or in-memory loopback. Keep the station disconnected for
software testing. Leave PTT disabled in your normal receive profile.

## File and loopback

Use a separate settings file for these commands. Replace the example callsign
and region with your station details. The file has no PTT provider, receiver
or audio output. The enabled flag permits the simulator to enter the same
transmit controller used on the desktop.

```yaml
version: 1
swl: true
station: {call: K1ABC, iaru_region: 2}
transmit: {enabled: true, offset_hz: 1500, level: 0.15, watchdog_seconds: 45}
```

```sh
tdigi digital-tx --settings loopback.yaml --mode rtty --dial-hz 14080000 \
  --message 'CQ K1ABC 599 DE K1ABC' --wav rtty.wav
tdigi digital-tx --settings loopback.yaml --mode olivia-8-250 --dial-hz 14107000 \
  --message 'CQ Test 73' --max-seconds 45 --simulate --arm
tdigi digital-tx --settings loopback.yaml --mode js8-turbo --dial-hz 14078000 \
  --message 'K2ABC MSG RECEIVE ONLY TEST' --reply-to-utc 2026-12-04T12:00:06Z \
  --simulate --arm
```

The CLI supports only file output and simulated sends for these modes. It
never opens a PTT provider or sound card. Ctrl+C cancels a simulation.
Each `--arm` confirms licence coverage for one message. Use fresh WAV names.
WAVs are mono 12 kHz signed PCM16, with JS8 silence padded to complete slots.
The app checks the encoded PCM with its own receiver before sending or saving.
A failed checksum, missing helper, ambiguous frame sequence, altered text or
time limit violation blocks the operation.

## Desktop

Open **Text TX**, choose a profile, check the dial and enter up to 120 printable
ASCII characters. JS8 and RTTY convert letters to uppercase. Include your own
station ID in free text as appropriate. **Save WAV** writes to Downloads.
**Simulate** needs TX enabled in settings, the stop shortcut and one licence
confirmation. It sends to an in-memory receiver on the actual slot clock.

For **Arm radio**, the active primary receiver must match the exact profile
and dial. Only IC-705 and Xiegu G90 CAT with a configured USB audio output
are eligible. The native driver rechecks USB data mode, simplex, frequency,
PTT and radio-specific readbacks before each key. Other routes, including
G90 RTS, remote audio, IQ and scope capture, remain unavailable for these
modes. The app binds consent to the session, revision, RF epoch, dial and
mode. Review the message, then select **Send on radio** within 60 seconds.
**Stop TX** or Ctrl+Alt+Shift+T cancels the entire message. A release fault
blocks rearming. Verify on a dummy load before considering on-air operation.

## Profiles and limits

| CLI mode | Receive YAML | Slot | Audio offset from slot | Watchdog ceiling per frame |
| --- | --- | --- | --- | --- |
| js8 | JS8Call | 15 s | 500 ms | 14 s |
| js8-fast | JS8Fast | 10 s | 200 ms | 9 s |
| js8-turbo | JS8Turbo | 6 s | 100 ms | 5 s |
| js8-slow | JS8Slow | 30 s | 500 ms | 28 s |

JS8Call 2.2 supplies message packing, CRC, LDPC and Costas arrays. TDIGI
synthesizes 79 continuous-phase Gaussian-shaped symbols per frame. A message
may occupy up to 12 consecutive slots, with a separate key and release in
each. Try `HELLO WORLD`, `K2ABC MSG RECEIVE ONLY TEST` or `CQ DX FN42`.
The first reply slot is opposite the last received frame from the addressed
station on the same dial and speed. The CLI takes that frame's UTC explicitly.
For a callsign-directed radio send, the desktop requires a matching live
decode from the current session and RF epoch. Missing, changed or low-confidence
observations block the send. File generation, simulation and unaddressed free
text work without a prior decode. Only CQ uses the station's manual parity.

RTTY (`rtty`, YAML `RTTY`) uses US ITA2 with explicit shifts, 45.45 baud,
170 Hz shift, mark high, one start bit, five data bits LSB first and 1.5
stop bits. A mark idle and repeated LTRS surround the text. Olivia uses
fldigi's Walsh coding and interleaving, eight synchronization blocks and
six tail blocks. Select `olivia-8-250`, `olivia-8-500`, `olivia-16-500`
or `olivia-32-1000` (YAML `OLIVIA8_250`, `OLIVIA`, `OLIVIA16`, `OLIVIA32`).

The tuned audio frequency is fixed at 1500 Hz. The lower of the configured
watchdog and the mode limit applies. Set the watchdog under Settings → Audio
(15–60 s). The default 20 s is too short for JS8 Slow and most long Olivia
messages. The continuous limit (1–60 s, default 45) includes idle, FEC and
key lead. Continuous sends reserve the full watchdog plus one second, then
the same duration off, even after cancellation. Live and loopback have
separate per-user reservations under the local TDIGI data directory. A
locked or unreadable reservation blocks a new send. This conservative
50% cap uses the system clock and cannot coordinate different hosts.

## Optional JS8 helper

Install the pinned [JS8Call receive tools](../helpers/js8/README.md) and
the matching source checkout first. The additional Linux build requires
gfortran and Boost headers (`libboost-dev` on Ubuntu).

```sh
helpers/js8/build-encoder.sh js8call "$HOME/.local/bin/tdigi-js8-encode"
export TDIGI_JS8_ENCODE="$HOME/.local/bin/tdigi-js8-encode"
```

The helper is optional and distributed separately. It receives the message
as a command-line argument, visible to local process inspection. The build
uses the same source pin and licence as the receive adapter. The desktop
Linux CI job builds the helpers and runs the independent reference tests.

Written by gpt-6.3-astra in Codex on behalf of Edmund.
