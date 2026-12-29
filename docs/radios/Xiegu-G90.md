# Xiegu G90

**Untested on hardware.** The preset uses native CI-V and one mono AF input. It follows the selected VFO and sets USB-D (shown as U-D on the G90). It needs no rigctld. G90 I/Q is outside this preset.

## First run

1. **Receive first.** Leave TX disabled. Turn off VOX, split, RIT and XIT. Close other CAT applications. Power up the radio before connecting the CAT lead. Use firmware with U-D support, introduced in 1.79b02. Plain USB can leave the microphone selected instead of ACC line audio.
2. **Connect the interface.** For a [DE-19](https://xiegu.eu/product/xiegu-de-19-usb-expansion-adapter/), connect ACC on the radio body and CI-V/COMM on the display head. One USB-C data connection to the computer carries serial control and audio. The rear update socket cannot control the dial. For a CE-19, connect ACC, route AF OUT to the USB sound card input and AF IN from its output, and connect the stock CAT cable to the head.
3. **Choose Settings → Receiver → USB audio / stereo IQ → Radio preset → Xiegu G90.** Check the suggested audio input and CAT port. Use **Find DE-19** to rescan, or select the input and enter the port yourself for a CE-19 or a missed match. Select the source and start receiving. Check U-D on the display, look for audio and decodes, and turn the dial to check that TDIGI follows. The starting sample rate is 48 kHz.
4. **Only then test PTT at low power into a suitable dummy load.** Set power and a hardware transmit timeout at the radio where available. Check the station callsign, region, band, simplex, output device and levels. With receive stopped, use the desktop audio settings to verify the specific playback device. Choose CAT first. Select RTS on the CAT port only if the interface wiring supports it. Some serial drivers pulse control lines when opening a port. Check that connection and receive leave the rig unkeyed before enabling TX.
5. Enable G90 PTT explicitly, apply, start receive and use **Arm TX** for one standard FT8 or FT4 message. Check **Stop TX** and physical return to RX. If release is uncertain, check the radio immediately and disconnect keying if needed. Disable TX after the test. The software watchdog cannot release a disconnected radio.

## Receive-only CLI

```sh
tdigi m1 live --radio xiegu-g90
tdigi audio-inputs
tdigi m1 live --list-serial-ports
tdigi m1 live --radio xiegu-g90 --cat-port /dev/ttyUSB0 --device "$INPUT"
```

Use the exact input ID and port for your system. Supply both overrides together. Use `--civ-address 70` only if the radio uses that address. `--show-plan` skips device discovery. The CLI has no transmit command.

## Detection and limits

Discovery looks for a WCH USB serial adapter and audio on the same non-root hub. The [G90 extended manual](https://manuals.plus/m/4615a1ecb58fa0f1b9dc47e2a77a2ef1d3736714977a9252d733750e2e051c49) describes the DE-19's CH340. A hub match is a suggestion, not proof of identity. Other WCH adapters and sound cards on an external hub may look similar. No port is opened during discovery. Missing or ambiguous matches require manual selection. A playback suggestion never grants permission to transmit.

- Linux uses sysfs USB parents and ALSA hardware card IDs.
- macOS uses IORegistry callout paths and USB location IDs in Core Audio device UIDs. Some UIDs omit the location.
- Windows uses PowerShell PnP parents, COM names and WASAPI endpoint IDs. Restricted PowerShell or missing parent properties may prevent pairing.

## Protocol and validation

The [Hamlib G90 backend](https://github.com/Hamlib/Hamlib/blob/master/rigs/icom/xiegu.c) and [G90 manual, pages 49–51](https://radioddity.s3.amazonaws.com/Xiegu_G90_User_Manual_V4.33_20240710.pdf#page=49) informed this subset. No Hamlib runtime is required.

| Operation | Behavior |
| --- | --- |
| Serial and identity | 19200 baud, 8N1, no handshaking, address 88 hex. Probe `1D 19` for `00 90`. On a clean rejection, accept legacy `19 00` ID `70`. A timeout requires reconnection. |
| Frequency | `03` reads the active dial. The driver can set it with `05` and five little-endian BCD bytes. Receive follows the dial without retuning it. |
| Mode and data | `04` and `06` cannot reliably distinguish voice USB from U-D. Read `26 00` on the selected VFO. If needed, write USB + data + filter and verify immediately. Polling repeats the check about twice a second, including after a band change. If U-D cannot be confirmed, reception stops. |
| Firmware | Avoid `25`, the unselected VFO and IC-705 menu commands. [Hamlib issue 1547](https://github.com/Hamlib/Hamlib/issues/1547) documents firmware variation. A radio without working selected-VFO data readback cannot use this preset. |
| PTT | Verify USB-D, simplex (`0F`), RX (`1C 00`) and the armed dial before keying. CAT writes `1C 00 01` or `1C 00 00` and accepts `FB` or a matching three-byte status reply. RTS uses the same open port. Both check RX after release. Polling pauses while the transmit controller owns the port. |

The mock checks command traffic and state changes. Synthetic USB trees exercise pairing. The optional Linux test below runs Hamlib against a pseudo-terminal only. These checks cannot establish physical keying, RF power, audio routing, driver behavior or firmware compatibility.

```sh
cargo test -p tdigi-core --features audio-input --lib g90
cargo test -p tdigi-core --features audio-input --lib hamlib_g90_over_pty -- --ignored
```
