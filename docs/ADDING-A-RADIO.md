# Add a radio

Start with `crates/tdigi-core/examples/radio-template.rs`. Build and run it with `cargo run -p tdigi-core --example radio-template`.

## Choose the interfaces

- Implement `IqSource` for timestamped IQ input. Report gaps and retune provenance accurately. Do not label a requested frequency as verified without a device readback.
- Use `AudioSource` for receiver audio and `ReceiverBank` for radios with more than one receiver. A driver must reject receiver combinations that the hardware cannot open together.
- Implement `ReceiverControl` and `MeterControl` for supported CAT operations. Use `PowerSetting::Native` when the radio exposes an uncalibrated scale.
- Implement `PttControl`, `TxAudioSink`, or `TxIqSink` only for supported transmit paths. The interfaces document the cancellation, deadline, permit, and release contracts.

`LoopbackBank` exercises independent receive streams and injected failures. `LoopbackTx` provides separate PTT and audio handles for software-only tests. The `multichannel` module runs independent `Session` instances and tags their events with radio, receiver, and channel IDs. It is not yet connected to the desktop controls.

`AudioDecodeSource` connects a mono `AudioSource` to the existing USB decode pipeline. Provide the sample-clock start time, the radio dial, and its frequency provenance when opening it. Every slice must use offset zero. The adapter does not provide a hardware IQ spectrum or a retunable source. The desktop has no audio-input picker yet.

## Register and test the driver

The current built-in registry lives in `crates/tdigi-core/src/radio/registry.rs`. Add a manifest, its open function, and a `Source` configuration variant. Extend desktop selection and validation for configuration fields the driver needs. The existing registry still uses typed built-in `Source` variants; adding a driver is not yet a one-file operation.

Test valid traffic, partial reads, malformed input, timeouts, cancellation, disconnects, and resource cleanup. Test independent receiver failures if the device exposes concurrent receivers. Keep hardware-dependent tests optional, and report their results separately from mock tests.

Do not claim hardware support from a protocol mock alone. Record the tested platform, model, firmware, connection, and driver version when a hardware test is available. Audit and document the licences of protocol data, native libraries, and dependencies before distribution.
