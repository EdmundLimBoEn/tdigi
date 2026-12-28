# Transmit test plan

This plan is for a future transmit-capable build. The slot scheduler alone does
not provide transmission, PTT control, or the safety controls in this plan.

## Message checks

For FT8 and FT4, verify that the desktop checks the sender against **My Call**
and `tci-send` checks it against `station.call` before invoking the encoder.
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

1. Confirm that transmit starts disabled after a fresh install and restart.
   Confirm that an empty callsign prevents transmission.
2. Select an FT8 message and an even slot. Enable transmit explicitly, confirm
   licence privileges, arm, and send once. Confirm that an arm expires after
   60 seconds, is consumed by a send, and is cleared by Stop or a configuration
   change. The regional band-envelope check is not a country- or licence-class
   allocation database: the operator must verify local privileges. Confirm that PTT leads the audio and releases after the audio ends.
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
6. Trigger the watchdog and verify that it releases PTT. Verify that no
   transmission resumes without a new operator action.
7. Separately disconnect the control cable and the audio device during a
   transmission. Confirm that PTT releases where the connection permits it.
   Check the physical radio PTT indicator, not only the app status.
8. Quit the app during a transmission and confirm that PTT releases. Repeat
   after restarting the app and confirming transmit remains disabled.
9. Confirm that automatic replies and sequencing stay off until enabled
   separately. Verify that an ordinary decode does not start a transmission.

Standalone serial and VOX remain unavailable for enabled transmit settings.
For CAT, repeat the failure and stop checks for each supported backend. Check
that split operation and a dial change between arming and keying are rejected. A disconnected control cable may prevent software
from sending a release command; use the radio's physical controls to recover.

## IC-7760

Use the [IC-7760 hardware checklist](radios/IC-7760-CHECKLIST.md) from the
IC-7760 driver branch. Verify the CI-V port or USB SEND line, USB audio routing,
and radio data-mode settings before running the dummy-load checks above.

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
