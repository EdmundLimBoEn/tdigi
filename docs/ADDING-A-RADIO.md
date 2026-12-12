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

The built-in registry lives in `crates/tdigi-core/src/radio/registry.rs`. Add a driver module with a manifest, a validator, and an open function. Register the module's driver constant in `DRIVERS`. The `Source::Driver` configuration variant carries the driver ID, sample rate, RF centre, and driver-specific JSON settings, so a new generic driver does not need a new source enum variant.

The `registry/loopback.rs` module is a complete non-hardware example. It is hidden from the normal picker but can be opened from a receive configuration. The `radio-template` feature exposes it in the picker for development. The generic picker displays the manifest label and accepts the driver's JSON settings when `visible` and `generic_settings` are true. All new picker text must use plain English and be listed in `docs/NEW-STRINGS.md` for owner review.

Driver settings are stored in the user's configuration file. Do not use them for passwords, tokens, or other secrets. Reject unknown fields and avoid including the raw settings in errors or logs.

Test valid traffic, partial reads, malformed input, timeouts, cancellation, disconnects, and resource cleanup. Test independent receiver failures if the device exposes concurrent receivers. Keep hardware-dependent tests optional, and report their results separately from mock tests.

Do not claim hardware support from a protocol mock alone. Record the tested platform, model, firmware, connection, and driver version when a hardware test is available. Audit and document the licences of protocol data, native libraries, and dependencies before distribution.
