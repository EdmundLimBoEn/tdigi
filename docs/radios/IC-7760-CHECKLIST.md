# IC-7760 hardware checklist

This checklist is for Edmund's radio. The driver and hardware paths have not
yet been verified on the IC-7760. Use a dummy load for transmit tests.

## Before connecting

- [ ] Connect the controller rear USB B port to the computer. This is separate
  from the RF deck's USB 3 I/Q port.
- [ ] Set the CI-V address to `B2`, or enter the configured address in TDIGI.
- [ ] Enable CI-V Transceive. On the RF deck REMOTE jack, match the selected
  CI-V baud rate. The controller USB virtual port does not use that setting.
- [ ] Select USB virtual port A, or set USB virtual port B to CI-V instead of
  its RTTY/PSK decode function before using B.
- [ ] Set USB SEND to OFF before connecting or opening the serial port. Linux
  may assert DTR briefly while opening it. Configure USB SEND for RTS or DTR
  only after verifying the port and an independent PTT safety timeout.
- [ ] Select AF for USB audio output. The 12 kHz IF option is not AF or I/Q.
- [ ] Select USB as the data-mode modulation source and set conservative input
  and output levels. Confirm DATA1, DATA2, or DATA3 on the rig.
- [ ] Verify the PC clock is synchronized for FT8 and FT4.

## Linux and Windows

- [ ] Windows: install Icom's USB driver before connecting the controller.
- [ ] Linux: grant serial access through the distribution's serial-device
  group, commonly `dialout`, or a narrowly scoped udev rule. Reconnect after
  changing permissions. Confirm the two virtual ports by their OS device names.
- [ ] In the source picker, select IC-7760, the actual serial port, USB A or B,
  CI-V address, audio input device, and the intended input channel.
- [ ] USB audio L/R Main/Sub mapping is **UNVERIFIED**. Do not assume that the
  USB codec provides two independent receivers. The analog headphone output
  can place Main left and Sub right when headphone mixing is off, but that
  requires a separate stereo interface and verified routing.

## Receive first

- [ ] Verify that the selected Main or Sub frequency and mode match the rig.
- [ ] Receive FT8 or FT4 on one band and compare the decoded messages and dial
  frequency with the rig display.
- [ ] Change the rig's dial. Confirm that the app stops rather than continuing
  to label audio with the previous frequency. Automatic CAT-follow and desktop
  dual-band decoding are not yet verified.
- [ ] If testing two receivers, use explicitly mapped independent audio channels
  and verify each with a different band. Do not treat two slices of one I/Q
  stream as independent receivers.
- [ ] If testing scope data, compare Main and Sub display traces with the rig.
  Scope waveform bytes are display data, not I/Q.

## Transmit into a dummy load

- [ ] Confirm the transmitter is explicitly enabled by the TX coordinator.
- [ ] Select a dummy load and a low RF power setting. CI-V `14 0A` is a native
  0–255 control value, not a calibrated watt measurement.
- [ ] Confirm the CI-V timeout is enabled and read back. Icom documents this
  timeout for CI-V-initiated TX or the TRANSMIT button, **not** for USB SEND
  on RTS or DTR. Provide an independent hardware timeout for those methods.
- [ ] Check the audio source and levels, RF power and ALC. Stop if ALC or SWR
  indicates an unsafe condition.
- [ ] Test the stop hotkey and watchdog trip. Confirm on the rig that PTT
  releases and TX indication returns to RX.
- [ ] Test control-cable unplug and app quit. A broken control connection or
  process crash cannot guarantee remote PTT release. A failed or timed-out
  release must be reported as unknown, not as RX.

## I/Q and references

The separate RF-deck I/Q port supplies one selected Main **or** Sub stream,
not both. Icom specifies 1.92 MS/s complex, signed 16-bit little-endian I/Q,
and 1.66 MHz signal bandwidth. Hardware status is **UNVERIFIED**.
[Setup and driver notes](IC-7760.md#rf-deck-usb-3-probe-hardware-unverified).

- [ ] Connect just the rear USB 3 I/Q cable. Close HDSDR. Record OS, firmware,
  driver version, probe output and USB IDs. On Windows select MAIN in the
  Icom plugin before closing HDSDR.
- [ ] Run `tdigi probe ic7760-iq`. Check for about 7.68 MB/s, nonzero RMS,
  no TX indication and a clean stop. Repeat with Ctrl+C and reopen.
- [ ] Select **Icom IC-7760 · Main I/Q (USB 3)**. Confirm the centre matches
  Main and that a known signal is on the correct side of the waterfall.
  Move the dial and compare decodes on a fresh slot.
- [ ] Unplug during receive. Check that capture stops, then reconnect and
  start again. Verify that prior settings are intact and I/Q stops on exit.

- [Icom CI-V reference](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf)
- [Icom I/Q reference](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_I_Q_Supp_0.pdf)
- [Icom manuals index](https://icomamericasupport.zendesk.com/hc/en-us/articles/35051023346068-IC-7760-Manuals-and-Guides)
- [FTDI D3XX drivers](https://ftdichip.com/drivers/d3xx-drivers/)

## Simulator

`cargo run -p tdigi-cli --bin civ-simulator -- --pty` creates a Unix
pseudo-terminal and prints its path for the desktop serial-port field. On all
platforms, `cargo run -p tdigi-cli --bin civ-simulator -- 127.0.0.1:4532`
serves CI-V over TCP for client tests. The simulator does not provide audio
or prove that a physical radio releases PTT when its cable is unplugged.
