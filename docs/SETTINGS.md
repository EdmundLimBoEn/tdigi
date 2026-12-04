# Receiver settings and spotting

The desktop owns `config.yaml` in its Tauri app-config directory. A legacy
versionless YAML or the former `last-receiver.json` is migrated in memory;
explicit Apply saves the version-1 document. Imported file paths are resolved
relative to their original configuration. A trusted legacy desktop decoder
fallback path is preserved; arbitrary imported settings cannot grant fallback
execution. CLI reads do not write the profile.

The document contains station identity, region, source, one receive plan
(explicit slices or a band), working-frequency overrides, decode depth, listening
output, highlighting rules and reporting consent. A band plan resolves only
enabled rows against the selected source's center/rate; explicit plans remain
explicit. The runtime configuration does not persist derived offsets for a band
plan. Default frequency tables are version-1 data, not mutable network data.

The public PSK Reporter option is off by default. It requires a saved station
callsign, Maidenhead locator and explicit opt-in; the confirmation is bound to
that identity. Imported files cannot grant consent. The exporter only accepts
supported live decode events with verified context, not recordings. The
reported data includes the receiver call, grid, optional antenna and decoded
sender information. A UDP send counter records datagrams accepted by the local
socket, not confirmation by the collector.

UDP payloads are capped at 952 bytes. The sender and receiver templates are
included in the first three successful datagrams and refreshed hourly.
Partial batches wait at least 300 seconds plus positive jitter; a full packet
may flush earlier. A full sender call cannot be spotted again within five
minutes, even on a different mode/band, and unchanged observations are
suppressed for an hour. The pending limit is 2,048 spots; failed submissions
retry with backoff and expire after 15 minutes.

Protocol references: [PSK Reporter developer guide](https://pskreporter.info/pskdev.html),
[RFC 7011](https://www.rfc-editor.org/rfc/rfc7011), pinned WS 3.2.0
`Network/PSKReporterIPFIX.cpp:9–32,52–70,73–153,167–218,234–289` and
`Network/PSKReporter.cpp:35–43,73–85,148–175,284–325,380–419`.
The wire format is independently tested on loopback; public collector
acceptance is a separate field qualification. The reference fixture was captured
from WS 3.2.0, not from the TDIGI encoder.

## Scope gaps

- No editable AP flag: the WAV CLI sets its FT8 AP behavior internally
  (`lib/jt9.f90:148–149,353–356`); Fast/Normal/Deep use `-d 1/2/3`.
- Local audio is listening output only. Soundcard IQ input belongs to a
  later source increment. Physical devices still require field qualification.
- Linux clock status observes systemd-timedated NTP synchronization; Windows
  reports unavailable. Neither derives a clock error from decoded DT.
- Palette follows mockup 1 exactly (Edmund t612u); grid and DXCC use its
  existing novelty color pair. Highlight novelty means heard in this session and is not a logged contact,
  worked-before, or award determination.
- No TX audio, rig/CAT/PTT/Hamlib, macros or automatic QSO sequences; no log
  uploads, registry lookups, public TCP reporting, ADIF or QSO output.
- Local WSJT-X UDP monitoring is deferred until the independent status /
  heartbeat and multi-slice ordering fixtures are complete.

Written by gpt-6.2-sol in Codex on behalf of Edmund.
