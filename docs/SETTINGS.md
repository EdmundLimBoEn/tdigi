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
| `client_id` | `TDIGI` | 1–32 characters. |
| `multicast_ttl` | `1` | IPv4 multicast only; 1 stays on the local network. |

Messages sent: Heartbeat (0) every 15 s and on enable, Status (1) before a
client's first decode, on dial/mode change and with every heartbeat, Decode (2)
for every FT8/FT4 decode (`~` / `+`; replays are flagged off-air), Close (6)
when output is turned off, reconfigured or a session ends, and QSO Logged (5)
plus Logged ADIF (12) when a contact is logged through the `wsjtx_log_qso`
command. Each FT8/FT4 slice is its own client: the first slice in a session uses
the client ID and later ones add `-2`, `-3`… so listeners keep per-band state.
CW, RTTY, PSK31, Olivia and JS8 decodes are not sent; WSJT-X listeners cannot
parse them. TDIGI never reads datagrams sent back (Reply, Halt Tx, Free Text,
Location…), so click-to-call from GridTracker does nothing. Status TX fields are
always "not transmitting".

Counters show datagrams accepted by the local socket, queue drops and the last
socket error; they do not confirm delivery.

## Desktop transmission

New profiles and imported configurations start with transmission and
automatic sequencing off. A trusted local profile can retain transmit
settings across restarts. Each Arm permits at most one transmission
and expires after 60 seconds. Closing the application clears it.

The default desktop build includes FT8 and FT4 transmit support, audio
output and PTT control. The desktop exposes Arm and Stop. A separate
`tx_send` command queues a message, but the current interface has no
Send control. Arming requires an eligible live receiver, transmit enabled
in the profile, a callsign, operator confirmation and a registered global
Stop shortcut. Replay cannot arm. On Linux, TDIGI skips shortcut registration
under Wayland, so arming is unavailable there.

Generating transmit audio requires a `jt9` that supports TDIGI’s
`--tdigi-tx-wave` option. The Linux AppImage, Windows installer and macOS app
bundle this adapter. The Debian and Arch packages use system WSJT-X for
reception and omit the adapter. Arm does not check encoder support. The
send command prepares the waveform before opening the audio output or
acquiring PTT.

## Scope gaps

- The WAV decoder controls FT8 AP internally. The bundled adapter sets it
  in [`jt9.f90`](../packaging/ws/patches/jt9.f90). Fast, Normal and Deep
  select `-d 1`, `-d 2` and `-d 3` respectively.
- The IC-7760 source takes receive audio alongside CI-V. Its dedicated
  I/Q stream is unsupported. Physical devices still require field qualification.
- Linux clock status observes systemd-timedated NTP synchronization; Windows
  reports unavailable. Neither derives a clock error from decoded DT.
- Palette follows mockup 1 exactly (Edmund t612u); grid and DXCC use its
  existing novelty color pair. Highlight novelty means heard in this session and is not a logged contact,
  worked-before, or award determination.
- Logged contacts can go to WSJT-X UDP listeners. The desktop does
  not provide ADIF file export.

Written by gpt-6.2-sol in Codex on behalf of Edmund.
