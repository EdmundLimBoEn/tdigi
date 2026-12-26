# Transmit test plan

This plan is for a future transmit-capable build. The slot scheduler alone does
not provide transmission, PTT control, or the safety controls in this plan.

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
