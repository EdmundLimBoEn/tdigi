# Transmit test plan

This plan covers the manual transmit path at `4259086` and its safety fixes.
Send **one standard FT8 or FT4 message per operator request**.
Desktop Send controls exist for the IC-705, G90, TCI and OpenHPSDR.
The CLI has `tci-send --licensed` and `openhpsdr-tx --arm`.
Other PTT adapters can be exercised in tests without a desktop Send button.
At this baseline, JS8Call, RTTY, CW, PSK31 and Olivia have receive fixtures
only. Check them separately from the FT waveform encoder. **Stop TX** is
the halt control. Run this gate with automation disabled. No Tune carrier,
sequence or automatic reply should start. Tuning the receive display and
decoding a directed call must never key the radio during the manual trial.

## Offline gate

Use loopback, the CI-V simulator and isolated ALSA null devices only. Leave
all physical ports and audio hardware disconnected. Build the
[packaged WS adapter](../packaging/ws/README.md) first. Set
`TDIGI_TEST_TX_JT9` to its absolute path. The optional reference below
is the stock WSJT-X file decoder. It does not need the waveform extension.

```sh
TDIGI_JT9_EXE="$TDIGI_TEST_TX_JT9" TDIGI_REFERENCE_JT9=/usr/bin/jt9 python3 packaging/ws/test_tx_wave.py
cargo test --locked -p tdigi-core --features audio-input --lib transmit:: -- --ignored --test-threads=1
cargo test --locked -p tdigi-core --features audio-input --lib hamlib_dummy -- --ignored
cargo test --locked -p tdigi-core --features audio-input --lib hamlib_g90_over_pty -- --ignored
cargo test --locked --workspace
node --test crates/tdigi-app/tests/*.test.mjs
```

- Compare decoded text and offset after seeded noise, drift and start jitter.
  Exercise the 12 kHz loopback and the 48 kHz resampling path. The expected
  waveforms have 151,680 frames for FT8 and 60,480 frames for FT4 at 12 kHz.
- Check both slot parities, midnight and fractional boundaries. Schedule audio
  500 ms into a 15 s FT8 or 7.5 s FT4 UTC slot. Start PTT preparation
  200 ms before audio. A start more than 100 ms late must abort.
- When testing with automatic slot selection, answer a decoded station on
  the opposite period. Try an EVEN and an ODD decode, including FT4 at
  7.5 seconds. For a new CQ, deliberately choose the transmit period.
  Neither selecting a row nor changing the period should bypass Arm.
- Check the rigctld dummy rig on loopback and the G90 on a pseudo-terminal.
  Require a matching dial and simplex. Check rigctld XIT, IC-7760 ΔTX and
  SmartSDR's explicit `xit_on=0` separately. Do not assume all radios expose
  an offset check. For G90 and flrig, verify XIT at the radio.
- Interrupt receive or output during preflight. Expect no key command.
  Inject a failed audio write and drop the rigctld OFF reply. The trace
  should show initial OFF, ON, mute, OFF, then a fresh OFF on Stop. Block
  rearming while release is unknown. A failed device drain can leave audio
  unconfirmed even after PTT release.
- Disconnect a simulated TCI server mid-message. On reconnect verify OFF
  and its readback before exit. Repeat with the server left offline. Require
  a failed exit and an explicit warning to check PTT on the radio.
- Stall a sink through watchdog expiry. Require release independent of the
  blocked writer, then a fault and no automatic restart. Exercise the two
  desktop Stop buttons and Ctrl+Alt+Shift+T with another window focused.
  On Linux, run `scripts/smoke-tx-controls.py` under Xvfb with the desktop
  binary and a temporary screenshot directory as arguments.

## Message checks

For FT8 and FT4, verify that the desktop checks the sender against **My Call**
and both CLI send commands check it against `station.call` before encoding.
With `K0EDL` configured, `K0EDL K1ABC -12`
must fail because `K1ABC` is sending. Both `K1ABC K0EDL -12` and `CQ DX K0EDL OJ11`
pass this check. Letter case is ignored. A `/P` or `/R` suffix must match exactly.

## Before keying

1. Verify the operator's licence and permitted frequency, mode, and power.
2. Connect a suitably rated 50-ohm dummy load to the transmitter output. Never
   connect the transmitter output directly to a receiver or SDR input.
3. Connect a power meter and an independent monitor receiver through a suitable
   attenuator or coupler. Verify the attenuation before connecting the receiver.
4. Set the radio to minimum power. Disable speech processing and compression.
5. Check the station callsign, audio device, CAT port, PTT method, dial
   frequency, and transmit audio offset. Synchronize the computer clock to UTC.
6. Keep transmit disabled. Listen first and verify that receive decoding works.

## Offline message checks

Use the packaged encoder and decode its audio without a radio. Check both
FT8 and FT4. Compare the complete message, including callsign suffixes,
the grid and the sign of a report.

- A plain `CQ K1ABC/P` can carry the literal portable call. A directed CQ
  with the same sender needs a grid, as in `CQ DX K1ABC/P FN42`.
  Reject `CQ DX K1ABC/P` even when its characters fit in free text.
- Verify `CQ 3DA0ABC` as a literal call. Reject `CQ 3DA0ABC KG53` because
  the encoded message drops the grid.
- Reject `-00` and `R-00` reports. Verify that `+00` and `R+00` survive.

## Capture loss before transmit

Use the simulator to check CAT, RTS and DTR. Pause receive audio callbacks
with older samples still queued. Start pre-key about 4.82 seconds into
the pause. Return a valid CI-V timer reply at 5.06 seconds, within the
500 ms transport budget. Check that only PTT OFF is sent. Repeat with
continuous zero-valued samples and the same reply timing. Expect PTT ON
followed by OFF in this control.

After a five-second interruption the native audio stream loses transmit
permission until capture restarts. This guard checks callback progress.
It cannot detect a fault that continues to deliver plausible samples.

## Dummy-load checks

Record the radio, OS, TDIGI revision, selected audio and PTT devices, power,
audio level, and results for each test. Stop immediately if the radio remains
keyed or the signal is distorted.

1. Confirm a fresh profile starts disabled and an empty callsign blocks TX.
   Trusted local profiles may retain settings across restarts. An arm must
   never survive a restart.
2. Select an FT8 message and an even slot. Enable transmit explicitly, confirm
   licence privileges, arm, and send once. Confirm that an arm expires after
   60 seconds, is consumed by a send, and is cleared by Stop or a configuration
   change. Verify local licence privileges independently of the regional
   band check. Confirm that PTT leads audio and releases after it ends.
   Check the signal with the monitor receiver and decode the intended message.
3. Repeat for an odd slot and for FT4, checking the 15-second and 7.5-second
   UTC boundaries. Confirm the chosen audio offset on the monitor receiver.
4. Start at the lowest audio level. Increase it gradually while observing the
   radio's ALC and power meters. Follow the radio manufacturer's digital-mode
   guidance and avoid overdrive. Verify that reducing audio reduces output.
5. While transmitting, use the stop control and the global stop hotkey in
   separate tests. Confirm that audio stops and PTT releases in each case.
   On Linux, use an X11 session for the global shortcut. Wayland transmit stays
   unavailable until a global shortcut backend is available.
6. Keep deliberate disconnects and watchdog stalls in simulation. On the
   bench, check the radio's RX indicator and meter after Stop and app quit.
   If control is lost, stop at the radio immediately.
7. Restart, confirm the app is disarmed and verify that receiving another
   message never restarts TX. Disable transmit after the trial.

Standalone serial and VOX remain unavailable for enabled transmit settings.
For CAT, repeat the failure and stop checks for each supported backend. Check
that split and a dial change before keying block guarded CAT transmission.
A broken control connection can prevent a software release.

### G90 dummy-load trial

- [ ] Follow the [G90 setup](radios/Xiegu-G90.md). Verify ACC audio, the
  head's CI-V port, U-D, simplex, VOX off and RIT/XIT off. Verify RX on
  connection, then confirm that TDIGI follows the selected VFO.
- [ ] At minimum power into the load, arm one message with CAT. Check
  the decoded call, meter, Stop and physical return to RX. Repeat with RTS
  only if the interface wiring and independent hardware timeout allow it.

### IC-7760 dummy-load trial

- [ ] Follow the [hardware checklist](radios/IC-7760-CHECKLIST.md).
  Verify the controller USB AF path, Main dial, data modulation source,
  split and ΔTX off. Leave USB SEND off when opening the port.
- [ ] Confirm scope and deck I/Q sessions reject TX. Use only a guarded
  AF path with a supported Send control for a low-power CAT trial. If no
  such control is available, record the trial as blocked. Do not bypass Arm.
- [ ] Check RX, power and ALC after one message and after Stop. Verify the
  [CI-V timeout](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_Basic_1.pdf#page=61).
  Require a separate hardware timeout before testing RTS or DTR USB SEND.

## IC-7760 simulator guards

For native IC-7760 PTT with an expected dial, check these cases with CAT, RTS
and DTR. The [basic manual, p. 3-2](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_Basic_1.pdf#page=27)
identifies Main as the transmitter outside split. The
[advanced manual, p. 2-8](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_Advanced_0.pdf#page=18)
explains how ΔTX shifts transmission without changing the displayed dial.

- Require split off (`0F`) and both the operating frequency (`03`) and Main
  frequency (`25 00`) to match the expected dial. Select Sub and check that a
  change to either dial blocks keying. A dial change must never block release.
- With ΔTX off (`21 02`), a nonzero RIT offset alone must still allow keying.
  With ΔTX on, require a new `21 00` reply showing zero (`00 00 00` or
  `00 00 01`). Missing or malformed data must block keying. See the
  [CI-V reference, pp. 3, 14–16 and 22](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf#page=16).
- After a malformed guard reply, check that release still attempts OFF and
  reports the unverified state. A late reply must never authorize a retry.
  Reconnect before trying again. A valid dial mismatch can be corrected
  without reconnecting.

These sequential reads share the key deadline. They cannot prevent a later
front-panel change or verify mode, audio routing or actual RF output. The new
cases are simulator-only. Hardware and RF behavior remain unverified.
