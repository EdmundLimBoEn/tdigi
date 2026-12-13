# TDIGI roadmap

TDIGI is intended to become a complete amateur radio contesting station.
It is receive-only in v1: local IQ, independent decoder slices, spectrum
and listening (where implemented), decoded activity, source/settings profiles and opt-in PSK Reporter spotting.
No PTT, TX audio, transmitter APIs, CAT writes that key a rig, or dead
transmit stubs exist in v1.

## Extension boundaries

- **Source:** the existing `IqSource` trait and `SourceInfo` describe
  contiguous IQ, gaps, clock and receiver settings. Sessions own source
  instances, rather than using a global receiver; the audio boundary is
  `AudioBlock`. More sources and decoders can share those contracts.
- **Sink (design only):** a later output side could consume typed audio/IQ
  blocks. No transmit sink is compiled or instantiated in v1.
- **Radio control (planned trait):** keep frequency and mode readback separate
  from sample delivery. A future narrow radio-control trait would expose
  reads independently of the source. Current receiver tuning/readback
  stays in the SDR source/picker; no new control implementation or write
  methods are needed for this CW increment.
- **Internal events:** the session channel carries typed `Decode` and
  `SliceState` events (digital slots and streaming CW) to subscribers.
  The controller subscribes rather than owning decoder callbacks in the
  UI. PSK Reporter consumes the same typed receive events without calling
  a decoder. Spot outcomes, QSO, log-entry and transmit-request events remain
  future concepts, not compiled variants. Later modules can subscribe to the same seam.
- **Identity:** each configured slice has a unique name (slice ID) within
  its source session. The session ID scopes records in the controller.
  Later multi-radio sessions can add explicit radio IDs to associate
  slices, radio control and events with their owning receiver; no global
  singleton for a radio or source.
- **UI:** reserve room for the mockup's log bar and contest counters; leave
  them empty or hidden until there is real data.

## Later milestones (all planned, not implemented in v1)

| Milestone | Extension point |
| --- | --- |
| 1. CAT/PTT | Separate radio-control module; read-only discovery first, then independently reviewed control and operator interlocks in a future milestone. |
| 2. TX | Separately reviewed output sink and lifecycle; never couple receive decoder output directly to a transmitter. |
| 3. Logging | Event subscribers and persistent QSO/log-entry model; ADIF import/export, LoTW and QRZ adapters. |
| 4. Contest engine | A rules module consuming logged QSO events; dupes, multipliers, scoring, Cabrillo export and N1MM integration. |
| 5. SO2R | Explicit radio IDs, independent source and control instances, and radio-aware events and UI. |
| Local monitoring output | Implemented: one-way WSJT-X UDP (schema 2) with per-slice identities, ordered status and decode records, logged-QSO output and loopback fixtures (see SETTINGS.md). |
| DX cluster / RBN | Independent, explicitly enabled receive-event subscribers; no implementation in v1. |

Each milestone needs its own specification, validation and operator controls;
none is implied by the v1 receive-only interfaces.
