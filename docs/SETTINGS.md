# Receiver settings and spotting

The desktop owns `config.yaml` in its Tauri app-config directory. A legacy
versionless YAML or the former `last-receiver.json` is migrated in memory;
explicit Apply saves the version-1 document. Imported file paths are resolved
relative to their original configuration. A trusted legacy desktop decoder
fallback path is preserved; arbitrary imported settings cannot grant fallback
execution. CLI reads do not write the profile.

Reload Settings also reads the legacy receiver until the first YAML save.
If the active profile disappears, Reload keeps the current receiver and
reports an error. Restore the file before trying again. Once this instance
has loaded or saved YAML, it will no longer fall back to the older JSON.

The document contains station identity, region, source, one receive plan
(explicit slices or a band), working-frequency overrides, decode depth, listening
output, highlighting rules and reporting consent. A band plan resolves only
enabled rows against the selected source's center/rate; explicit plans remain
explicit. The runtime configuration does not persist derived offsets for a band
plan. Default frequency tables are version-1 data, not mutable network data.

The IC-7760 supplies audio at the dial reported by the selected receiver.
Its band plan uses only enabled working frequencies on that exact dial.
For example, selecting the radio at 14.074 MHz on the default 20 m plan
receives FT8. Tune to 14.080 MHz and select the source again to receive
FT4. Explicit audio slices still require zero offset.

Write switches as YAML booleans, for example `enabled: false`. Older
versions also accepted quoted text for some switches. If a hand-edited
profile fails to load, remove the quotes around `true` or `false`.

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
suppressed for an hour. Up to 2,048 spots can wait for submission. The
exporter retries with backoff and drops each spot after 15 minutes in the
queue, even if the system clock moves backwards. At each send it also checks
that the observation is no more than 15 minutes old in UTC. A slot up to
15 seconds ahead of the clock can enter the queue, but waits until its
observation time before it can be sent. Each queued sender keeps the first
observation and at most one newer alternative. If the original is too old
at export, the newer observation can take its place without extending the
queue time. Only one report per queued sender can be sent.

Protocol references: [PSK Reporter developer guide](https://pskreporter.info/pskdev.html),
[RFC 7011](https://www.rfc-editor.org/rfc/rfc7011), pinned WS 3.2.0
`Network/PSKReporterIPFIX.cpp:9–32,52–70,73–153,167–218,234–289` and
`Network/PSKReporter.cpp:35–43,73–85,148–175,284–325,380–419`.
The wire format is independently tested on loopback; public collector
acceptance is a separate field qualification. The reference fixture was captured
from WS 3.2.0, not from the TDIGI encoder.

## WSJT-X UDP output

Reporting > WSJT-X UDP sends the WSJT-X network protocol (NetworkMessage.hpp,
schema 2 header, schema 3 advertised) so GridTracker, WRL Logger, JTAlert,
MacLoggerDX, Log4OM, Wavelog/Cloudlog bridges and N1MM's WSJT-X listener can
follow TDIGI live. It is off by default and imported files cannot turn it on.

| Setting | Default | Notes |
| --- | --- | --- |
| `reporting.wsjtx_udp.enabled` | `false` | |
| `host` | `127.0.0.1` | Numeric IPv4/IPv6 unicast, or an IPv4 multicast group such as `224.0.0.1` or `239.255.0.1`. No DNS lookups. |
| `port` | `2237` | |
| `client_id` | `TDIGI` | 1–32 Unicode characters after trimming surrounding whitespace and leading byte-order marks (U+FEFF). Combining marks count separately. Embedded control characters are rejected. |
| `multicast_ttl` | `1` | IPv4 multicast only; 1 stays on the local network. |

Messages sent: Heartbeat (0) every 15 s and on enable, Status (1) before a
client's first decode, on dial/mode change and with every heartbeat, Decode (2)
for every FT8/FT4 decode (`~` / `+`; replays are flagged off-air), Close (6)
when output is turned off, reconfigured or a session ends, and QSO Logged (5)
plus Logged ADIF (12) when a contact is logged through the `wsjtx_log_qso`
command. Each FT8/FT4 slice is its own client: the first slice in a session uses
the client ID and later ones add `-2`, `-3`… so listeners keep per-band state.
If you enable output during reception, TDIGI announces the current dial and
mode of each active FT8/FT4 slice in session order, even before any decodes.
CW, RTTY, PSK31, Olivia and JS8 decodes are not sent; WSJT-X listeners cannot
parse them. TDIGI never reads datagrams sent back (Reply, Halt Tx, Free Text,
Location…), so click-to-call from GridTracker does nothing. Status TX fields are
always "not transmitting".

Each client starts with a Heartbeat. If the first one fails locally,
TDIGI skips that client's dependent packets and tries the Heartbeat again
on the next event for that client or the next periodic refresh. The skipped
packets count as drops and are never replayed. Other clients keep working.

Changing the listener address or client ID discards queued decodes and
logged contacts for the previous listener. The new listener gets the current
receivers in session order, including quiet receivers. Turning output off
also clears queued receiver state. A socket write already in progress can
still complete. At the same listener, queued decodes keep the station
callsign and grid in effect when TDIGI accepted them. When the queue is
full, logging a contact returns an error so you can retry.

Counters show local socket acceptance, drops and the last error. UDP cannot
confirm delivery to a listener.

## Decoder profiles in wideband plans

For wideband IQ with `receive_plan: {kind: band, meters: 20}`, add one
`working_frequencies` row per desired JS8 speed in the saved YAML profile.
For example, two rows can share a dial while keeping separate slot timing.

```yaml
working_frequencies:
  - {region: 3, meters: 20, mode: JS8Call, dial_hz: 14078000, enabled: true}
  - {region: 3, meters: 20, mode: JS8Fast, dial_hz: 14078000, enabled: true}
```

Use the station’s region and a dial inside the receiver’s passband.
`JS8Turbo` and `JS8Slow` work the same way. Hiding `JS8Call` hides all
four speeds. Install the [JS8 helpers](../helpers/js8/README.md) before
receiving. The default rows, desktop Add button and separate KiwiSDR
band presets are unchanged.

You can also add rows for `RTTY`, `PSK31`, `OLIVIA` (8/500) and
`OLIVIA16` (16/500). These use the built-in decoders. The two Olivia
profiles can share a dial. Hiding `OLIVIA` hides both profiles, while
hiding `OLIVIA16` leaves 8/500 available.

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
  uploads, registry lookups, public TCP reporting or ADIF file export (logged contacts go only to WSJT-X UDP listeners).

Written by gpt-6.2-sol in Codex on behalf of Edmund.
