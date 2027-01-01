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

If a live band change fails during receiver readback, you can retry the
requested band. Saving station preferences or turning off PSK Reporter
keeps the previous receiver and receive plan in `config.yaml`. Reload Settings
restores that saved receiver. To remember the new band, explicitly apply
the receiver settings or make a successful band change.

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
when output stops, a session ends or the target or ID changes, and QSO Logged (5)
plus Logged ADIF (12) when a contact is logged through the `wsjtx_log_qso`
command. A logged contact includes its transmit frequency and, when it
falls in one of the 33 [ADIF bands](https://www.adif.org/318/ADIF_318.htm#Band_Enumeration),
its band name. Desktop award lookups use the received frequency (dial
plus audio offset) and the same band names. The list of tuning presets
is unchanged.

Each FT8/FT4 slice is its own client. The first slice in a session uses
the client ID and later ones add `-2`, `-3`… so listeners keep per-band state.
If you enable output during reception, TDIGI announces the current dial and
mode of each active FT8/FT4 slice in session order, even before any decodes.
CW, RTTY, PSK31, Olivia and JS8 decodes are not sent; WSJT-X listeners cannot
parse them. TDIGI never reads datagrams sent back (Reply, Halt Tx, Free Text,
Location…), so click-to-call from GridTracker does nothing. Status TX fields are
always "not transmitting".

When you change the target or client ID, TDIGI sends Close using the previous
target and multicast TTL before announcing the new configuration. Changing
only the TTL keeps the client IDs and refreshes Heartbeat and Status with
the new TTL.

If a KiwiSDR disconnects during a multi-receiver session, TDIGI sends Close
for that receiver’s active clients after its queued decodes. Other receivers
keep their client IDs and dials. The configured ID stays available for logging,
and a reconnected receiver can reuse a free ID with fresh Status.

Each client starts with a Heartbeat. If the first one fails locally,
TDIGI skips that client's dependent packets and tries the Heartbeat again
on the next event for that client or the next periodic refresh. If TDIGI
cannot encode or send a client's Status, it skips that client's dependent
Decode and retries Status before the next Decode. Other clients keep working.

Changing the listener address or client ID discards queued decodes and
logged contacts for the previous listener. The new listener gets the current
receivers in session order, including quiet receivers. Turning output off
also clears queued receiver state. A socket write already in progress can
still complete. At the same listener, queued decodes keep the station
callsign and grid in effect when TDIGI accepted them. When the queue is
full, logging a contact returns an error so you can retry.

TDIGI never replays skipped packets. The drop counter includes these packets
and commands rejected when the queue is full. The other counters show local
socket acceptance and errors. UDP cannot confirm delivery to a listener.

## Award imports and highlights

You can use Stop while the desktop checks award status or imports an ADIF
log or country list. Closing the app waits for accepted imports to finish.
Imports do not change the saved receiver settings or highlighting rules.

The feed checks new calls in batches. If more calls arrive during a lookup,
the next batch includes them. After a successful import or QRZ update, the
feed checks the current history again, even when no new calls have arrived.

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

When you switch bands during reception, TDIGI checks `jt9` only if the new
plan includes FT8 or FT4. If that check fails, the receiver stays on the
current band. You can switch to JS8 or the built-in modes without installing
`jt9`.

## Desktop transmission

New profiles and imported configurations start with transmission and
automatic sequencing off. A trusted local profile can retain transmit
settings across restarts. Each Arm permits at most one transmission
and expires after 60 seconds. Closing the application clears it.

The default desktop build includes FT8 and FT4 transmit audio and
push-to-talk (PTT) control. Arming requires a live receiver that supports
transmission, a profile with transmission enabled, a callsign, operator
confirmation and a registered global Stop shortcut. Replay cannot arm.
On Linux, TDIGI skips shortcut registration under Wayland, so arming
is unavailable there.

Arming alone sends nothing. The desktop has single-message controls for
IC-705, [OpenHPSDR](OPENHPSDR.md) and TCI. Which controls appear depends
on the active receiver. The IC-705 confirmation dialog shows the mode
and dial frequency. If the dial changes, check the current frequency
before making a new request.

Generating transmit audio requires a `jt9` that supports TDIGI’s
`--tdigi-tx-wave` option. The Linux AppImage, Windows installer and macOS app
bundle this adapter. The Debian and Arch packages use system WSJT-X for
reception and omit the adapter. Arm does not check encoder support.
TDIGI prepares the waveform before starting audio or requesting PTT.

### Receive periods and FT8 or FT4 replies

**All** shows separate panes for each mode. Use the mode tabs to focus on
one pane, or **Panes** to show and hide individual modes. The UTC column
marks even slots **E** and odd slots **O**. FT8 uses 15 seconds and FT4
uses 7.5 seconds. JS8Call uses 15, 10, 6 or 30 seconds for Normal, Fast,
Turbo or Slow. Each UTC minute starts on an even slot.

Use **All**, **Even** or **Odd** in a pane to filter its messages. Both
summaries follow the global message filter and stay visible when you
choose a single period. Each DXCC prefix counts as new
once, in the period where it first appears in the displayed receive
history. This measures first appearances in the current view, independent
of your logbook. Pane headers omit unavailable statistics.
**Rare** counts distinct entities in each period from the
[1 February 2026 CQ-PA top ten, page 22](https://vrza.nl/files/cqpa-preview/CQ-PA_2026-02%20final.pdf#page=22).
This fixed offline snapshot uses CTY primary prefixes. A station heard
on both periods can contribute to both rare counts. No ranking service
is contacted. The median uses only known distances. A tilde indicates
that at least one estimate used a country centre.

For a directed message such as `K1ABC K0EDL OJ11`, TDIGI looks for the
latest reliable live decode **from K1ABC** on the current mode and dial.
It transmits in the opposite period, even when preparation takes more
than one slot. If there is no match, wait for another decode and arm
again. With TCI or OpenHPSDR, select a live signal and choose **Prepare
reply** to fill the message field. With native IC-705 or G90 control,
select the signal before opening **Send message**. Check the text before
sending. Preparing a reply never arms or sends it.

When you type your own CQ, including a directed CQ such as `CQ DX K0EDL
OJ11`, **CQ period** defaults to the period with fewer reliable decodes.
The profile's `transmit.parity` breaks ties, including an empty history.
Choose **Even** or **Odd** to override it. To listen for a station heard
in even periods, call CQ in odd periods.

For the CLI, save the current receiver's `tdigi m1 live --jsonl` output to
a fresh file for each session. Include your usual receiver options.
Inspect the last 500 records without transmitting using

```sh
tdigi m1 periods --mode ft4 --dial-hz 14080000 --grid OJ11 --input session.jsonl
tdigi m1 periods --mode js8 --period odd --input session.jsonl
```

Choose `--mode ft8`, `ft4` or `js8`. The report includes E/O markers.
Read a regular JSONL file with at most 64 KiB per line, including the newline.
`--period all|even|odd` filters rows and keeps both summaries. JS8 uses
the recorded profile and only structured DX information. The report
also accepts replay JSONL. It uses the bundled country data for FT8 and FT4
and reports unknown values as `null`. Omit `--dial-hz` to include all
dials for the selected mode. Omit `--grid` if distances are unknown.

For `tci-send` and `openhpsdr-tx`, supply `--observations session.jsonl`
for directed messages or to choose the quieter CQ period. Use only a
current file from one receiver. The CLI checks mode, dial, live
provenance, confidence and the last recorded RF epoch. The file does
not identify the physical receiver. For your own CQ only, pass
`--cq-period even` or `--cq-period odd` to override the choice.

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

## QRZ Logbook uploads

Under **Settings → Reporting**, enter your logbook API key. **Test key**
shows the owner and QSO count without saving. Choose **Save key**, select
**Upload completed QSOs to QRZ Logbook**, then **Apply settings**. The default
is off. The key is shared with award sync and the CLI. TDIGI uses the OS
credential store. If the store is unavailable when saving on Linux or macOS,
TDIGI writes a separate `qrz.key` in its config directory with mode `0600`.
The key is never part of the YAML profile.

In Call history, select a signal, choose **Log completed QSO…**, check the
station, UTC times, transmit frequency and reports, then choose **Log QSO**.
**Upload to QRZ** requests a single upload even if automatic uploads are off.
The WSJT-X announcement still runs when configured. Receiving a signal or
sending a message by itself does not log a contact. SWL records are skipped.

The desktop retries queued contacts while uploads are enabled. Delays start
at 30 seconds and double up to an hour. Disabling pauses retries. The shared
application data directory holds `qrz-outbox.sqlite3`. Success removes the
ADIF payload and keeps the call, UTC date, start time and band to prevent
resubmission. Check the selected call's QRZ history for failure details.
The saved key selects the destination for pending contacts, so check the
outbox before switching logbooks.

The CLI uses the same settings flag, `reporting.qrz_upload: true`, in a
trusted station profile. For example, with this contact in `contact.json`

```json
{"dxCall":"K1ABC","dxGrid":"FN31","mode":"FT8","txFrequencyHz":14075512,
 "timeOn":"2026-12-30T04:00:00Z","timeOff":"2026-12-30T04:01:30Z",
 "reportSent":"-08","reportReceived":"-12"}
```

`tdigi log-qso --settings config.yaml contact.json log.adi` appends to
the local ADIF file and attempts upload if enabled. The station callsign
and grid default to the profile. After an upload error, retry via the
outbox to avoid appending another local copy.

- `tdigi qrz status` tests the saved key.
- `tdigi qrz upload log.adi` queues a complete file and attempts each contact.
- `tdigi qrz outbox` lists pending contacts and failure reasons.
- `tdigi qrz outbox --retry` retries pending contacts immediately.

## Read-only DX cluster

In General settings, enter My Call and turn on **Connect using My Call**.
The default node is SARTS (Singapore) at `dxc.sarts.dcs1.biz:7300`.
Choose Custom for another telnet host and port. Telnet sends the station
call in clear text. The cluster is off by default and stays off when
importing a receiver file. The optional history request sends `sh/dx 30`
once after login. Keep-alive uses TCP probes.

```yaml
cluster:
  enabled: false
  custom: null
  backfill: false
```

Spots retains the latest 300 reports in memory across reconnects.
The band and mode filters also apply to waterfall markers. Multiple
calls on one frequency share a marker. Click again to cycle through them.
A click selects the call in the inspector and moves Listen within the
running receiver's usable span, preserving its audio on/off state.
Out-of-span spots can still be inspected. TDIGI leaves the RF center alone.

The CLI command explicitly starts one read-only feed without changing the
desktop setting. It uses the saved station, cluster, countries and award
store. Override the station or endpoint for this run with `--call CALL` or
`--cluster HOST:PORT`. Stop with Ctrl+C.

```sh
tdigi spots --band 20m --needed --json
```

JSON Lines includes frequency in Hz and kHz, UTC, the optional trailing
locator, and DXCC award flags. Mode comes from the comment. Without an
explicit mode, a spot never earns new-mode credit. Credit is checked in
order of new entity (`needed`), `new_band`, `new_mode`, then `worked`.
An empty log counts known entities as needed. Unresolved DXCC codes
are `unknown`. Needed only includes the first three categories.
