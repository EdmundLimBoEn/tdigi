# OpenHPSDR, Hermes-Lite 2 and Apache Labs ANAN

TDIGI has an experimental native UDP driver for a single receiver. Protocol 1 targets Hermes-Lite 2 and Hermes, Angelia and Orion family ANAN firmware. Protocol 2 targets ANAN firmware including Saturn (ANAN-G2) running its network server. Select the protocol implemented by the running firmware. The two formats are incompatible.

This is a software implementation with loopback coverage. No physical model, firmware, RF path or transmit power has been verified. Use a trusted LAN and a dedicated test radio. No vendor SDK or new dependency is required.

## Receive

Stop other clients first. In desktop Settings choose **OpenHPSDR / Hermes-Lite 2 / ANAN**, set the sample rate and center frequency in Hz and enter the following driver settings with your radio's address.

```json
{"endpoint":"192.168.1.20:1024","protocol":1,"attenuation_db":0}
```

The CLI accepts the same fields. The rate defaults to 48000, the slice offset and attenuation to zero, and the mode to FT8.

```sh
tdigi m1 live --source openhpsdr --endpoint 192.168.1.20:1024 --protocol 1 --rate 48000 --center 14074000 --attenuation-db 10 --offset 0 --mode ft8
tdigi m1 live --source openhpsdr --endpoint 192.168.1.21:1024 --protocol 2 --rate 192000 --center 14074000
tdigi m1 live --config examples/openhpsdr.yaml
```

- Discovery is directed at one numeric IPv4 address. A busy reply aborts the connection. There is no broadcast scan, firmware programming or IP configuration. Protocol 1 uses a single UDP port from 1 to 65535. Protocol 2 needs a base port from 1 to 65524 because DDC0 uses the base plus 11 (1035 at the default base).
- The driver requests 48, 96, 192 or 384 ksample/s, a center of 1 through 60000000 Hz and 0 through 31 dB of step attenuation. Actual bandwidth and tuning limits depend on the radio. HL2 uses the Hermes compatibility gain mapping. Change rate or attenuation by reopening the source.
- RX uses signed big-endian 24-bit I/Q. The first packet anchors UTC to host time. Synchronize the host clock. Sequence gaps restart the sample timeline. Retuning drains queued IQ before sending the command, then discards at least 100 ms of incoming samples. The center is requested, without readback. TDIGI can pause decoding after an unverified retune. Restart reception at the chosen center if needed.
- Multiple local slices can share the passband. Additional DDCs, wideband ADC blocks, CAT, microphone audio, diversity, PureSignal, power calibration and meters are outside this driver.

## Manual transmit testing

**Keep the transmitter on a suitable dummy load.** Verify filtering, attenuation, drive, frequency, sideband, hardware timeout and physical release independently before considering antenna use. The driver does not enable the HL2 onboard PA or the Protocol 2 PA bit. It does not select an external HL2 filter board. Protocol 2 assumes a 122.88 MHz phase clock, ANT1, Alex HF bypass on receive and band-dependent low-pass selection. Firmware and board routing vary. A successful UDP send cannot confirm RF state. Stop locally at the radio if there is any doubt.

The [example profile](../examples/openhpsdr.yaml) starts with transmission disabled. For an authorized bench test, use a trusted, locally owned version 1 settings file. Set the correct station call and IARU region. Set `source.settings.drive` to a deliberately chosen nonzero native value (1–255, HL2 uses the upper four bits), `transmit.enabled` to true and `transmit.ptt.kind` to `openhpsdr`. Drive is uncalibrated. The transmitter uses the receiver center, so select a zero-offset FT8 or FT4 slice. The normal waveform offset, level, parity and watchdog settings apply. Use TDIGI's TX-capable jt9 helper. A stock decoder without the waveform extension cannot transmit.

- Desktop builds with audio output support use the existing station profile, Arm TX, the OpenHPSDR message field and the single-send button. A working emergency shortcut is required. An imported receive YAML cannot enable desktop TX. Stop TX cancels scheduling or playback.
- The CLI requires explicit consent on every invocation. Use `tdigi openhpsdr-tx --settings station.yaml --jt9 /path/to/tdigi-jt9 --message "CQ K0EDL" --arm` with your own callsign. Add `--ft4` for FT4. Ctrl+C requests Stop. The live receive command never keys the radio.

The driver converts one prepared 12 kHz waveform to analytic upper-sideband IQ. Metis EP2 carries 48 ksample/s signed 16-bit pairs with the legacy transmit reversal. Protocol 2 uses 192 ksample/s signed 24-bit DUC packets. MOX/PTT, drive, sample pacing and release share the receiver socket. Both hardware timers stay enabled. Loss of receiver traffic, excessive host lateness or a reported HL2 TX FIFO fault can interrupt transmission. No application-level acknowledgments, RF feedback, network jitter compensation or automatic sequencing are provided.

## Wire specifications

- TAPR [Metis 1.33](https://github.com/TAPR/OpenHPSDR-Firmware/tree/master/Protocol%201/Documentation) and [USB protocol 1.60](https://github.com/TAPR/OpenHPSDR-SVN/blob/master/Documentation/USB_protocol_V1.60.doc)
- [Hermes-Lite 2 protocol and register map](https://github.com/softerhardware/Hermes-Lite2/wiki/Protocol)
- TAPR [OpenHPSDR Ethernet Protocol 4.4](https://github.com/TAPR/OpenHPSDR-Firmware/tree/master/Protocol%202/Documentation), including the Saturn board ID, general, DDC, DUC and high-priority packet tables

The implementation uses Rust's UDP sockets and the existing TDIGI DSP dependencies under the project's GPL-3.0-or-later licence. No firmware, SDK or protocol document is bundled.

## Loopback checks

On Linux, run `python3 scripts/smoke-openhpsdr.py /path/to/tdigi` and repeat with `--cancel`. The script binds only to localhost, supplies a synthetic 1.5 kHz tone in place of the FT4 encoder, and checks the number and orientation of TX samples, MOX release and stream shutdown. It does not test message encoding or generate RF.
