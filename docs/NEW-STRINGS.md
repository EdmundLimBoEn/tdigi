# New or changed user-facing strings

## IC-7760 radio scope

| Context | English placeholder |
| --- | --- |
| Receiver settings | Waterfall · Off · USB audio only · Radio scope · USB audio · RX only |
| Selection help | Radio display only, no I/Q. Decode from USB audio. Click the waterfall to tune the selected VFO. |
| Source and status | Icom IC-7760 radio scope · USB audio · {port} / IC-7760 radio scope / IC-7760 · USB audio |
| Waterfall | Radio scope · No I/Q · Click to tune VFO / Waiting for radio scope / RX only · Click to tune VFO |
| Receiver details | Scope / Audio / IC-7760 radio scope · no I/Q · MHz / IC-7760 radio display · USB audio decoding · RX only |
| Click rejected | Radio scope unavailable. / Scope changed. Click the current waterfall again. |
| CI-V errors | Invalid IC-7760 scope {mode, span, edges, edge number, switch} / Could not confirm IC-7760 scope restoration: {error} |
| CLI | Stream IC-7760 display rows over controller USB CI-V until Ctrl-C. / Controller USB CI-V serial device (virtual port A by default). / Emit one JSON object per sweep, with 689 raw display levels (0–200). |

## IC-7760 RF deck I/Q

| Wording | Where it appears |
| --- | --- |
| Icom IC-7760 · Main I/Q (USB 3) | Source picker |
| RF deck USB 3 · Receive only | Connection instructions |
| Connect the rear USB 3 port and tune Main on the radio. The waterfall follows Main at 1.92 MS/s with about 1.66 MHz of usable bandwidth. | Source picker help |
| IC-7760 Main I/Q | Receiver status |
| Main VFO | RF center before connecting |
| Tune Main on the IC-7760. Receive only. | Radio status |
| Tune Main on the IC-7760 and select a slice offset. | Band preset error |
| IC-7760 I/Q capture lost. Check USB and restart receive. | Capture error |

## DX cluster

| Where | English placeholder |
| --- | --- |
| General settings | DX cluster · Connect using My Call · Node · SARTS (Singapore) · Custom · Host and port · localhost:7300 · Load the last 30 spots on connect |
| Disclosure | Read-only. Your call sign is sent to the node over unencrypted telnet. |
| Validation | Enter My Call above to see spots. · Enter a valid My Call in General settings to use the DX cluster. · Enter the cluster host and port, for example localhost:7300. |
| Activity | Spots · DX cluster spots · UTC · SGT · Freq (kHz) · DX call · Band · Mode · DXCC · Award · Spotter · Comment |
| Filters | Spot band · All bands · Spot mode · All modes · Needed only · Cluster settings |
| Empty states | Turn on the DX cluster in General settings to see spots. · Waiting for spots… · No spots match these filters. |
| Awards and marker details | Needed · New band · New mode · Worked · Unknown · Unknown DXCC · via {spotter} · {call} +{count} |
| Listen | Start receive to tune Listen. · Outside the current receive span. |
| Status | DX cluster off · DX cluster connecting · DX cluster connected · DX cluster reconnecting · DX cluster unavailable |
| Connection details | No cluster address found · Cluster login timed out · Cluster disconnected · DX cluster disconnected ({reason}). Retrying… |
| CLI | Stream read-only DX cluster spots using the desktop station profile · Override the saved cluster (default SARTS, Singapore) · Override My Call for this connection · Write one JSON object per spot, including DXCC award status · Show only this ADIF band, e.g. 20m · Show only new entities, bands or modes |
| CLI errors | Cannot locate desktop settings · Cannot locate desktop awards · Use an ADIF band such as 20m |

## Session recording

| Wording | Where it appears |
| --- | --- |
| Record / Stop recording | Receive toolbar toggle |
| Save to Downloads/TDIGI Sessions | Record tooltip |
| ● HH:MM:SS · {count} dropped | Elapsed time and optional dropped write count |
| Session recording / Include raw IQ in the next recording | General settings, off by default |
| Allow about 16 MB/s at 2.048 Msps. Audio and decodes are always saved. | Disk usage warning |
| Save decodes and receive audio under DIR (default: Downloads/TDIGI Sessions) | CLI `--record [DIR]` |
| Include raw IQ (allow about 16 MB/s at 2.048 Msps) | CLI `--record-iq` |
| Recording dropped {count} writes | CLI summary |
| Recording failed: {error} / Recording recovery failed: {error} | Storage errors |
| Cannot locate Downloads / Already recording / Start receive before recording / No active receive plan / Invalid recording frequency | Start errors |
| Raw IQ is unavailable for audio input / Raw IQ is unavailable for WAV input | Unsupported source |
| Recording writer panicked / WAV size limit reached | Writer errors |

## Xiegu G90

| Context | English placeholder |
| --- | --- |
| Preset and status | Xiegu G90 · Following Xiegu G90 in USB-D · Untested on hardware |
| Setup | Untested on hardware. Connect ACC on the body and COMM on the head. Receive first in USB-D. Test PTT at low power into a dummy load. |
| Manual override | Check the detected pair or choose the audio input and CAT port manually for CE-19. |
| Discovery | Find DE-19 · Looking for a DE-19… · Possible DE-19 found. Check both devices before starting. · No unique DE-19 pair. Choose the audio input and CAT port manually. |
| TX settings | Xiegu G90 transmit · PTT method · CAT · RTS on CAT port · Enable G90 PTT |
| TX reminder | Untested on hardware. Check the output, simplex and USB-D. Verify release into a dummy load. |
| CAT | The radio did not identify as a Xiegu G90. Check the CAT port and address. · Use the selected G90 VFO. · G90 frequency must be between 500 kHz and 30 MHz. |
| Mode | Cannot verify G90 USB-D. Check U-D support and firmware before restarting. · Invalid mode reply. · Return the G90 to receive before changing mode. · Choose mono audio for the Xiegu G90. |
| TX checks | Check G90 dial, simplex and USB-D. · PTT deadline elapsed |
| CLI | xiegu-g90 (untested on hardware, DE-19 auto-detect) · Two hexadecimal digits overriding the CI-V preset address · Xiegu G90 is untested on hardware. Following the dial in USB-D. |
| CLI discovery | No unique DE-19 pair. Specify --cat-port and --device. · Specify both --cat-port and --device to override DE-19 detection. · Native CAT requires --cat-port. |

## CLI audio input discovery

| Key | Placeholder | Context |
| --- | --- | --- |
| `cli.list_audio_inputs` | List audio input IDs and names as JSON, then exit | Help for `audio-inputs --json`. |
| `cli.audio_input_info` | Show the default sample rate and channel count for one input as JSON, then exit | Help for `audio-inputs --info <ID>`. |
| `cli.audio_input_fields` | `audio_device`, `name`, `rate`, `channels`, `default` | JSON fields and the system default input ID. |
| `cli.audio_input_scan` | Could not list audio inputs: {error} | Audio backend failed to enumerate devices. |
| `cli.audio_input_inspect` | Could not inspect audio input: {error} | Audio backend could not open the selected input or report its format. |

## Windows receiver scan

When the native runtime is missing or incompatible, show “TDIGI could not load SoapySDR 0.8. Repair the Windows installation or set SOAPY_SDR_ROOT to a compatible 64-bit installation and restart TDIGI.”
## CLI public PSK Reporter spots

| String | Context |
| --- | --- |
| `--psk-reporter <CALL> <GRID>` | Live CLI option requiring `--config`. |
| PSK Reporter will publicly share the receiving site's call, locator and received stations for this run. Match the saved CALL and GRID. For KiwiSDR use the receiver's locator. | Live help. |
| `--psk-reporter requires CALL and GRID` | Missing or extra identity values. |
| PSK Reporter requires a readable, valid settings profile | Profile read or parse failed. |
| PSK Reporter requires one SoapySDR or KiwiSDR receiver | Unsupported source or multiple receivers. |
| PSK Reporter requires a valid receiving-site callsign and locator | Invalid command-line identity. |
| PSK Reporter: valid My Call and My Grid and explicit confirmation required | Existing settings validation when the saved identity differs. |
| PSK Reporter requires an enabled FT8 or FT4 slice | No eligible mode remains. |
| PSK Reporter requires verified live tuning | The opened source failed the live or frequency check. |
| `PSK Reporter: {sent} sent (UDP), {unsent} unsent, {duplicates} duplicates` | Per-run spot counts on stderr. |
| `tdigi: {error}` | Existing CLI error format also used for a failed decode or warning write. |

## Transmit controls

Working English placeholders for Edmund to revise. Defined in `crates/tdigi-core/src/transmit/text.rs` and `TX_TEXT` in `crates/tdigi-app/ui/transmit.js`.

| Key | Placeholder | Context |
| --- | --- | --- |
| `tx.idle` | Not transmitting | No transmission is active. |
| `tx.watchdog_idle` | Watchdog off | Watchdog is not currently armed. |
| `tx.watchdog_armed` | Watchdog on | Watchdog is armed during PTT and audio transmission. |
| `tx.watchdog_expired` | The transmit watchdog expired before PTT release was confirmed. | `crates/tdigi-core/src/transmit/controller.rs` reports late confirmation only when both PTT and audio have stopped. |
| `tx.arm` | Arm TX | Arm button for one transmission. |
| `tx.armed` | Armed for one transmission | Arm is active for one transmission. |
| `tx.stop` | Stop TX | Always-visible stop button, also shown in the settings dialog. |
| `tx.stop_hotkey` | Stop transmitting (Ctrl+Alt+Shift+T). Not available on Linux Wayland. | Global stop shortcut, Ctrl+Alt+Shift+T. Linux Wayland does not currently support this shortcut. |
| `tx.licence_confirmation` | Confirm you hold an amateur licence that covers this band and mode. Arm one transmission? | Licence attestation shown before arming. |
| `tx.arm_required` | Arm TX before sending. | Send attempted without a valid arm, or an Arm request failed and a status check confirmed the session is unarmed. |
| `tx.status_unavailable` | Transmit status unavailable. | A status check failed. Arm stays disabled until a fresh status arrives. |
| `tx.hotkey_unavailable` | Transmit unavailable: the stop shortcut could not be registered. | The global stop hotkey could not be registered, so transmit is unavailable. |
| `tx.release_unconfirmed` | PTT release not confirmed. Press Stop again. | PTT release is uncertain, including when both outputs are uncertain or the Stop command failed to respond. A missing Stop response keeps this warning visible until Stop succeeds. |
| `tx.audio_stop_unconfirmed` | Audio stop not confirmed. Transmit remains blocked. | PTT release was confirmed, but the audio output could not confirm that it stopped. |
| `tx.transmitting` | Transmitting | PTT keying or audio transmission is in progress. |
| `tx.stopped` | Stopped | The operator stopped the transmission. |
| `tx.busy` | A transmission is already active. | A transmission is already active. |
| `tx.not_enabled_or_no_call` | Transmit is off or no callsign is set. | Transmit is disabled or the station callsign is empty. |
| `tx.no_output` | Choose a transmit audio output. | No transmit audio output device has been selected. |
| `tx.receiver_unavailable` | Receiver unavailable. Start receiving and try again. | The current receive session is unavailable, stale, or changing. |
| `tx.ptt_unavailable` | PTT unavailable. Check the PTT settings. | The selected PTT backend is not available. |
| `tx.unsupported_mode` | This mode cannot transmit. | The requested mode has no transmit encoder. |
| `tx.invalid_message` | This message cannot be sent in this mode. | The message cannot be encoded as a supported standard message. |
| `tx.sender_mismatch` | The sending callsign must match My Call in Station Details. | The desktop Send command rejected a different sender or a mismatched /P or /R suffix. |
| `tx.preparing` | Preparing transmission | The application is preparing a transmission. |
| `tx.failed` | Transmission failed. | The transmission failed before completion. |
| `tx.scheduled` | Waiting for the next slot | A transmission is waiting for its UTC slot. |
| `tx.complete` | Transmission complete | The transmission completed and PTT was released. |
| `tx.audio_file_type` | not a regular file: {path} | Encoder output must be a regular file. The shared file reader reports the path of an unsupported file type. |
| `tx.band_unavailable` | Transmit is not allowed on this frequency. | Dial or offset is outside the allowed transmit band, or the IC-7760 dial moved. |
| `tx.invalid_waveform` | Transmit audio is silent or out of range. Check the level and encoder. | Encoder output contains only zero samples or exceeds the permitted amplitude after conversion. |
| `tx.invalid_settings` | Invalid transmit settings. Check level, offset, watchdog and device. | Transmit audio level, offset, watchdog, or device identifier is invalid. |
| `tx.invalid_ptt_address` | Invalid CAT address. Use a numeric IP and port. | The CAT PTT address is not a numeric socket address. |
| `tx.invalid_ptt_port` | Invalid PTT serial port. | The serial PTT port is empty or contains invalid text. |

## WSJT-X UDP output

Working English placeholders for Edmund to revise. Defined in `crates/tdigi-app/ui/index.html`, `crates/tdigi-app/ui/preferences.js`, `crates/tdigi-cli/src/wsjtx.rs` and `WsjtxUdpSettings` / `LoggedQso::validate` in `crates/tdigi-core`.

| Key | Placeholder | Context |
| --- | --- | --- |
| `wsjtx.heading` | WSJT-X UDP | Reporting tab section heading. |
| `wsjtx.description` | Sends FT8 and FT4 decodes, status and logged contacts to GridTracker, WRL Logger and other apps that accept WSJT-X UDP. Requests sent back are ignored. | Section description. |
| `wsjtx.enable` | Send WSJT-X UDP messages | Enable checkbox. |
| `wsjtx.host` | Server address | Host field label. |
| `wsjtx.port` | Port | Port field label. |
| `wsjtx.client_id` | Client ID | Client ID field label. |
| `wsjtx.ttl` | Multicast TTL | Multicast TTL field label. |
| `wsjtx.target` | Sending to | Status row; value is the address, or "Off". |
| `wsjtx.off` | Off | Status value when output is disabled. |
| `wsjtx.clients` | Client IDs | Status row listing active client IDs. |
| `wsjtx.sent` | Sent (UDP) | Datagrams accepted by the socket. |
| `wsjtx.dropped` | Dropped | Packets skipped because the queue was full or an earlier required packet could not be sent. |
| `wsjtx.last_send` | Last send (UTC) | Timestamp of the last datagram. |
| `wsjtx.last_error` | Last error | Last socket or encoding error. |
| `wsjtx.short_send` | WSJT-X UDP sent {sent} of {expected} bytes | The socket accepted only part of a datagram. |
| `wsjtx.form_host` | Enter a numeric IP address | Client-side check: empty host. |
| `wsjtx.form_port` | Port must be 1 to 65535 | Client-side port check. |
| `wsjtx.form_client_id` | Client ID must be 1 to 32 characters | Client-side client ID check. |
| `wsjtx.form_ttl` | Multicast TTL must be 1 to 255 | Client-side TTL check. |
| `wsjtx.invalid_host` | WSJT-X UDP host: enter a numeric IP address | Backend: host is not an IP literal. |
| `wsjtx.unsupported_host` | WSJT-X UDP host: use a unicast address or an IPv4 multicast group | Backend: 0.0.0.0, :: or IPv6 multicast. |
| `wsjtx.invalid_port` | WSJT-X UDP port: expected 1 to 65535 | Backend port check. |
| `wsjtx.invalid_client_id` | WSJT-X UDP client ID: expected 1 to 32 characters | Backend client ID check. |
| `wsjtx.invalid_ttl` | WSJT-X UDP multicast TTL: expected 1 to 255 | Backend TTL check. |
| `wsjtx.output_off` | WSJT-X UDP output is off | `wsjtx_log_qso` called while output is disabled. |
| `wsjtx.queue_full` | WSJT-X UDP queue is full. Try logging the contact again. | A logged contact could not be queued. |
| `wsjtx.start_failed` | WSJT-X UDP output could not start | Worker thread could not be created. |
| `cli.wsjtx_udp` | --wsjtx-udp <IP:PORT> | Send WSJT-X UDP status and FT8/FT4 decodes to this numeric address. |
| `cli.wsjtx_id` | --wsjtx-id | Base client ID for WSJT-X UDP output (default TDIGI). |
| `cli.wsjtx_ttl` | --wsjtx-ttl | IPv4 multicast time to live (default 1). |
| `cli.wsjtx_drain` | WSJT-X UDP output did not finish sending. | The send worker failed to finish before CLI exit. |
| `cli.wsjtx_lost` | WSJT-X UDP output lost messages ({dropped} dropped, {errors} errors). {last_error} | An outgoing queue or socket failed. |
| `wsjtx.qso_invalid_text` | Logged QSO: invalid text field | Logged contact has an over-long or control-character field. |
| `wsjtx.qso_invalid_call` | Logged QSO: invalid DX call | Logged contact DX call is not a callsign. |
| `wsjtx.qso_invalid_grid` | Logged QSO: invalid grid | DX or My grid is not a Maidenhead locator. |
| `wsjtx.qso_invalid_frequency` | Logged QSO: invalid frequency | TX frequency is zero. |
| `wsjtx.qso_time_order` | Logged QSO: time off is before time on | Time off precedes time on. |
| `wsjtx.qso_utc_range` | Use UTC dates from 1930 through 9999 for logged contacts. | One or both contact times fall outside ADIF's date range after UTC conversion. |

## macOS

| Key | Context |
| --- | --- |
| `macos.microphone` | Working placeholder in `Info.plist` for the microphone permission prompt. Edmund will rewrite it. |
| `macos.local_network` | Working placeholder in `Info.plist` for local receiver access on macOS 15 and later. Edmund will rewrite it. |

## Receive drivers and local SoapySDR receivers in the CLI

| Where | Text | Context |
| --- | --- | --- |
| `radio` | List receive drivers and inspect local SoapySDR receivers | Command help. |
| `radio list` | Show receive drivers and their availability in this build | Driver catalog help. |
| Driver catalog | `{id}    enabled    {label}`, `{id}    disabled    {label}` | Tab-separated. The ID and label come from the desktop receiver registry. |
| `radio scan` | List local receivers without probing them | Scan help. |
| `radio probe` | Inspect one receiver without starting a stream | Probe help. |
| `--driver <DRIVER>` | Driver name from tdigi radio scan | Required selector. |
| `--serial <SERIAL>` | Required when several receivers use this driver | Serial number from the scan. |
| `--channel <CHANNEL>` | Zero-based RX channel [default: 0] | Channel selection. |
| Scan and probe | `driver="{driver}" serial="{serial}" label="{label}"` | Receiver identity and the model name (`RTL-SDR Blog V4`, `RTL-SDR Blog V4 Lite`) or driver-supplied label. Scan and probe do not read tuner mode or bias tee power. |
| Probe | `RX channel: {channel} ({count} available)` | Selected channel and total RX channels. |
| Probe | `Sample formats: {formats}`, `Sample rates (S/s): {rates}`, `Frequencies (Hz): {frequencies}` | Advertised formats, rates and tuning ranges. |
| Probe | `Automatic gain: yes`, `Automatic gain: no`, `Manual gain (dB): {range}`, `Manual gain (dB): unavailable` | Gain controls. |
| Probe | `{minimum} to {maximum}`, `{minimum} to {maximum} (step {step})`, `not reported` | Continuous, stepped and missing ranges. Single values appear as numbers. |
| Empty scan | No local SoapySDR receivers found. | Modules loaded successfully but found no local receivers. |
| Mixed workspace features | (scan and probe unavailable) | SoapySDR reception is enabled in core but the CLI discovery feature is off. |
| Build without SoapySDR | Build tdigi-cli with --features soapy to scan or inspect local receivers. | Both commands require the optional feature. |

The CLI reuses the receiver labels, module diagnostics, selector errors and RX
capability errors from `tdigi-core/src/source/soapy.rs` listed below.

## macOS SoapySDR

Working placeholders; Edmund will rewrite them.

| Key | Context |
| --- | --- |
| `soapy.missing_runtime` | `tdigi-core/src/source/soapy.rs` `MISSING_RUNTIME`: shown when the Mac has no SoapySDR library. Currently: SoapySDR isn't installed on this Mac. In Terminal, run "brew install soapysdr soapyrtlsdr" (use your receiver's own module if it isn't an RTL-SDR), then restart TDIGI. |
| `soapy.no_modules` | `NO_MODULES`: a scan found nothing and no receiver plugins are installed. Currently: SoapySDR has no receiver modules installed. Install the module for your receiver (for example soapyrtlsdr for an RTL-SDR), then scan again. |
| `soapy.modules_rejected` | `no_receivers_message`: a scan found nothing and some plugins could not load. Currently: SoapySDR found no receivers, and it could not load: {file} ({loader error}). |
| `soapy.diagnostics` | Hidden `--soapy-diagnostics` command-line report (library version, search paths, plugin load results, devices). Developer output, not shown in the UI. |

## IC-705 CAT adapter

Working wording for review. The control adapter is available to core callers.

| Key | Placeholder |
| --- | --- |
| `ic705.option` | Icom IC-705 |
| `ic705.example.usage` | Usage: ic705-read PORT BAUD [RADIO_HEX]. Check USB SEND and keying in docs/RADIOS.md first. |
| `ic705.example.reading` | IC-705 selected VFO: {frequency} Hz {mode} DATA {on/off} FIL{filter} |
| `ic705.example.incomplete` | Incomplete IC-705 VFO settings. |
| `ic705.identity` | The radio did not identify itself as an IC-705. Check the CI-V address. |
| `ic705.address` | Choose a valid IC-705 CI-V address. |
| `ic705.frequency` | Choose a frequency within the IC-705 receive bands. |
| `ic705.vfo` | Choose the selected or unselected IC-705 VFO. |
| `ic705.mode` | Check the IC-705 mode, data setting and filter. |
| `ic705.reply` | Invalid IC-705 response. Reconnect before sending another command. |
| `ic705.duplex` | The IC-705 is in duplex mode. Split status is unavailable. |
| `ic705.changed` | The IC-705 settings may have changed. Read the radio again. |
| `ic705.power` | Choose an IC-705 power setting from 0 to 255. |
| `ic705.meters` | IC-705 meters are available only for the selected VFO. |
| `civ.level` | Invalid CI-V level. Check the radio response. |
| `civ.write` | CI-V could not send the complete command. Reconnect and try again. |
| `civ.busy` | CI-V input is still busy. Reconnect and try again. |
| `civ.ambiguous` | Ambiguous CI-V response. Reconnect before sending another command. |

## flrig CAT and PTT

| Context | Working English |
| --- | --- |
| Desktop tracking | Following flrig dial and mode |
| CLI option | Follow the flrig dial and sideband (default 127.0.0.1:12345) |
| CLI tracking | USB audio {rate} Hz, flrig, offset={offset:+} Hz · flrig: {dial} Hz {sideband} · flrig: {dial} Hz |
| Settings | Choose either rigctld or flrig for dial tracking. · Invalid flrig settings. Check the address, port and timeout. |
| Probe | No radio connected. Check flrig and enable XML-RPC. |
| Transport | Connection failed. Check the flrig address and port. · flrig timed out. Check the connection. |
| Protocol | Invalid flrig response. Check the XML-RPC server. · flrig HTTP request failed. Check the XML-RPC port. · flrig rejected the XML-RPC command. |
| Readback | flrig did not confirm the requested frequency. · flrig did not confirm split mode. · flrig did not confirm PTT. |
| Capability | Power control is unavailable through flrig. |

## rigctld CAT adapter

These keys need Edmund's wording before the adapter is exposed in the UI.

| Key | Context |
| --- | --- |
| `rigctld.option` | Control-adapter name. |
| `rigctld.timeout` | A connection or command exceeded its deadline. |
| `rigctld.transport` | The daemon connection failed or closed. |
| `rigctld.invalid_reply` | The daemon returned malformed or unexpected data. |
| `rigctld.rejected` | The daemon rejected a command; the Hamlib error code follows the key. |
| `rigctld.invalid_config` | The endpoint or timeout is invalid. |
| `rigctld.receiver` | The requested receiver is not the daemon's current VFO. |
| `rigctld.frequency` | The requested frequency is invalid. |
| `rigctld.mode` | The mode, data mode, or filter request is unsupported. |
| `rigctld.mode_mismatch` | The daemon acknowledged the mode change but reported a different mode. |
| `rigctld.power` | The requested power setting cannot be represented as a normalized value. |

## DXCC logbook

The file reader uses these messages for malformed ADIF boundaries.

- Repeated ADIF field. Check for a missing record separator.
- Unexpected ADIF header ending. Check the record boundaries.

| Pending key | Context |
| --- | --- |
| `dxcc.adif_file` | Label for the operator's ADIF file selector. |
| `dxcc.import` | Button to import the selected log. |
| `dxcc.invalid_file` | No file selected or file exceeds the import size limit. |
| `dxcc.imported` | The log import completed. |
| `dxcc.import_error` | An ADIF import could not be parsed or saved. |
| `dxcc.empty_import` | The selected log contains no QSO records. |
| `dxcc.store_error` | The local award store could not be opened or written. |
| `dxcc.too_many_queries` | An award lookup exceeds the per-request limit. |
| `dxcc.entity` | Decode is an unworked DXCC entity. |
| `dxcc.band` | Decode is an unworked entity on this band. |
| `dxcc.mode` | Decode is an unworked entity in this mode. |
| `dxcc.unconfirmed` | The entity or the worked band-and-mode combination is not confirmed. |
| `dxcc.country_dat` | Select an updated Big CTY DAT file. |
| `dxcc.country_csv` | Select the matching Big CTY CSV file. |
| `dxcc.country_import` | Load the selected country files. |
| `dxcc.country_imported` | The country files were updated. |
| `dxcc.country_error` | The country files could not be loaded or saved. |

## QRZ Logbook settings (pending Edmund)

| Key | Context |
| --- | --- |
| `qrz.heading` | QRZ section in Reporting settings. |
| `qrz.subscription_required` | QRZ STATUS and FETCH require a subscription. |
| `qrz.key_label` | Label for the password input holding the logbook API key temporarily. |
| `qrz.save_key` | Save the entered key to the system credential store. |
| `qrz.delete_key` | Remove the key and the cached QRZ source. |
| `qrz.sync` | Fetch the selected logbook. |
| `qrz.status_label` | Key status label. |
| `qrz.last_sync_label` | Last successful sync timestamp label. |
| `qrz.loading` | Status while keychain access is pending. |
| `qrz.key_saved` | A key is present in the system credential store. |
| `qrz.no_key` | No key is configured. |
| `qrz.unavailable` | Unexpected failure without exposing diagnostic details. |
| `qrz.network_error` | Network, timeout, HTTP or TLS error. |
| `qrz.auth_error` | QRZ refused authorization. |
| `qrz.service_error` | QRZ returned a failure. STATUS and FETCH require a subscription. |
| `qrz.invalid_response` | The server response or ADIF cannot safely be imported. |
| `qrz.keychain_unavailable` | The operating system credential store could not be accessed. |
| `qrz.invalid_key` | The key must contain 1 to 256 printable ASCII characters without spaces. Also shown when a paste would remove line breaks or truncate a key. |
| `qrz.cache_error` | The local award store or sync timestamp could not be saved. |
| `qrz.busy` | Another QRZ operation is in progress. |
| `qrz.rate_limited` | Wait before starting another sync. |
| `qrz.wazPossible` | CTY-derived CQ zone has not been worked, with complete logged zone data. The zone is an estimate. |
| `qrz.wazUnconfirmedPossible` | CTY-derived CQ zone has been worked but not confirmed. The zone is an estimate. |
| `qrz.vuccGridNeeded` | Decoded VHF grid has not been worked on this band, with complete logged grid data for that band. |
| `qrz.vuccGridUnconfirmed` | Decoded VHF grid has been worked but not confirmed on this band. |
| `qrz.wasUnconfirmedPossible` | A previously logged call has one known state, and that state has not been confirmed. Its present location is uncertain. |
| `dxcc.band_mode` | Entity has been worked on the band and mode separately, but not in this combination. |

## Generic radio driver

These keys need Edmund's wording before a generic driver is shown in the picker.

| Key | Context |
| --- | --- |
| `radio.driver.rate` | Sample rate field for a generic receive driver. |
| `radio.driver.center` | RF centre field for a generic receive driver. |
| `radio.driver.settings` | Non-secret JSON settings for a generic receive driver. |
| `radio.driver.invalid_json` | The settings field does not contain valid JSON. |
| `radio.driver.invalid` | The selected driver's settings fail validation. |
| `radio.driver.unavailable` | The requested driver is unavailable or cannot be selected. |
| `radio.driver.no_gain` | Generic receiver gain cannot be set in the common receiver controls. |
| `radio.driver.readback` | The opened driver's sample rate, RF centre, or live status differs from the request. |
| `radio.driver.summary` | CLI summary of a generic source. |
| `radio.loopback.option` | Test-only loopback driver option when the `radio-template` feature is enabled. |

## Radio audio receive errors

These keys need Edmund's wording before audio receive is exposed in the UI.

| Key | Context |
| --- | --- |
| `radio.audio.invalid_dial` | The audio source has no positive radio dial frequency. |
| `radio.audio.discontinuous_block` | The audio stream returns an empty block, skips sample indices or resumes after a break in the capture clock. |
| `radio.audio.nonfinite_sample` | The audio stream contains a non-finite sample. |
| `radio.audio.timeline_overflow` | The audio sample counter exceeds its supported range. |
| `radio.audio.nonzero_offset` | An audio receive slice specifies an RF offset instead of the radio dial. |
| `radio.audio.input_failed` | The input stream failed, overflowed, or delivered malformed frames. |
| `radio.audio.input_timeout` | The input remained connected but delivered no samples for five seconds. |
| `radio.audio.invalid_channels` | The selected input channels are missing, duplicated, or out of range. |
| `radio.audio.input_missing` | The selected audio input device cannot be found. |
| `radio.audio.unsupported_format` | The input device's default sample format is unsupported. |
| `radio.audio.no_iq` | An IQ stream was requested from an audio-only input. |
| `radio.audio.cancelled` | Audio capture was cancelled before a receiver opened. |
| `radio.audio.receiver_unavailable` | The selected audio channel is missing or already open. |

## IC-7760 receiver settings

CLI help for `tdigi m1 live --list-serial-ports` reads “List local serial port names without opening them, then exit”.

| Key | Context |
| --- | --- |
| `ic7760.option` | Radio source label in the source picker. |
| `ic7760.port` | Controller USB serial device path. |
| `ic7760.virtual_port` | Controller virtual USB port selection. |
| `ic7760.usb_a` | Virtual port A option. |
| `ic7760.usb_b` | Virtual port B option. |
| `ic7760.address` | CI-V address entered in hexadecimal. |
| `ic7760.baud` | Serial port baud rate. |
| `ic7760.ptt_method` | Select the radio's keying method. This setting does not enable or arm transmission. |
| `ic7760.ptt_cat` | CI-V command option, selected by default. |
| `ic7760.ptt_rts` | Serial RTS line option. |
| `ic7760.ptt_dtr` | Serial DTR line option. |
| `ic7760.usb_send_off` | Keep USB SEND disabled while opening/configuring the port because Linux can pulse DTR. |
| `ic7760.audio_device` | Receive audio input device. |
| `ic7760.audio_default` | System default input device. |
| `ic7760.audio_scan` | Refresh input devices. |
| `ic7760.audio_scan_failed` | The input scan worker could not start or exited without a result. |
| `ic7760.audio_scan_timeout` | Listing audio inputs exceeded the five-second deadline. |
| `ic7760.audio_channel` | Explicit input channel index. |
| `ic7760.probe_busy` | A previous audio input scan or source selection is still waiting on a native driver. |
| `ic7760.probe_cancelled` | The picker received the existing cancellation signal during source selection. |
| `ic7760.probe_failed` | The picker could not start its worker or the worker exited without a result. |
| `ic7760.probe_timeout` | The audio input and radio dial check exceeded the shared five-second deadline. |
| `ic7760.receiver` | Main or Sub receiver selection. |
| `ic7760.main` | Main receiver option. |
| `ic7760.sub` | Sub receiver option. |
| `ic7760.invalid_settings` | Invalid radio connection settings. |
| `ic7760.invalid_channels` | Two receiver mappings are invalid, duplicate, or outside the capture device. |
| `ic7760.dual_watch_failed` | The rig did not confirm dual watch. |
| `ic7760.multichannel_required` | The single-receiver opener cannot capture both channels, including on stereo devices. |
| `ic7760.control_failed` | The serial connection or CI-V command failed. |
| `ic7760.use_radio_tuning` | Frequency and sample rate are controlled by the radio and input device. |
| `ic7760.frequency_changed` | The rig's observed dial changed during setup or reception. |
| `ic7760.usb_required` | The selected audio receiver is in a mode other than upper sideband. |
| `ic7760.audio_rate_changed` | Input device sample rate differs from the selected setting. |
| `ic7760.audio_unavailable` | Audio input is not compiled into this build. |
| `ic7760.no_iq_controls` | IQ listening and viewport controls are unavailable for AF capture. |
| `ic7760.cli` | CLI source diagnostic prefix. |

FT8/FT4 multi-slice increment. No new UI copy; mode labels appear in the existing Mode column.

| File and line | Text | Purpose |
| --- | --- | --- |
| crates/tdigi-core/src/decoder.rs:63 | `FT4` | Mode label on decoded rows and CLI output. |
| crates/tdigi-core/src/config.rs:265 | expected a receive slice | Reject edits without a primary slice. |
| crates/tdigi-core/src/config.rs:380 | at least one receive slice is required | Reject empty receive plans. |
| crates/tdigi-core/src/config.rs:385 | receive slices require unique nonempty names and jt9 decoder | Reject ambiguous names and unsupported decoder settings. |
| crates/tdigi-core/src/decoder.rs:147 | jt9 requires exactly one complete {mode} audio slot | Reject wrong-length PCM. |
| crates/tdigi-core/src/decoder.rs:410 | unexpected jt9 {mode} candidate: {line} | Reject wrong-mode or malformed decoder output. |
| crates/tdigi-core/src/decoder.rs | The decoder returned a record with invalid characters. | A jt9 or JS8 candidate or completion line contains a control or non-ASCII character. |
| crates/tdigi-cli/src/main.rs:11 | TDIGI — receive-only FT8/FT4 monitoring | CLI description. |
| crates/tdigi-cli/src/main.rs | For IQ file replay with --config, --offset sets the first enabled slice's dial offset in Hz for this run only. | Help for `tdigi m1 replay`. |
| crates/tdigi-cli/src/main.rs | --config cannot be combined with --iq, --format, --rate, --center or --start-utc | Replay source and recording metadata come from the configuration. |
| crates/tdigi-cli/src/main.rs | --offset with --config requires an IQ file source | A replay driver was selected instead of an IQ file. |
| crates/tdigi-cli/src/main.rs:196 | warning: FT8/FT4 need the PC clock synchronized to UTC within ~1 s (enable NTP) | Live receive timing reminder. |
| crates/tdigi-cli/src/main.rs:275 | slice: {name} {mode} offset={signed offset} Hz | Report each slice when more than one is configured. |

## CLI receive plan preview

| Key | Text / format | Purpose |
| --- | --- | --- |
| `cli.show_plan` | Print the validated receive plan and exit without opening the source | Help for `--show-plan` on live and replay. |
| `cli.plan_dual_watch` | The CLI cannot preview IC-7760 Dual Watch. Select one receiver. | A profile specifies a second audio channel that the CLI cannot open. |
| `cli.plan_receiver` | `rate={rate} Hz center={center} Hz` | Sample rate and RF center for each enabled receiver. |
| `cli.plan_rate` | `planned_rate={rate} Hz center={center} Hz` | Configured KiwiSDR or SoapySDR rate before opening the receiver. |
| `cli.plan_rigctld` | `rate={rate} Hz center={cat} sideband={cat}` | USB audio or IQ with a dial and sideband supplied at startup. |
| `cli.plan_tracked_dial` | `dial=unknown` | A tracked slice has no known dial before the radio supplies the center. |
| `cli.plan_rtl_tcp` | `rtl_tcp tune={frequency} Hz bias_tee={true or false}` | Requested tuner frequency and bias tee setting before live reception. |
| `cli.plan_antenna_power` | Live reception will request DC power on the antenna input. This preview sends no commands. | Shown once for an rtl_tcp plan with the bias tee enabled. |
| `cli.plan_slice` | `"{name}" {mode} ({profile}) offset={signed offset} Hz dial={dial} Hz` | Enabled slice with an optional mode profile. |
| `cli.plan_depth` | `depth={depth}` | FT8 and FT4 decode depth, either `fast`, `normal` or `deep`. |
| `cli.plan_config_error` | Could not read or validate the receive profile. Check --config. | Avoid quoting paths or private profile content on a failed preview. |

## CLI waterfall export

`tdigi m1 waterfall --iq <FILE> --format <FORMAT> --rate <HZ> --center <HZ> --output <FILE>`

| Help or diagnostic | Text |
| --- | --- |
| `waterfall` | Save a full-band IQ waterfall as a grayscale PGM, oldest row first |
| `--iq` | Local recording of interleaved I/Q pairs |
| `--format` | Little-endian sample format (`cf32le`, `s16le`) |
| `--rate` | IQ sample rate in Hz |
| `--center` | Recorded RF center in Hz |
| `--output` | New binary PGM file in an existing directory |
| Completion on stderr | `waterfall: {width}x{rows} center_hz={center} rate_hz={rate} stride_samples={stride}` |
| RF range | waterfall RF span must stay above 0 Hz and at or below 2^43 Hz |
| Minimum input | waterfall needs at least 2048 IQ pairs |
| Maximum height | waterfall exceeds 2147483647 rows |
| Length check | IQ file length changed |
| Row check | unexpected waterfall row count |
| Existing path | waterfall output already exists |

Errors use the existing `tdigi: {error}` prefix, including `cancelled by operator`, file-source validation and system I/O errors. Clap supplies option and usage errors.

## CW receive decoder strings

The dedicated CW panel is integrated from the mockup/presets PR.

| Location | Text / format | Purpose |
| --- | --- | --- |
| Desktop CW panel | Text | CW assembled-line column heading. |
| Receiver counters | Dropped decode events: {slice} {count} | Per-slice live delivery loss; hidden when there is no loss. |
| CLI receive output | `{utc} CW {slice} {dial} {tone} Hz {wpm} WPM {confidence} {text}` | Streaming measured CW record. |
| Configuration validation | receive slices require unique nonempty names and a matching decoder | Reject a mismatched mode/engine or duplicate slice name. |
| Core API | CW requires contiguous 12 kHz audio | Reject invalid sample rate or a capture discontinuity. |
| Core API | invalid CW tone window | Reject search limits outside the USB audio passband. |
| Core API | nonfinite CW audio | Reject invalid samples. |
| Core API | CW audio timeline overflow | Reject an overflowing sample index. |
| Core API | CW is not a jt9 mode | Reject use of the slotted jt9 backend for CW. |
| Core API | CW is not a slotted mode | Reject constructing a UTC slot framer for CW. |
| Core API | CW reception requires the receive-record callback | Reject using the legacy digital-only callback with a CW slice. |
| CLI description | TDIGI — receive-only FT8/FT4/CW monitoring | List the available modes. |
| Desktop description | TDIGI desktop for amateur radio digital modes | Cargo package description, `tdigi-desktop --help`, Tauri bundle, Arch package and launcher. |

# Mockup 1 — copy for Edmund to review

This section records the original receive-only mockup. For the current
transmit controls and their limits, see [desktop settings](SETTINGS.md#desktop-transmission).

The contest mockup supplies the layout, mode names, column headings, band
names, and CQ/own-call legend. Existing receive settings, error/counter
messages, and the permanent SWL banner remain unchanged. No example
messages or invented station details are displayed.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/ui/feed.js:74` | Inactive | No configured slice (or session decoder not available). |
| `crates/tdigi-app/ui/feed.js:45` | {mode} Activity | Accessible name of each scrollable mode panel. |
| `crates/tdigi-app/ui/index.html:19` | Band | Accessible name of the band selector. |
| `crates/tdigi-app/ui/index.html:24` | {count} decodes | Receive-only replacement for the mock contest counters. The mockup uses “decodes” in the FT8 and FT4 headers. |
| `crates/tdigi-app/ui/feed.js:75` | engine: {decoder} | Actual configured decoder, rather than the mockup's simulated engine labels. |

## Differences from the mockup

- The SWL banner stays visible; no SWL toggle, TX, Tune, QSO entry,
  logging, duplicate/multiplier/rate counters, or placeholder badge. Empty
  hidden log and counter containers retain the mockup layout tokens for later.
- Source, actual dial/rate/gain, receiver controls, and receiver diagnostics
  replace radio-model presets and fabricated CPU/clock-sync measurements.
- Only configured slices have markers, based on the actual IQ bandwidth.
  No unsupplied wide/zoom, mini waterfalls, band shading, or fake traffic.
- Six panels retain the mockup's 3×2 grid and exact color palette (Edmund,
  t612u), including rose RTTY and own-call accents and amber Olivia.
  Real records use semantic tables with UTC and SGT, full dates and absolute
  RF in cell tooltips. Unconfigured panels stay empty; DXCC/Grid novelty is
  heard this session, not inferred worked-before status.
- A CQ filter remains from the earlier monitor; the settings dialog retains
  its receive-only source picker and keyboard handling.

| File and line | Text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/src/controller.rs:418` | Unknown band preset | Invalid preset request. |
| `crates/tdigi-app/src/picker.rs:425` | Band presets require a live source | Refuse retuning a recorded file. |
| `crates/tdigi-cli/src/main.rs` | List the default receive bands and dial frequencies without opening a receiver. | Help for `m1 live --list-bands`. |
| `crates/tdigi-cli/src/main.rs` | Tune this session to a band in meters. For direct rtl_tcp, --band sets the center and dials and defaults --rate to 2,048,000 samples/s. | Help for `m1 live --band METERS`. |
| `crates/tdigi-cli/src/band.rs` | `meters`, `center_hz`, `mode`, `dial_hz` | Column headings for the tab-separated band list. |
| `crates/tdigi-cli/src/main.rs` | Use --band with a saved receiver or --source rtl_tcp. | Stop a direct radio connection from ignoring a preset. |
| `crates/tdigi-cli/src/band.rs` | Band presets need a tunable IQ source. Tune audio receivers on the radio. | Reject an audio input that cannot retune from the CLI. |

## Reused mockup strings in a new context, needs Edmund's sign-off

These are **not final wording**. Reuse is not copy approval.

| Exact text | Original / current context | Reason for reuse or omission |
| --- | --- | --- |
| SWL MODE — RX ONLY, TX DISABLED | Mockup 1 (tdigi-1-contest.html:511); app index.html:16 and :50 | The mockup only exposes this banner after toggling SWL. TDIGI currently has no transmit path or toggle, so it is always visible above the receive layout and in Settings. The second mockup span, “no PTT or CAT-TX is ever sent”, is **not shown**; both decisions need Edmund's sign-off. |
| Contest | Mockup 1 titlebar; app index.html:12 | Layout name is now permanent, not a selectable layout. |
| decodes | Mockup FT8/FT4 panel metadata; app index.html:24, feed.js:74, ipc.js:94 | Also used for a real receive count in the toolbar and footer instead of invented QSO/contest counters. |
| CQ; calling; own call | Mockup legend; app index.html:43 | Receive highlighting only; the configured station call is real data, not the mockup's sample call. No DXCC claim. |
| TDG; TDIGI; Total Digital; Settings; FT8; FT4; JS8Call; Olivia; RTTY; CW; UTC; dB; DT; Freq; Message; SGT | Mockup title, mode headers, row headings and time settings; app index.html:12–14, feed.js:30–35, modes.js:1–8, ipc.js:239–240 | Existing branding and labels. SGT is also shown as a second per-row time column. Unsupported modes have no mock records. |
| 40 m; 20 m; 15 m; 10 m | Mockup band row; ipc.js:36 | Actual receive presets, not mock toggles. |

## Complete receive-screen and Settings copy audit (pending Edmund)

In addition to new strings above, this is the current inventory of visible
non-verbatim copy from the prior monitor and the contest rebuild, including the earlier
layouts; the live-fixes rows below identify replacements. Existing
operational labels are kept provisionally; none is considered final. Braces
denote live values, not placeholder text displayed in the app.

| File and line | Exact text / dynamic template | Purpose |
| --- | --- | --- |
| ui/index.html:14; ui/ipc.js:236 | Waiting for backend; Backend · #{sequence} | Startup and observed heartbeat. |
| ui/index.html:18; ui/ipc.js:85–90 | Choose a source in Settings.; File replay; rtl_tcp; SoapySDR; {source} · {label}; · Next: {source} · {frequency} MHz | Active and next receiver, real file/device label. |
| ui/index.html:19; ui/ipc.js:36 | Band; 160 m; 80 m; 60 m; 30 m; 17 m; 12 m | Additional preset labels and accessible band group. |
| ui/index.html:21–22; ipc.js:63 | idle; starting; running; stopping; finished; failed; Start receive; Stop | Backend phase and receive controls. |
| ui/index.html:25 | Show; All; CQ | Existing activity filter. |
| ui/index.html:28–32, :38; feed.js:45 | Shared spectrum; RF spectrum trace; RF waterfall; Activity; {mode} Activity | Accessible names, including keyboard-scroll areas. |
| ui/index.html:36; spectrum.js:100–102, :188–195, :221 | — dBFS; Relative dBFS / FFT bin; Relative dBFS / {Hz} Hz bin · MHz; Waiting for IQ; Waiting for contiguous IQ; {floor} dBFS; {ceiling} dBFS; {count} drawn rows · ≤ 8 Hz | Actual FFT units, adaptive range and history. |
| ui/index.html:41; ipc.js:22–27, :84 | RF center; Sample rate; Gain; —; {frequency} MHz; {rate} S/s; Auto; Driver default; {gain} dB; Auto · {gain} dB | Receiver metadata and unknown values. |
| ui/index.html:46–47; ipc.js:92–94, :106, :225–226 | SGT —; UTC —; IQ; Lost samples; Overflows; Unknown gaps; Slots; Dropped slots; Clipped PCM; No source; — S/s; Center {frequency} MHz; Center —; Dial {frequency} MHz; Dial —; Live · host UTC offset unmeasured; check NTP.; UTC {date/time}; SGT {date/time} | Actual receiver status, clock and counters. |
| ui/ipc.js:229–232 | Failed slots: {slice} {count}; {slice} {count} | Receiver status and tooltip list each slice with decoder failures in this session. Dropped slots are counted separately. |
| ui/ipc.js:97–102 | Device readback shown above. Requested {frequency} MHz center · {rate} S/s · {gain} gain.; File capture metadata; Requested settings · rtl_tcp has no readback.; Requested settings | Differentiate requested settings from readback. |
| ui/feed.js:74–75, :95–99 | {dial} · {count} decodes; {dial} · Inactive; Inactive; engine: {decoder}; —; No CQ messages in retained activity; No decoded messages yet. | State-driven panel details, missing slot metrics and empty states. |
| ui/index.html:50–55 | Receive settings; Close settings; ×; Source; Source type | Existing Settings drawer heading, dismiss and picker. |
| ui/index.html:57–64 | File / receive YAML; rtl_tcp server; Local SDR (SoapySDR); This build has no native SoapySDR support. Use file replay or an rtl_tcp server.; Receive YAML path; /path/to/config.yaml | Source types, unavailable state and path hint. |
| ui/index.html:67–77 | rtl_tcp endpoint; 127.0.0.1:1234; Receiver profile; Normal tuner (Blog V4 / V4L); Direct sampling (Q); External upconverter; Converter offset (Hz); 125000000 | Receiver profile labels and editable initial values. |
| ui/index.html:81–88 | Scan for devices; Device; Scan to find a device; RX channel (from 0); Select source | Native SDR selection. |
| ui/settings.js | Choose a device | The first scan found several receivers, or a rescan could not uniquely identify the previous SoapySDR device. |
| ui/settings.js | Choose an audio input | The selected IC-7760, USB audio or stereo IQ input is missing. Select an input or explicitly choose System default. |
| ui/index.html:92–107 | Receiver; RF center (Hz); Slice offset (Hz); USB dial; Sample rate (S/s); Gain mode; Automatic; Manual; Driver default; Manual gain (dB) | Manual receiver settings. |
| ui/index.html:110–113 | Custom jt9 fallback path (optional); Absolute path to jt9; TDIGI checks PATH and standard WSJT-X installation folders before this path.; Apply settings | Existing fallback decoder controls. |
| ui/settings.js:5–7, :84–89 | {minimum}–{maximum} (step {step}); Direct-Q bypasses the tuner, so manual gain is unavailable.; {count} RX channel; {count} RX channels; Rates (S/s) {ranges}; RF (Hz) {ranges}; Manual gain (dB) {range} | Driver-reported capabilities and hints. |
| ui/settings.js:142; :166; :174–176 | Stop receiving to apply changes or scan for devices.; Scanning…; {count} device found.; {count} devices found.; No local devices found. Check the connection and device permissions, then scan again. | Scan progress, result and edit lock. |
| src/controller.rs:307, :435; src/picker.rs:427 | Choose a receive source in Settings; Unknown band preset; Band presets require a live source | Backend validation text shown in error region. |
| ui/index.html:7, :18 | TDIGI — Contest; Source | Window/document title and source tooltip before selection. |
| ui/spectrum.js | {mode} {dial MHz} or {mode} {profile} {dial MHz} | Band map labels include the profile only when different profiles share a mode and dial, as in `JS8Call Fast 14.078` and `Olivia 8/500 14.107`. Trim trailing zeros and keep at least three fractional digits. |
| ui/settings.js | {label} · {driver} · {serial}; {label} · {driver}; {label} · {serial}; {label} | Device selector options, omitting missing driver/serial details. |
| src/picker.rs | {driver} {serial} · RX {channel} | Selected native RX device label in toolbar, settings and receiver status. For RTL-SDR the driver field is the receiver label below. |
| tdigi-core/src/source/soapy.rs | {model} — {mode}, bias tee {power}; RTL-SDR Blog V4; RTL-SDR Blog V4 Lite; direct sampling; tuner mode; on; off | Scan results and RTL-SDR receiver label; all values reflect the receiver profile. |
| src/controller.rs | Receiver is active, probing or closing; Settings changed. Refresh the source selection.; Window is closing; Receive worker panicked; Applied dial frequency is out of range | Receive command errors displayed in the monitor or settings error region. |
| src/picker.rs | Device selection expired. Scan again.; This build has no native SoapySDR support. Select file or rtl_tcp.; Replay requires a file source; Desktop receive requires bias_tee: false; Device has no sample rate on the supported FT8 DSP grid; Device has no supported whole-Hz RF center | Source selection, scan and receiver configuration errors. |
| src/discovery.rs | jt9 not found: install WSJT-X (https://wsjt.sourceforge.io/wsjtx.html), then add its bin directory to PATH or supply the absolute jt9 path in Settings | Missing decoder startup error. |
| src/controller.rs | {decoder path}: {error} | Runtime session error, prefixed with the actual decoder executable. |
| tdigi-core/src/config.rs | SWL must be true; only the slice offset is adjustable for an IQ file; rtl_tcp requires auto or manual gain; rtl_tcp manual gain must be in whole tenths of a dB; manual gain must be finite; specify only one converter offset unit; converter offset MHz must represent a whole Hz in range; not a regular config file: {path}; source type does not match replay/live command; invalid RF center or dial frequency; invalid Soapy driver/serial selector; invalid or excluded local Soapy driver; desktop receive requires bias_tee: false | Authored config and imported YAML validation diagnostics (in addition to the multi-slice text above). |
| ui/modes.js | SNR; Call; Text | Live-fixes per-mode headings for JS8Call, Olivia, RTTY and CW. |
| ui/ipc.js | {device} · {rate} S/s · Center {grouped Hz} · {gain}; {device} · {rate} S/s · Center {grouped Hz} · {gain} · Requested settings | Compact receiver status and its tooltip; latter indicates unverified retune readback. |
| ui/ipc.js | {source} · {label} · Next: {source} · {grouped Hz} | Source tooltip when requested selection differs from capture; short source/model appears in toolbar. |
| ui/index.html; ui/ipc.js | IQ; UTC {HH:mm}; SGT {HH:mm}; Waiting for backend; Backend · #{sequence} | Collapsible receiver detail, 24-hour clocks, heartbeat accessible label and tooltip. |
| ui/feed.js | {grouped Hz} · {count} decodes; {grouped Hz} · Inactive; No decoded messages yet.; No CQ messages in retained activity | Per-mode activity headers and empty-state copy. |
| src/picker.rs; src/controller.rs | Invalid config path; missing pending receive plan | Saved receiver and retune diagnostics. |
| tdigi-core/src/settings.rs | Missing saved slice layout; Unsupported saved receiver version | Invalid saved receiver layout metadata. |
| tdigi-core/src/source.rs | IQ file ended earlier than expected | Replay reached EOF before reading the number of complete IQ samples present when the file was opened. |
| tdigi-core/src/session.rs | receiver settings differ from retune request | Failed hardware readback diagnostic. |
| tdigi-core/src/session.rs | The retune sample count is too large. | The number of samples discarded on a dial change exceeds the receiver or session counter. |
| tdigi-core/src/source.rs | IQ sample is out of range | A finite I or Q value is too large for filtering and power calculations. |
| tdigi-core/src/source.rs | nonfinite IQ sample | Shared input check for file replay, USB decoding and listening. |
| tdigi-core/src/config.rs:341 | the YAML boolean true | YAML SWL field type diagnostic. |
| tdigi-core/src/settings.rs | a YAML boolean (true or false) | A settings switch contains text or another non-boolean value. |
| src/audio.rs:54 | Unsupported audio output period | Audio output validation diagnostic. |
| tdigi-core/src/source.rs | The recording exceeds the UTC date range. Check the start time and sample rate. | The first or last replay sample cannot be represented in UTC. |
| tdigi-core/src/config.rs | gain must be auto, driver_default or {manual_db: <finite dB>}; SoapySDR is unavailable in this build. Select an IQ file or rtl_tcp. | Imported YAML gain and native-source availability validation. |
| tdigi-core/src/source.rs | unsupported IQ rate {rate_hz}; use a multiple of 50 Hz between 12000 and 3200000; rtl_tcp rate must be in 225001..=300000 or 900001..=3200000 Hz; RF center must be positive | Sample rate and frequency validation. |
| tdigi-core/src/source.rs | converter profile requires a known positive LO; converter offset requires converter profile; IQ inversion requires converter profile; direct-Q bypasses tuner gain; specify auto gain; rtl_tcp endpoint must contain a host and nonzero port; tuner frequency overflow; tuner frequency outside rtl_tcp u32 range | RTL receiver settings validation. |
| tdigi-core/src/source.rs | rtl_tcp read timed out. Check the receiver and network connection. | A header, settling interval or sample block missed its deadline. |
| tdigi-core/src/source.rs | Receiver connection closed while applying settings. | The rtl_tcp receiver accepted no bytes during configuration. |
| tdigi-core/src/source/tcp.rs | Receiver timed out. Check the address and try again. | Connection or receiver setup exceeded its time budget. |
| tdigi-core/src/slice.rs | USB slice must fit within source Nyquist limits | Reject a slice outside the supported capture bandwidth. |
| tdigi-core/src/slice.rs | LSB slice must fit within source Nyquist limits | A lower sideband extends below the receiver's sampled range, or the selected slices cannot all fit on LSB. |
| tdigi-core/src/source/soapy.rs | selected RTL-SDR is no longer available; scan again; unsupported Soapy driver or invalid serial; no Soapy RX device matches driver {driver:?}, serial {serial:?}; Ambiguous RTL-SDR serial {serial:?}. Dongles need distinct serials; set each one separately with rtl_eeprom -s.; ambiguous Soapy selector for driver {driver:?}, serial {serial:?} | Native device resolution and probing. |
| tdigi-core/src/source/soapy.rs | Soapy device does not advertise requested rate {rate} Hz; Soapy device does not advertise requested frequency {freq_hz} Hz; Soapy device does not support automatic gain; manual gain {db} dB is outside the Soapy device's supported gain range; RX channel {channel} unavailable ({channels} RX channels); RX channel does not advertise CF32 or CS16; no documented CS16 full scale for this receiver | Native receiver capability checks surfaced in Settings. |
| tdigi-core/src/source/soapy.rs | SoapyRTLSDR failed to select tuner mode (direct_samp=0); SoapyRTLSDR failed to disable bias-tee power; Soapy {name}: requested {requested} Hz, driver read back {actual} Hz; select a supported value; Soapy gain mode readback differs from request; Soapy returned nonfinite manual gain | Receiver profile and applied-setting readback errors. |

Raw received messages, station calls, filenames, model/serial/driver identifiers,
actual measured values, numeric frequency ticks, and system or decoder errors
are data, not authored copy. The existing error region forwards the runtime
diagnostic verbatim (ui/ipc.js:17, ui/settings.js:145–149); its diagnostic
wording and all retained backend messages are likewise provisional. There is
no authored placeholder traffic in the actual app or CI screenshots.

## Live receive changes (pending Edmund)

No new static UI wording. Existing “Requested settings” / “rtl_tcp has no readback” and “Inactive” communicate an unverified centre and paused slices.

| Origin | New runtime diagnostic (pending Edmund) |
| --- | --- |
| Core retune | receiver settings differ from retune request |
| Desktop retune | missing pending receive plan |
| Desktop config | Invalid config path |

## CLI JS8 helper check

| Context | Text or format |
| --- | --- |
| `tdigi m1 check-js8` help | Check the JS8 WAV decoder and text helper without reading IQ or opening a receiver |
| WAV decoder result | `js8 (Normal reference frame): "{resolved path}"` |
| Text helper result | `tdigi-js8-text (version and reference frame): "{resolved path}"` |
| CLI error | `tdigi: {escaped error}` |
| Temporary directory | `Cannot create a temporary directory for the JS8 check: {error}` |
| Text helper failure | `Check tdigi-js8-text (TDIGI_JS8_TEXT) at {path}: {error}` |
| WAV decoder failure | `Check js8 (TDIGI_JS8) at {path}: {error}` |
| WAV compatibility errors | `incompatible JS8 WAV decoder (requires JS8Call 2.2)` or `JS8 WAV decoder failed v2.2 reference-frame qualification` |

## JS8 receive integration

The JS8 panel uses the mockup's UTC/SNR/Freq/Call/Message headings. Plain data
has no sender field; its Call cell remains empty.

| Location | Text / format | Purpose |
| --- | --- | --- |
| Decoder lookup (`tdigi-core/src/js8.rs`, `decoder.rs`) | `{helper} executable '{path}' was not found` or `{helper} at '{path}' is not executable: {error}` | Identify `js8 (TDIGI_JS8)`, `tdigi-js8-text (TDIGI_JS8_TEXT)` or `jt9` and the requested command or file that failed the check. |
| JS8 helper configuration | JS8 frame helper must be version 2.2.0 protocol 2 | Reject an incompatible text helper version or protocol. |
| Shared WAV decoder diagnostics | {mode} decoder reported an audio offset of {df_hz} Hz (must be below {nyquist_hz} Hz) | Reject the entire FT8, FT4 or JS8Call slot if any offset reaches or exceeds the WAV Nyquist frequency. |
| JS8 backend | not a JS8 mode; JS8 requires a complete aligned slot | Reject unsupported mode and incomplete UTC slots. |
| JS8 text helper qualification | JS8 text helper failed v2.2 reference-frame qualification | Reject a helper that returns no text or the wrong frame type or message for the known Normal frame. |
| JS8 decoder diagnostics | unexpected JS8 frame; invalid JS8 frame; invalid JS8 flag; duplicate JS8 completion; JS8 completion count mismatch; malformed JS8 text helper response | Report malformed backend output rather than displaying packed tokens. |
| Shared decoder diagnostics | decoder timed out; decoder exited; decoder output pipes did not close; decoder stdout exceeded its limit | Use mode-independent process errors for JT9 and JS8. |
| Shared decoder diagnostics | Decoder slots require a UTC year from 0000 through 9999. | Reject jt9 and JS8 slot times outside the RFC 3339 date range after UTC conversion. |
| Decode display | {original timestamp with offset} | Preserve the supplied time when a manually constructed decode cannot be displayed in UTC using RFC 3339. |
| `crates/tdigi-core/src/decoder.rs` | `invalid decoder SNR field`, `invalid decoder DT field`, `invalid decoder DF field` | Reject a jt9 or JS8 candidate with a malformed signal report, time offset or audio frequency. |

## Continuous text receivers

| Location | Text / format | Purpose |
| --- | --- | --- |
| Core API | text receiver requires contiguous 12 kHz audio; not a streaming text mode | Reject an incorrect audio format or mode. |
| Core API | streaming mode is not a slotted mode; streaming reception requires the receive-record callback | Generalize existing CW-only errors for text modes. |
| CLI output | `{utc} {mode} {slice} {dial} {audio} Hz {text}` | Report a received character with nominal audio frequency, without inventing SNR or timing. |

| Location | Text / format | Purpose |
| --- | --- | --- |
| Olivia receiver | Olivia receiver initialization failed; Olivia receiver processing failed | Surface a native RX helper error. |

PSK31 reuses the mockup's engine label and uses the streaming Text table.
Palette follows mockup 1 exactly (Edmund t612u).

| Location | Text / format | Purpose |
| --- | --- | --- |
| JS8 tooltip | Incomplete frame sequence | A partial or checksum-rejected message is visually distinguished. |
| Mode panel metadata | Normal / Fast / Turbo / Slow; 45.45 baud; 31.25 baud; 8/500; 16/500 | Actual configured profiles, never simulated activity. |

## Palette decision

Palette follows mockup 1 exactly (Edmund t612u). The permanent SWL banner wording and omission of the second mockup span remain pending Edmund.

## CLI playback device discovery

| Command or context | Working English |
| --- | --- |
| `--list-audio-outputs` | List playback device IDs and names as JSON |
| `--audio-output-info <ID>` | Show the preferred format as JSON for a playback device ID or default |
| CLI without playback support | Build tdigi-cli with --features audio-output to inspect audio outputs. |
| Discovery error | Could not list audio outputs: {error} |
| Format error | Could not inspect audio output: {error} |
| JSON fields and system default | `audio_device`, `name`, `rate`, `channels`, `format`, `default` |

## Listening VFO and scope

| File and line | Text / format | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/ui/index.html:36–38` | Listening frequency; Filter low edge; Filter high edge | Accessible plot cursor and handle names. |
| `crates/tdigi-app/ui/index.html:42` | Full IQ span; Listen; Audio ▾ | Reset zoom, enable/disable speaker playback, expand listening controls. |
| `crates/tdigi-app/ui/index.html:44` | Mode; AM; NFM; WFM; USB; LSB; CW | Software receive mode names. |
| `crates/tdigi-app/ui/index.html:45–47` | Freq (MHz); −; +; Decrease frequency; Increase frequency; Fine step | Decimal frequency entry, mode-dependent precision and accessible step controls. |
| `crates/tdigi-app/ui/index.html:48–54` | Volume; AGC; Squelch (dBFS); Off; Filter low (Hz); Filter high (Hz); BFO (Hz); De-emphasis (µs); 50; 75 | Audio and signed passband parameters with explicit units; mode-specific settings. |
| `crates/tdigi-app/ui/listen.js:158` | Enter MHz with up to six decimal places | Invalid frequency entry message. |
| `crates/tdigi-app/ui/listen.js:255–261` | Tuning; Listening; Settling; Audio unavailable; Centre unverified; {backend error}; {mode} · {dial MHz} ▾ | Actual listener state and compact settings summary. |
| `crates/tdigi-app/ui/listen.js:264` | {min MHz}–{max MHz} MHz | Fixed-source tuning bound tooltip. |
| `scripts/smoke-cleanup.sh` | Document portal still mounted at {path} | The desktop smoke test could not remove its temporary directory safely. |
| `crates/tdigi-app/ui/ipc.js:349,379` | Gesture timeout: {description}; Screenshot timeout: {stage} | Smoke-only Xvfb diagnostics. |
| `crates/tdigi-app/src/audio.rs` | The audio device did not confirm shutdown. | Report missing or late confirmation that the Listen output closed. |
| `scripts/smoke-ui.sh` | Expected one tdigi-desktop executable from Cargo. | Desktop smoke test could not identify the built program. |
| `scripts/smoke-ui.sh` | Cannot run desktop executable {path} | Missing or non-executable smoke test program. |
| `crates/tdigi-app/src/audio.rs` | Audio output unavailable | The device failed during playback or the final audio drain. |
| `crates/tdigi-app/ui/listen.js` | {error} · Turn Listen off and on to retry | Offer the retry action only while the listening control is available. |
| `crates/tdigi-app/src/audio.rs` and `crates/tdigi-core/src/listen/output.rs` | No audio output device; No supported mono or stereo PCM audio output configuration; Unsupported PCM audio output format; {CPAL backend error} | Honest error states for missing, incompatible or failed audio output. |
| `crates/tdigi-app/ui/feed.js:78–88` | Outside usable span; Centre unverified; ~{measured WPM} WPM | Measured CW speed and honest paused decoder state. |
| `crates/tdigi-app/src/controller.rs` (set_listen / set_scope_view) | Receive session changed; Scope viewport changed; Receiver not running; Listening plan changed; Fixed source: frequency outside usable RF span; Invalid scope viewport; Audio output unavailable in this build | Session, coordinate and revision validation and capability errors. |
| `crates/tdigi-core/src/listen/mod.rs:105–140` | invalid listening passband; invalid listening controls; WFM requires at least 240 kS/s; listening passband exceeds available IQ bandwidth; listening frequency overflow | Validate software demodulator parameters. |
| `crates/tdigi-core/src/listen/dsp.rs` | listening passband outside usable IQ span; unsupported audio output rate; listening offset overflow; unexpected listen rate conversion count; cannot feed a finished listener; listen timeline overflow | Listen DSP and conversion errors. |
| `crates/tdigi-core/src/listen/audio.rs` | WAV sink closed | CI sink error. |
| `crates/tdigi-core/src/radio.rs`, `source.rs`, `source/soapy.rs` | fixed source: hardware retune unavailable; fixed source: frequency outside usable RF span; VFO passband outside usable RF span; no supported RX centre fits VFO passband; RTL RX centre transition failed; reopen receiver; Soapy RX stream unavailable after failed centre transition | RX centre transition and source capability errors. |
| `crates/tdigi-core/src/session.rs:777` | fixed or unsupported receiver centre | Reject a band retune before invalidating the current RF epoch. |

## Offline IQ spectrum CLI

| Command, field or context | Text / format |
| --- | --- |
| `tdigi m1 spectrum` | Export peak levels for each spectrum bin in an IQ recording as CSV |
| `--iq <FILE>` | Raw interleaved IQ recording |
| `--format <FORMAT>` | `cf32le`, `s16le` |
| `--rate <HZ>` | IQ sample rate |
| `--center <HZ>` | Recorded RF center frequency |
| `--view-center <HZ>` | Absolute RF center of the view |
| `--span <HZ>` | View width from 1000 Hz through the IQ sample rate |
| CSV header and bin | `frequency_hz,level` and `{hz},{level}` |
| Complete scope rows | `spectrum: rows={rows}` |
| No complete row | `spectrum: rows=0 (no complete IQ rows)` |
| RF precision | recorded RF band exceeds the spectrum precision limit |
| Lower RF edge | spectrum view must stay above 0 Hz |
| View limits | spectrum view must fit the recording and span at least 1000 Hz |
| Input length | IQ recording length changed during spectrum analysis |
| Float component | IQ sample is out of range |

The command reuses the CLI error prefix `tdigi: {error}`, file source diagnostics, and standard argument and I/O errors.

## CLI listening audio export

The CLI prefixes errors with `tdigi:`. Existing IQ reader, listening filter, operating system and WAV writer errors also reach stderr.

| Location | Text | Purpose |
| --- | --- | --- |
| `m1 listen-wav` | Demodulate an IQ file to a 48 kHz mono float WAV | Command help. |
| `--iq <FILE>` | Raw interleaved IQ recording | Input file. |
| `--format <FORMAT>` | `cf32le`, `s16le` | Available IQ formats. |
| `--rate <HZ>` | IQ sample rate | Input samples per second. |
| `--center <HZ>` | Recorded RF center frequency | Frequency in Hz. |
| `--offset <SIGNED_HZ>` | Listening dial relative to the RF center | Signed frequency difference in Hz. |
| `--mode <MODE>` | `am`, `nfm`, `wfm`, `usb`, `lsb`, `cw` | Available listening modes. |
| `--low-hz <SIGNED_HZ>` | Lower filter edge relative to the dial, in Hz (requires --high-hz) | Optional signed edge. |
| `--high-hz <SIGNED_HZ>` | Upper filter edge relative to the dial, in Hz (requires --low-hz) | Optional signed edge. |
| Filter | NFM requires at least 15 kS/s | Minimum rate for an explicit NFM filter. |
| `--output <FILE>` | New WAV file to create without overwriting an existing path | Destination. |
| Output | Output already exists. Choose a new WAV file. | Protect existing files and links. |
| Input | The IQ recording is empty. | No samples. |
| Input | The IQ recording is too short for one audio frame. | Less than one frame at 48 kHz. |
| Input | The IQ recording grew during export. | More IQ pairs than expected. |
| Input | IQ file ended earlier than expected | Shortened recording. |
| Input | IQ file length changed | Recording grew or shrank before the WAV was published. |
| Input | IQ samples are out of sequence. | Missing or out-of-order samples. |
| Input | IQ sample is out of range | Extreme float component. |
| Audio | The audio exceeds the WAV (RIFF) size limit. | Recording too long for a single WAV. |
| Audio | The audio contains a non-finite sample. | Invalid demodulated audio. |
| Audio | Unexpected WAV audio length. | Too many output frames. |
| Audio | Incomplete WAV audio. | Missing or dropped frames. |
| Ctrl-C | cancelled by operator | Discard unfinished output. |

## Receive settings and highlighting (PR E)

WS labels below are from the pinned WS 3.2.0 inner `ws.tgz` (SHA-256
`a30da4d10e157e5615ca063590a797d1923dacafe6c97c1261c21a1484debefe`);
Qt mnemonic ampersands are not displayed in HTML. New wording is pending Edmund.

| Origin in desktop UI | Text | Source / purpose |
| --- | --- | --- |
| `ui/index.html:77–84` | Settings; General; Receiver; Audio; Frequencies; Reporting; Colors; Advanced | Settings/Receiver from existing drawer; WS `Configuration.ui:96,1848,2824,2305,3036,3425`. |
| `ui/index.html:154–163` | Station Details; My Call:; My Grid:; IARU Region:; Station Information; Antenna Description | WS `Configuration.ui:105,115,136,167,2976` and `models/StationList.cpp:374`. |
| `ui/index.html:163`; `ui/preferences.js:230–231` | Clock sync; Observed; Synchronized; Unsynchronized; Unavailable; — | Clock sync from mockup 1 (`tdigi-1-contest.html:880`); statuses and observation timestamp pending Edmund. No invented numeric offset. |
| `ui/index.html:166–169`; `ui/preferences.js:119–123` | Listen; Output:; System default; Audio unavailable | Existing Listen controls; WS `Configuration.ui:1876`; default and device failure pending Edmund. |
| `ui/index.html:172–175`; `ui/preferences.js:127,161–184` | Working Frequencies; Band; {meters} m; Mode; Frequency (MHz) | WS `Configuration.ui:2933`; `models/StationList.cpp:372`; `models/FrequencyList.cpp:1216–1219`; existing meter labels. |
| `ui/index.html:175`; `ui/preferences.js:171,179,182–184` | Add; Reset; Remove; Enabled; {mode} frequency (MHz); {mode} enabled | Frequency override controls and accessible names pending Edmund. |
| `ui/index.html:178–180` | PSK Reporter; Enable PSK Reporter Spotting | WS `Configuration.ui:2495,2504`. |
| `ui/index.html:179,181–192`; `ui/preferences.js:232–236` | Receiver call, grid, antenna (if supplied) and decoded sender data are sent to public PSK Reporter.; Disable spotting; Enabled; Eligible; Queued; Sent (UDP); Datagrams; Dropped; Deduplicated; Expired; Last send (UTC); Last error; Yes; No; — | Explicit disclosure, immediate disable, sender-record counts and local UDP send state; no claim of confirmed public collector delivery. Pending Edmund. |
| `ui/index.html:71,196–197`; `ui/preferences.js:6–9` | Colors; CQ in message; My Call in message; New DXCC; New Grid | WS `Configuration.ui:3036`, `models/DecodeHighlightingModel.cpp:136–141`. |
| `ui/index.html:197`; `ui/preferences.js:71–73` | New Grid / New DXCC: Heard this session; Foreground; Background; {rule} foreground; {rule} background | Novelty is received only, not worked-before; palette controls/accessibility pending Edmund. |
| `ui/feed.js` | Low confidence · {message} | A separate question mark flags uncertain FT8, FT4 and JS8Call decodes. The cell label keeps any highlight and incomplete frame warning. |
| `ui/feed.js` | {rule} · {message} | Accessibility and tooltip label for the applicable highlight. |
| `ui/index.html:201–204` | Decode depth; Fast; Normal; Deep; Apply settings | Depth label pending Edmund; levels WS `widgets/mainwindow.ui:5135,5210,5221`; existing Apply settings. |
| `ui/preferences.js:14,16,264–265` | Enter MHz with up to six decimal places; Invalid frequency; Invalid call; Invalid locator | Frequency and identity draft validation (first reused from listening). Pending Edmund. |

PSK Reporter and settings backend diagnostics are displayed verbatim in the
existing error/status regions. New potential reporter diagnostics pending Edmund:
“offline smoke transport” (test only), “valid My Call and My Grid are required for
reporting”, “control character in receiver identity”, “invalid UTC clock for
reporter”, “invalid receiver metadata”, “invalid sender metadata”, “no sender
record fits packet”, “no collector address”, “partial UDP datagram”, and
system resolver/socket error text. See `tdigi-core/src/reporter/` and
`tdigi-core/src/settings.rs` for validation details.

The DX columns and New DXCC highlights use the same Big CTY data in
`tdigi-core/src/cty.dat`. WAE-only and unknown entities do not claim
DXCC novelty. The packaged third-party notices include the original
permission notice from `ui/cty.dat_copyright.txt`.

Backend settings errors (pending Edmund): "PSK Reporter disabled locally; settings not saved because the profile changed or is busy", "My Call: invalid amateur callsign", and the strict validation/persistence diagnostics in `tdigi-core/src/settings.rs`; all are surfaced verbatim.

Test-only settings device labels (not shipped as selectable production devices):
“Test null output”, “Test disconnected output”; the deliberately disconnected
sink reports “Audio output unavailable”. The settings smoke selects these
outputs and uses the real listening PCM path; neither changes RX decode inputs.

### Settings review additions

| Origin | Exact text / format |
| --- | --- |
| `crates/tdigi-app/ui/index.html:204` | Reload settings |
| `crates/tdigi-app/src/controller.rs:695` | Default |
| `crates/tdigi-app/ui/preferences.js:135` | System default |
| `crates/tdigi-core/src/settings.rs:233–236` | Colors: expected six-digit foreground hex; Colors: expected six-digit background hex; Colors: text contrast must be at least 4.5:1 |
| `crates/tdigi-core/src/settings.rs:669–672` | config is locked by another writer: {error}; config changed on disk; reload settings before applying |
| `crates/tdigi-core/src/settings.rs:196–202,465–524` | My Grid: invalid station text; My Grid: expected a four- or six-character Maidenhead locator; unsupported settings version or non-SWL configuration; My Call: invalid station text; IARU Region: expected 1, 2 or 3; Station Details: invalid antenna or time zone text; decoder fallback must be an absolute path; imported config path must be absolute; Output: expected a device identifier; PSK Reporter: valid My Call and My Grid and explicit confirmation required; receive source and plan must both be present or absent |
| `crates/tdigi-core/src/settings.rs:533–542` | Working Frequencies: duplicate region/band/mode; Working Frequencies: {meters} m {mode} dial is outside the supported band |
| `crates/tdigi-core/src/settings.rs` | js8, js8-fast, js8-turbo, js8-slow, rtty, psk31, olivia, olivia16 | Slice IDs for JS8 speeds and continuous text profiles in a wideband plan. |
| `crates/tdigi-app/src/controller.rs:768,776,915,1082` | No settings file to reload; Window is closing; PSK Reporter disabled locally; settings not saved: {error}; Requested dial is not the primary frequency of this band plan |
| `crates/tdigi-core/src/settings.rs:308,348,413–446,581,593,676,698–699` | unsupported settings version; Invalid saved receiver at line {line}, column {column}; Band presets require a live source; expected a receive source; expected a receive plan; dial frequency overflow; config file exceeds size limit; config was replaced but directory sync failed; durability uncertain: {detail}; {error}; profile changed after replacement; {error}; could not reread profile: {reread} |

| Origin | Exact text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/src/controller.rs:1087` | Invalid dial frequency | Reject a receiver dial whose center-plus-offset arithmetic overflows. |
| `crates/tdigi-core/src/settings.rs` | Expected an integer settings version | Strict YAML version field type diagnostic. |
| `crates/tdigi-core/src/settings.rs` | Unknown field · Missing required field '{field}' · Duplicate field · Expected one settings document · Expected true or false · Invalid setting value · Invalid settings YAML | Shared CLI and desktop profile errors. Only missing fields name a schema key. |
| `crates/tdigi-core/src/settings.rs` | {reason} at line {line}, column {column} | YAML diagnostics with a known location, including existing SWL and gain hints. |

### CLI working frequencies

| Key | Exact text / format | Context |
| --- | --- | --- |
| `cli.working_frequencies` | `tdigi m1 working-frequencies --config <PROFILE>` | Command and required desktop profile argument. |
| `cli.working_frequencies_help` | List working frequencies for the saved IARU region without starting a receiver | Subcommand help. |
| `cli.working_frequencies_error` | Could not read or validate the desktop profile. Check --config. | Printed with the usual `tdigi: ` prefix. Omits paths and YAML values. |
| `cli.working_frequencies_mode` | `FT8`, `FT4`, `CW`, `JS8Call`, `Olivia`, `RTTY`, `PSK31` | Existing mode names. |
| `cli.working_frequencies_profile` | `-`, `Normal`, `Fast`, `Turbo`, `Slow`, `8/500`, `16/500`, `45.45 baud`, `31.25 baud` | A dash for modes without a profile, otherwise the existing decoder profile. |
| `cli.working_frequencies_flags` | `true`, `false` | Row enablement and decoder visibility. |
| `cli.working_frequencies_origin` | `default`, `override` | Origin of the effective row. |

The header and row format use literal tabs.

```text
region	meters	mode	profile	dial_hz	enabled	visible	origin
{region}	{meters}	{mode}	{profile}	{dial_hz}	{enabled}	{visible}	{origin}
```

## Web SDR input — pending Edmund

Placeholder tokens only. Do not treat them as final copy.

| Origin | Exact text | Purpose |
| --- | --- | --- |
| `crates/tdigi-app/ui/index.html` | websdr.option | Source picker entry for a KiwiSDR or Web-888 URL. |
| `crates/tdigi-app/ui/index.html` | websdr.url_label | Label for the typed WebSocket URL. |
| `crates/tdigi-app/ui/index.html` | websdr.url_placeholder | Empty-URL hint. |
| `crates/tdigi-app/ui/index.html` | websdr.password_label | Optional private-receiver password. |
| `crates/tdigi-app/ui/index.html` | websdr.opt_in_label | Per-server opt-in checkbox. |
| `crates/tdigi-app/ui/index.html` | websdr.one_slice | One connection supports several modes. |
| `crates/tdigi-app/ui/ipc.js` | websdr.name | Toolbar and status name for this source. |
| `crates/tdigi-app/src/picker.rs` | websdr.opt_in | Reject selection without the checkbox. |
| `crates/tdigi-core` | websdr.url | Reject a malformed receiver address. |
| `crates/tdigi-core` | websdr.password | Reject a password that would break the auth line. |
| `crates/tdigi-core` | websdr.password_tls | A receiver password requires `wss://`. |
| `crates/tdigi-core` | websdr.http_redirect | The server redirected the WebSocket upgrade. The client did not follow it. |
| `crates/tdigi-core` | websdr.timeout | The receiver did not finish connecting or confirm the tune before the deadline. |
| `crates/tdigi-core` | websdr.freq_offset | Invalid or changing receiver offset. |
| `crates/tdigi-core` | websdr.callsign | Reject an ident that is not a short callsign. |
| `crates/tdigi-core` | websdr.one_slice | Retired single-slice restriction. |
| `crates/tdigi-core` | websdr.rate | Reject a server rate the pipeline cannot use. |
| `crates/tdigi-core` | websdr.wideband | Reject a `/wb/` URL. |
| `crates/tdigi-core` | websdr.camp | Reject a camp query. |
| `crates/tdigi-core` | websdr.dial | Reject a dial outside the tuning range. |
| `crates/tdigi-core` | websdr.frame | Reject a short or partial `SND` frame. |
| `crates/tdigi-core` | websdr.compressed | Reject ADPCM `SND`. |
| `crates/tdigi-core` | websdr.not_iq | Reject a `SND` frame that is not IQ. |
| `crates/tdigi-core` | websdr.sample | Reject a non-finite sample. |
| `crates/tdigi-core` | websdr.closed | The socket closed before the stream was armed. |
| `crates/tdigi-core` | websdr.tls | No system TLS roots were available or the secure handshake rejected invalid data. Omit the requested hostname and the certificate’s names. |
| `crates/tdigi-core` | websdr.too_busy | Server has no free channel. Stop. |
| `crates/tdigi-core` | websdr.down | Receiver disabled. Stop. |
| `crates/tdigi-core` | websdr.redirect | Overflow redirect. Do not follow it. |
| `crates/tdigi-core` | websdr.badp | Password or access kick. Stop. |
| `crates/tdigi-core` | websdr.backoff | Busy backoff. Stop. Do not loop. |
| `crates/tdigi-core` | websdr.inactivity | Inactivity kick. Stop. |
| `crates/tdigi-cli/src/main.rs` | `web SDR requested: receiver=kiwi1 rate={rate} Hz rf_center={freq_hz} Hz offset={offset:+} Hz` | Identify the primary receiver without printing its URL. |
| `crates/tdigi-cli/src/main.rs` | `kiwi{number} {center_hz} Hz: {phase} {error}` | Use the same receiver number across reconnects. |
| `crates/tdigi-cli` | KiwiSDR negotiated {rate} Hz. Using RF center {center} Hz. | Report the effective preset and slice offsets after connecting at a different sample rate. |
| `crates/tdigi-core` | web SDR discontinuity: {kind:?} | `read_block` saw a sequence gap. `read_next` reports the gap instead. |

## Local branch check

The contributor script `scripts/check-branches.sh` prints the following
messages in the terminal.

- `Usage: {script} BASE TIP TIP [TIP ...]`
- `{ref} must be ahead of {base}`
- `{ref} repeats an earlier revision`
- `Applying {commit} to the snapshot`

## Arch package build

The package builder prints `Discarding invalid Qt source cache. Fetching from KDE.`
when a saved Qt source pack fails validation. If the first attempt to fetch
the source leaves no checkout, it prints
`Qt source download failed. Retrying in 10 seconds.`

## CLI jt9 launch check

| Context | Text or format |
| --- | --- |
| `tdigi m1 check-jt9` help | Run jt9 --help without opening a receiver or reading IQ |
| Executable option | `--jt9 <PATH>` with `[default: jt9]` |
| Successful launch | `jt9 --help succeeded for "{resolved path}"` |
| CLI diagnostic | `tdigi: {escaped error}` |
| Reused core errors | `jt9 executable '{path}' was not found` or `jt9 at '{path}' is not executable: {error}` |
| Failed launch | `jt9 at '{path}' failed its launch check: {error}` |
| Reused launch errors | `jt9 launch probe exited with {status}`, `jt9 launch probe timed out`, `jt9 launch probe was reaped outside TDIGI` or the system error |

The CLI escapes control characters in the resolved path and error messages.

## Bundled decoder diagnostics (bundle/jt9, PR #8)

Bundle/jt9 adds no application UI, installer-page, or marketing strings. The
existing effective decoder path and decoder discovery error report the
selected executable or missing external decoder. The private file-only jt9
has the following command-line diagnostics, which can surface in a decoder
failure report.

| File:line | Literal | Purpose | Edmund's replacement/status |
| --- | --- | --- | --- |
| `packaging/ws/patches/jt9.f90:48` | `Usage: jt9 -8\|-5 [-p period] [-d depth] [-w patience] [-m threads] [-a dir] [-t dir] slot.wav` | CLI help | Pending |
| `packaging/ws/patches/jt9.f90:62` | `Missing option argument` | Missing decoder parameter | Pending |
| `packaging/ws/patches/jt9.f90:93` | `Unsupported decoder option` | Reject unsupported modes/arguments | Pending |
| `packaging/ws/patches/jt9.f90:97` | `FT8 (-8) or FT4 (-5) and WAV file required` | Require receive mode and a file | Pending |
| `packaging/ws/patches/jt9.f90:102` | `Invalid period` | Reject mode/period mismatch | Pending |
| `packaging/ws/patches/jt9.f90:104` | `Invalid decoder option` | Reject invalid decoder options | Pending |
| `packaging/ws/patches/jt9.f90:112` | `FFTW thread initialization failed` | FFTW initialization diagnostic | Pending |
| `packaging/ws/patches/jt9.f90:121` | `Expected mono PCM16 12 kHz WAV` | Reject unsupported audio format | Pending |

## Working English placeholders for Edmund to revise

These replace the earlier raw keys. One connection supports multiple decoder modes; multi-slice mode opens independent connections.

| Key | Placeholder |
| --- | --- |
| `dxcc.adif_file` | ADIF log |
| `adif.submode_mismatch` | ADIF submode does not match the contact mode |
| `dxcc.band` | New band |
| `dxcc.band_mode` | New band and mode |
| `dxcc.country_csv` | Country list (CSV) |
| `dxcc.conflicting_locations` | Duplicate contacts disagree on location. Check the logbook. |
| `dxcc.country_dat` | Country prefixes (DAT) |
| `dxcc.country_error` | Import failed. Check both country files and the 5 MB limit. |
| `dxcc.country_import` | Import countries |
| `dxcc.country_imported` | Country list updated. |
| `dxcc.empty_import` | No contacts found. Check the ADIF file. |
| `dxcc.entity` | New entity |
| `dxcc.import` | Import log |
| `dxcc.import_error` | Import failed. Check the ADIF file and storage permissions. |
| `dxcc.imported` | Log imported. |
| `dxcc.invalid_file` | Choose an ADIF file up to 64 MB. |
| `dxcc.mode` | New mode |
| `dxcc.store_error` | Logbook unavailable. Check storage permissions. |
| `dxcc.too_many_queries` | Too many lookups. Request fewer contacts. |
| `dxcc.unconfirmed` | Unconfirmed |
| `example.option` | Example receiver |
| `ic7760.address` | CI-V address |
| `ic7760.audio_channel` | Input channel |
| `ic7760.audio_default` | System default |
| `ic7760.audio_device` | Audio input |
| `ic7760.audio_rate_changed` | Audio rate changed. Select the input again. |
| `ic7760.audio_scan` | Refresh inputs |
| `ic7760.audio_scan_failed` | Could not list audio inputs. Try again. |
| `ic7760.audio_scan_timeout` | Audio input scan timed out. Check your audio devices and try again. |
| `ic7760.audio_unavailable` | Audio input unavailable. Use a build with audio support. |
| `ic7760.baud` | Baud rate |
| `ic7760.cli` | IC-7760 receiver |
| `ic7760.control_failed` | Radio control failed. Check the CI-V port and address. |
| `ic7760.dual_watch_failed` | Dual Watch failed. Check both receivers. |
| `ic7760.frequency_changed` | Radio frequency changed. Select the receiver again. |
| `ic7760.frequency_range` | The IC-7760 receive frequency must be between 30 kHz and 60 MHz. |
| `ic7760.usb_required` | IC-7760 audio requires USB mode. Select USB on the receiver and start again. |
| `ic7760.invalid_channels` | Invalid input channels. Choose separate channels for each receiver. |
| `ic7760.invalid_settings` | Invalid radio settings. Check the port, address and baud rate. |
| `ic7760.main` | Main |
| `ic7760.multichannel_required` | IC-7760 Dual Watch is unavailable here. Select Main or Sub. |
| `ic7760.no_iq_controls` | IQ controls unavailable. Tune on the radio. |
| `ic7760.option` | Icom IC-7760 |
| `ic7760.port` | Serial port |
| `ic7760.ptt_cat` | CAT |
| `ic7760.ptt_dtr` | DTR |
| `ic7760.ptt_method` | Push-to-talk method |
| `ic7760.ptt_rts` | RTS |
| `ic7760.probe_busy` | An audio input scan or IC-7760 check is still running. Try again shortly. |
| `ic7760.probe_cancelled` | cancelled by operator |
| `ic7760.probe_failed` | Could not check the IC-7760. Try again. |
| `ic7760.probe_timeout` | IC-7760 check timed out. Check the audio input and CI-V port. |
| `ic7760.receiver` | Receiver |
| `ic7760.sub` | Sub |
| `ic7760.usb_a` | USB A |
| `ic7760.usb_b` | USB B |
| `ic7760.usb_send_off` | Set USB SEND to OFF on the radio before connecting. |
| `ic7760.use_radio_tuning` | Change frequency on the radio, then select the source again. |
| `ic7760.virtual_port` | Virtual port |
| `qrz.auth_error` | QRZ denied access. Check your API key. |
| `qrz.busy` | Sync in progress. Try again shortly. |
| `qrz.changed` | QRZ key changed during sync. Check the key and sync again. |
| `qrz.cache_error` | QRZ cache unavailable. Check storage permissions. |
| `qrz.delete_key` | Delete key |
| `qrz.heading` | QRZ Logbook |
| `qrz.invalid_key` | Invalid QRZ key. Check the key and try again. |
| `qrz.invalid_response` | Unexpected QRZ response. Try again later. |
| `qrz.key_label` | Logbook API key |
| `qrz.key_saved` | Key saved |
| `qrz.keychain_unavailable` | Keychain unavailable. Unlock it and try again. |
| `qrz.last_sync_label` | Last sync |
| `qrz.loading` | Loading… |
| `qrz.network_error` | QRZ connection failed. Check your network. |
| `qrz.no_key` | No key saved. Enter a QRZ API key. |
| `qrz.rate_limited` | QRZ request limit reached. Try again later. |
| `qrz.save_key` | Save key |
| `qrz.service_error` | QRZ service error. Try again later. |
| `qrz.status_label` | Status |
| `qrz.subscription_required` | QRZ may require a paid subscription for API access. |
| `qrz.sync` | Sync logbook |
| `qrz.unavailable` | QRZ unavailable. Try again later. |
| `qrz.vuccGridNeeded` | New grid |
| `qrz.vuccGridUnconfirmed` | Unconfirmed grid |
| `qrz.wasUnconfirmedPossible` | Possible unconfirmed state |
| `qrz.wazPossible` | Possible new zone |
| `qrz.wazUnconfirmedPossible` | Possible unconfirmed zone |
| `radio.audio.cancelled` | Audio capture cancelled. Start again to resume. |
| `radio.audio.discontinuous_block` | Audio interrupted. Restart capture. |
| `radio.audio.input_failed` | Audio capture failed. Check the input and permissions. |
| `radio.audio.input_timeout` | No audio received. Check the input and restart capture. |
| `radio.audio.input_missing` | Audio input missing. Select an available input. |
| `radio.audio.invalid_channels` | Invalid audio channel. Choose a channel on this input. |
| `radio.audio.invalid_dial` | Invalid audio dial. Check the receiver frequency. |
| `radio.audio.no_iq` | This input provides audio only. Select an IQ source for spectrum controls. |
| `radio.audio.nonfinite_sample` | Invalid audio sample. Restart capture. |
| `radio.audio.nonzero_offset` | Audio input requires zero offset. Tune on the radio. |
| `radio.audio.receiver_unavailable` | Receiver unavailable. Check the audio input. |
| `radio.audio.timeline_overflow` | Audio timeline exceeded its limit. Restart capture. |
| `radio.audio.unsupported_format` | Unsupported audio format. Choose another input. |
| `radio.driver.center` | Center frequency (Hz) |
| `radio.driver.invalid` | Invalid driver settings. Check the receiver configuration. |
| `radio.driver.invalid_json` | Invalid driver settings. Enter valid JSON. |
| `radio.driver.no_gain` | Driver gain is fixed. Remove the gain setting. |
| `radio.driver.rate` | Sample rate (S/s) |
| `radio.driver.readback` | Receiver settings differ from the request. Check rate and center. |
| `radio.driver.settings` | Driver settings (JSON) |
| `radio.driver.summary` | Receiver driver |
| `radio.driver.unavailable` | Driver unavailable. Select another source. |
| `radio.loopback.option` | Loopback receiver |
| `rigctld.frequency` | Invalid frequency. Check the radio range. |
| `rigctld.invalid_config` | Invalid rigctld settings. Check the endpoint and timeout. |
| `rigctld.invalid_reply` | Invalid rigctld response. Check the daemon version. |
| `rigctld.mode` | Unsupported mode or filter. Check the radio settings. |
| `rigctld.mode_mismatch` | rigctld reported a different mode. Check the radio settings. |
| `rigctld.option` | Hamlib rigctld |
| `rigctld.power` | Invalid power level. Check the radio settings. |
| `rigctld.receiver` | Wrong receiver. Select the active VFO. |
| `rigctld.rejected` | Radio rejected the command. Check Hamlib error |
| `rigctld.timeout` | Radio timed out. Check the rigctld connection. |
| `rigctld.transport` | Connection failed. Check the rigctld address and port. |
| `websdr.backoff` | Receiver requested a pause. Try later. |
| `websdr.backlog` | Too much receiver data is queued. Reconnect before changing frequency. |
| `websdr.badp` | Access denied. Check your password and receiver permissions. |
| `websdr.callsign` | Invalid station callsign. Check your station settings. |
| `websdr.closed` | Receiver disconnected. Try connecting again. |
| `websdr.compressed` | Compressed IQ is unsupported. Choose a regular KiwiSDR channel. |
| `websdr.dial` | Frequency outside the receiver range. Check the band and receiver offset. |
| `websdr.down` | Receiver offline. Try another receiver. |
| `websdr.frame` | Invalid IQ frame. Reconnect to the receiver. |
| `websdr.http_redirect` | Receiver redirected the connection. Enter the final address directly. |
| `websdr.inactivity` | Receiver disconnected after inactivity. Reconnect. |
| `websdr.ip_limit` | Receiver listening limit reached. Choose another receiver or try again later. |
| `websdr.operator_kick` | The receiver operator ended this connection. Choose another receiver. |
| `websdr.name` | KiwiSDR / Web-888 |
| `websdr.not_iq` | Expected IQ samples. Choose a regular KiwiSDR channel. |
| `websdr.one_slice` | One connection can decode several modes. Choose Listen on an inactive mode to move the receiver. |
| `websdr.opt_in` | Confirm permission to connect to this receiver. |
| `websdr.opt_in_label` | Connect to this receiver and share my station callsign if set |
| `websdr.station_call` | KiwiSDR accepts up to 16 characters in My Call (A–Z, 0–9 and /). |
| `websdr.option` | KiwiSDR / Web-888 |
| `websdr.password` | Invalid receiver password. Check for spaces or control characters. |
| `websdr.password_label` | Password (optional, HTTPS or WSS only) |
| `websdr.password_tls` | A receiver password needs a secure connection. Use https:// or wss://. |
| `websdr.rate` | Unsupported receiver sample rate. Try another receiver. |
| `websdr.redirect` | Receiver redirected the connection. Enter the final address directly. |
| `websdr.sample` | Invalid IQ sample. Reconnect to the receiver. |
| `websdr.timeout` | Receiver timed out. Check the address and try again. |
| `websdr.tls` | Secure connection failed. Check the hostname and certificate. |
| `websdr.too_busy` | Receiver full. Try later or choose another receiver. |
| `websdr.url_label` | Receiver address |
| `websdr.url_placeholder` | host:8073 or https://host |
| websdr.url | Couldn't read that receiver address. Try host:8073 or http://host:8073. |
| websdr.camp | Camp mode is unsupported. Open the regular receiver address. |
| websdr.wideband | Wideband mode is unsupported. Use the regular receiver address. |
| websdr.freq_offset | Receiver frequency offset changed or is invalid. Reconnect to check tuning. |
| websdr.tune | Listen / Listen on {mode} (not "Tune": the SWL rule bans TX/Tune/PTT controls and the smoke test treats them as transmit controls) |
| websdr.mode | No enabled frequency for this mode. Check Working Frequencies or choose another band. |
| websdr.filter | The KiwiSDR filter cannot fit {focus}. Widen the filter cuts or choose another mode. |
| websdr.js8 | JS8Call needs the js8 and tdigi-js8-text helpers. Install both and restart TDIGI. |
| websdr.controls | Use a band or mode button to tune this receiver. |
| websdr.source | Choose a KiwiSDR source for this plan. |
| websdr.mode_source | Mode tuning requires a KiwiSDR source. |
| websdr.rate_change | Receiver sample rate changed. Reconnect to update the bandwidth. |

## CLI receiver status

| Where | Text or format | Context |
| --- | --- | --- |
| `--receiver-status` | Show receiver settings and KiwiSDR connection changes on stderr | Optional for `m1 live` and `m1 replay`. |
| Single source | `receiver status: receiver=1 source={type} state=opened` | Once per successful open, followed by the settings below. |
| Source type | `file`, `rtl_tcp`, `soapy`, `web_sdr`, `driver`, `ic7760` | Public source categories. |
| Multi-Kiwi | `receiver status: receiver={number} source=web_sdr attempt={attempt} state={state}` | Receiver numbers and attempts start at 1. Attempt 0 means stopped before the first connection. |
| Connection state | `connecting`, `connected`, `too_busy`, `dropped`, `reconnecting`, `stopped` | Only a connected receiver includes settings. |
| Retry | `retry_in_ms={milliseconds}` | Delay before the next connection attempt, when scheduled. |
| Settings | `readback={origin} rf_center_hz={center} rate_hz={rate} timing={clock} gain_db={gain}` | RF readback is `fileMetadata`, `driver` or `requested`. Clock is `fileUtc` or `hostArrivalUtc`. Gain is a reported number in dB or `n/a`. |
| Single KiwiSDR refusal | `Receiver full. Try later or choose another receiver.`, `Receiver offline. Try another receiver.`, `Receiver redirected the connection. Check the address.` | Details from the remote server stay hidden. |
| Single KiwiSDR disconnect | `Access denied. Check your password and receiver permissions.`, `Receiver requested a pause. Try later.`, `Receiver disconnected after inactivity. Reconnect.` | Safe reason shown after `tdigi: `. |
| Multi-Kiwi shutdown | `receiver totals: captured_samples={n} dropped_samples={n} overflows={n} unknown_gaps={n} slots_decoded={n} slots_dropped={n} decoder_failures={n} clipped_samples={n} cw_events_dropped={n} audio_blocks_dropped={n} text_events_dropped={n} digital_events_dropped={n}` | Numeric totals across all receivers, with no slice names. |
| Multi-Kiwi failure | `receiver {number}: {advice}` | Fixed advice for a failed attempt with a recognized cause. |
| Connection errors | `Couldn't read that receiver address. Try host:8073.`, `Could not connect to rtl_tcp. Check the host and port.` | Avoid private connection details. |
| Device selection | `No matching SoapySDR receiver. Check the driver and serial number.`, `More than one SoapySDR receiver matches. Select a unique device.`, `RTL-SDR receivers need distinct serial numbers.` | The device names and serial numbers stay private. |
| Hidden details | `[redacted]`, `receiver=kiwi1`, `serial=[redacted]`, `slice: {number}` | Receiver status hides selectors and uses one-based slice numbers in startup lines, warnings and counters. |
| Argument and file errors | `Invalid arguments. Use --help to check the options.`, `Choose a regular IQ file.`, `Choose a regular config file.`, `Check the decoder path for the selected mode.` | Avoid printing raw values or local paths. |
| Other failures | `Session failed. Run locally without --receiver-status for details.` | Fallback for a private or oversized diagnostic. |

## Multi-slice KiwiSDR — working English for owner review

| Origin | Exact text / format |
| --- | --- |
| `ui/index.html` | For public receivers, use a different receiver address for each slice. |
| `ui/index.html` | Add slice |
| `ui/index.html` | Slice 2 receiver address; Slice 3 receiver address |
| `ui/index.html` | Slice 2 mode; Slice 3 mode |
| `ui/index.html` | FT8 / FT4 / JS8Call |
| `ui/index.html` | Allow multiple slots on the same receiver |
| `ui/index.html` | Leave an extra address empty to remove that slice. Stop receiving before changing the slice layout or band. |
| `ui/index.html` | Connect to these receivers and share my station callsign if set |
| `ui/index.html` | Receiver slices |
| `ui/kiwi-slices.js` | Connecting; Connected; Too busy; Dropped; Reconnecting; Stopped |
| `ui/kiwi-slices.js` | Slice {number} · {receiver address} · {center, six decimals} MHz · {state} |
| `ui/kiwi-slices.js` | · Retrying in up to {seconds} s; · {receiver error} |
| `ui/kiwi-slices.js` | Slice {number} waterfall |
| `source/multi_kiwi.rs` | Choose one to three receiver slices. |
| `source/multi_kiwi.rs` | Allow multiple slots on the same receiver, or choose a different receiver address. |
| `source/multi_kiwi.rs` | Receiver disconnected. Retrying this slice. |
| `source/multi_kiwi.rs` | All receivers refused access. Choose another receiver or try later. |
| `source/multi_kiwi.rs` | Receiver worker failed. |
| `settings.rs` | Choose a mode for each receiver slice. |
| `radio/registry.rs` | Use the multi-slice session for this receiver plan. |
| `examples/kiwi-live.rs` | usage: kiwi-live RECEIVER[,RECEIVER[,RECEIVER]] [JT9] [--allow-shared] |
| `tdigi-cli/src/main.rs` | {receiver} {center} Hz: {connection state} {error} |

Existing mode names, address hints, MHz/Hz units, smart-parser errors, and Kiwi
connection diagnostics are reused. CLI/example debug output also includes the
slice ID, attempt number, retry delay, sample rate, receiver address, RF context,
records and session counters. These are diagnostics, not receive controls.
Historical key tables above now omit the obsolete untranslated-key prefix.

## Saved award lookup in the CLI

| Key | Text or format | Context |
| --- | --- | --- |
| `cli.lookup_awards` | `lookup-awards` | Check DXCC worked and confirmed status in a saved award store |
| `cli.lookup_store` | `--store <FILE>` | Read a saved desktop award store (awards.json) without changing it |
| `cli.lookup_call` | `--call <CALL>` | Resolve this callsign using the bundled country data |
| `cli.lookup_dial` | `--dial-hz <HZ>` | Select the ADIF band from the dial frequency in hertz |
| `cli.lookup_mode` | `--mode <MODE>` | Check this mode across all saved sources |
| `cli.lookup_modes` | `ft8`, `ft4`, `js8call`, `olivia`, `rtty`, `cw`, `psk31` | Clap lists the existing decoder names and handles missing or invalid arguments. |
| `cli.lookup_query` | `call={call} dxcc_code={code} band={band} mode={mode}` | Normalized query and bundled DXCC code. |
| `cli.lookup_status` | `entity_worked`, `entity_confirmed`, `band_worked`, `band_confirmed`, `mode_worked`, `mode_confirmed`, `band_mode_worked`, `band_mode_confirmed` | Each field ends in `=true` or `=false`. |
| `cli.lookup_invalid_call` | --call must be a valid callsign | Invalid callsign syntax. |
| `cli.lookup_unknown_call` | --call has no DXCC code in the bundled country data | Unresolved entity. |
| `cli.lookup_invalid_band` | --dial-hz must fall within a supported ADIF band | No band for this frequency. |
| `cli.lookup_missing_store` | --store file was not found | Missing input file. |
| `cli.lookup_unreadable_store` | --store must be a readable regular file | File type, permission or read failure. |
| `cli.lookup_invalid_store` | --store does not contain a valid TDIGI award store | Malformed snapshot. Contact details stay private. |
| `cli.lookup_uninitialized` | --store has no saved award sources | The store has never been populated or the last source was removed. |

## CLI slice status

| Where | Working English | Context |
| --- | --- | --- |
| `--slice-status` | Show slice state changes on stderr | Optional for `m1 replay` and `m1 live`. |
| Slice state | `slice status: "{slice}" {mode} dial={frequency} Hz epoch={epoch} ({state})` | One line per delivered state. Includes the existing mode profile when available, such as `JS8Call (Fast)`. |
| WebSDR receiver | `url=[redacted]`, `kiwi{number}` | Startup and connection labels with slice status enabled. |
| State labels | Capturing, Gap, Capture ended, Outside usable span, Centre unverified | Current capture state for the named slice. |
| Field markers | `…`, `[redacted]`, `kiwi{number}-[redacted]` | Long text is shortened. Recognized URLs and credential fields are hidden. Receiver numbers remain visible on status and warning lines. |
| Capture totals | `capture: samples={received} lost_samples={measured loss} overflows={overflows} unknown_gaps={gaps of unknown length}` | Final input counters with slice status enabled. |
| Multi-Kiwi warnings | `warning: {diagnostic}` | Reuses the single-receiver warning text with or without the flag. With slice status on, the existing SWL summary also covers multi-Kiwi. |

## CLI spectrum summary

| Where | Wording | Context |
| --- | --- | --- |
| `--spectrum-summary` | Report each receiver's strongest IQ bin on stderr at exit. Audio-only inputs have no IQ spectrum. | Replay and live help |
| Peak | `spectrum: receiver={id} rows={count} bin={bin} level={level} rf_hz={frequency} center_hz={center} rate_hz={rate}` | Strongest observed bin per receiver |
| Display floor | `spectrum: receiver={id} rows={count} level=0 (all bins at the display floor) center_hz={center} rate_hz={rate}` | All observed levels were zero |
| No rows | `spectrum: receiver={id} rows=0 (no complete IQ rows)` | No complete row arrived |

## CLI decode information

| Key | Placeholder | Context |
| --- | --- | --- |
| `cli.decode_info` | `--decode-info` | Optional digital record fields for replay and live reception. |
| `cli.decode_info_help` | Append confidence, provenance and JS8 frame details to digital records | Help for both commands. |
| `cli.decode_confidence` | `low_confidence=true`, `low_confidence=false` | Decoder confidence flag. |
| `cli.decode_provenance` | `provenance=live`, `provenance=replay` | Origin of the decode. |
| `cli.js8_speed` | `js8_speed=A`, `js8_speed=B`, `js8_speed=C`, `js8_speed=E` | JS8Call speed letter. |
| `cli.js8_profile` | `js8_profile=Normal`, `js8_profile=Fast`, `js8_profile=Turbo`, `js8_profile=Slow`, `js8_profile=unknown` | JS8Call profile name. |
| `cli.js8_status` | `js8_status=complete`, `js8_status=partial`, `js8_status=unknown` | Assembly status for this message. |
| `cli.js8_frames` | `js8_frames={count}`, `js8_frames=unknown` | Number of frames in the message when available. |

## Decode visibility and DX information

Working English placeholders for the new advanced settings, decode headings, tooltip, CLI flags, and validation.

| Key / where | Placeholder | Context |
| --- | --- | --- |
| `settings.panes` | Panes | Toolbar shortcut and Settings tab. |
| `settings.decoder_modes` | Decode panes | Panes heading. |
| `settings.panes_locked` | Stop receive to change panes. | Shown while receiving. |
| `settings.psk_pane` | PSK31 appears only while active. | Explains when PSK31 is visible. |
| `settings.decoder_modes_help` | Show the modes you want to decode. Hidden modes stop decoding. Keep at least one mode in your receive plan selected. | Explains the mode toggles. |
| `settings.mode.*` | FT8; FT4; JS8Call; Olivia; RTTY; CW; PSK31 | Individual visibility toggles. |
| `settings.decode_columns` | Decode columns | Advanced settings heading. |
| `settings.decode_columns_help` | Distance uses the decoded grid when available. A ~ value is estimated from the DXCC country centre. | Explains approximate distances. |
| `settings.column.*` | Call; DXCC country; DXCC prefix; Distance (km); Bearing (°) | Individual column toggles. |
| `feed.column.*` | Call; DXCC; Prefix; km; Bearing | Decode table headings. |
| `feed.approximate` | Approximate: DXCC country centre | Tooltip on estimated distance and bearing. |
| `settings.mode_required` | Keep at least one decoder mode visible | Validation when every mode is hidden. |
| `settings.plan_mode_required` | Enable at least one decoder mode used by this receive plan | Validation when the plan has no remaining decoder slices. |
| `cli.disable_mode_help` | Skip a mode for this session. Repeat as needed. Use js8call for all speeds or olivia for both profiles | Help for `--disable-mode <MODE>` on live and replay. |
| `cli.disable_mode_values` | ft8, ft4, js8call, js8fast, js8turbo, js8slow, olivia, olivia16, rtty, cw, psk31 | Choices in help and invalid-value errors. |
| `cli.disable_mode_invalid` | `invalid value '{value}' for '--disable-mode <MODE>'` | Unknown mode. |
| `cli.disable_mode_missing` | `a value is required for '--disable-mode <MODE>' but none was supplied` | Missing mode name. |
| `cli.no_slices` | No enabled decoder slices remain | CLI error after `--disable-mode` removes all slices. |
| `cli.js8_partial` | Incomplete JS8 message on {slice} at {utc} ({audio_hz} Hz). | Single-receiver CLI warning on stderr. |
| `crates/tdigi-cli/src/output.rs` | Could not write decoded output: {error} | CLI output failed, for example when the destination fills up. |
| `cli.own_grid_invalid` | --own-grid must be a four or six character Maidenhead locator | CLI grid validation. |
| `cli.depth` | `--depth <DEPTH>` | CLI option on replay and live. |
| `cli.depth_help` | Set FT8/FT4 decode depth for this run only (fast, normal, or deep) | CLI help on replay and live. |
| `cli.depth_invalid` | `invalid value '{value}' for '--depth <DEPTH>': expected fast, normal, or deep` | CLI validation on replay and live. |
| `cli.disable_mode` | --disable-mode | CLI option to skip configured decoder slices. |
| `cli.enable_mode` | `--enable-mode <MODE>` | Repeatable replay and live option. Requires `--config` and reuses the `--disable-mode` mode choices. |
| `cli.enable_mode_help` | Include a hidden decoder family from the profile for this session. Repeat as needed | CLI help for the visibility override. |
| `cli.mode_conflict` | --enable-mode and --disable-mode cannot name the same family | Conflicting CLI mode choices. |
| `cli.first_heard` | `--first-heard <FIRST_HEARD>` | Optional digital display filter for live and replay. |
| `cli.first_heard_help` | Show only digital decodes from a new grid or DXCC entity this session | Help for both commands. |
| `cli.first_heard_values` | grid, dxcc, either | Choices shown in help and invalid-value errors. |
| `cli.mode` | `--mode <MODE>` | Select one mode for IQ replay or live rtl_tcp. |
| `cli.mode_help` | Decode one mode at --offset (default ft8). Use js8 or js8call for normal speed | Help for both commands. |
| `cli.mode_values` | ft8, ft4, cw, rtty, psk31, olivia, olivia16, js8call, js8fast, js8turbo, js8slow | Choices shown by clap in help and invalid-value errors. |
| `cli.mode_invalid` | `invalid value '{value}' for '--mode <MODE>'` | Unknown mode. |
| `cli.mode_missing` | `a value is required for '--mode <MODE>' but none was supplied` | Missing mode name. |
| `cli.mode_config` | `the argument '--mode <MODE>' cannot be used with '--config <CONFIG>'` | YAML already defines the slices. |
| `cli.mode_repeat` | `the argument '--mode <MODE>' cannot be used multiple times` | Direct commands accept one mode. |
| `cli.mode_offset` | `the following required arguments were not provided:` `--offset <OFFSET>` | Missing dial offset for an explicit mode. |
| `cli.dx_info` | `--dx-info` | Append DX fields to digital decodes using bundled or local Big CTY data |
| `cli.cty_dat` | `--cty-dat <FILE>` | Use a local Big CTY DAT file with --cty-csv and --dx-info |
| `cli.cty_csv` | `--cty-csv <FILE>` | Use the matching Big CTY CSV file with --cty-dat and --dx-info |
| `cli.text_lines` | --text-lines | Replay option for continuous text. |
| `cli.text_lines_help` | Group CW, RTTY, PSK31 and Olivia text into lines per slice | Help for `tdigi m1 replay --text-lines`. |
| `cli.cq_only` | --cq-only | Display filter for `m1 replay` and `m1 live`. |
| `cli.cq_only_help` | Show only CQ calls for FT8, FT4 and JS8Call | Help for `--cq-only`. |
| `cli.own_grid` | --own-grid | CLI option for the operator's Maidenhead locator. |
| `cli.dx_fields` | call; dxcc; prefix; distance_km; bearing_deg; approx | Field names appended with `--dx-info`. |
| `cli.awards_adif` | `--awards-adif <FILE>` | Append DXCC and 6 m/2 m VUCC status from a local ADIF log to digital decodes |
| `cli.award` | `award=new_entity`, `award=new_band`, `award=new_mode`, `award=unconfirmed`, `award=new_band_mode`, `award=confirmed`, `award=unknown` | One DXCC entity status per digital decode. |
| `cli.vucc` | `vucc=new`, `vucc=unconfirmed`, `vucc=confirmed`, `vucc=unknown` | Grid square status after `award=` on 6 m and 2 m only. |
| `cli.awards_error` | `--awards-adif: {error}` | The file check, read, ADIF parser or award store rejected the log. |
| `cli.awards_file` | Expected a regular file up to 64 MiB. | File type or size check failed. |
| `cli.awards_empty` | No contacts found. Check the ADIF file. | Empty import, as in `dxcc.empty_import`. |
| `cli.awards_parse` | ADIF file too large, unterminated ADIF tag, invalid ADIF field, incomplete ADIF record, missing ADIF QSO field, unknown ADIF frequency band | Existing ADIF parser errors shown in `cli.awards_error`. Read and number conversion errors use the system or Rust message. |
| `cli.awards_merge` | invalid QSO, conflicting DXCC for duplicate QSO | Existing contact validation errors shown in `cli.awards_error`. |
| `cli.slice_info` | `--slice-info` | Optional slice fields for live and replay. |
| `cli.slice_info_help` | Append the slice name, dial frequency and signal frequency to digital decodes | Help for both commands. |
| `cli.slice_fields` | `slice={name} dial_hz={dial} rf_hz={signal}` | Percent-encoded slice name, dial and signal frequency in Hz. The last value is empty on overflow. |


## USB receive input

| Context | English text |
| --- | --- |
| Picker | USB audio / stereo IQ · Audio input · System default · Refresh inputs |
| Channels | Input channels · Mono · Left · Right · Mix left and right · Stereo IQ (I left, Q right) · Swap I and Q |
| Tuning | Sample rate (Hz) · Radio dial (Hz) · Follow dial and mode · Manual · Hamlib rigctld · flrig XML-RPC · CAT address (IP:port) · 127.0.0.1:4532 · 127.0.0.1:12345 |
| Status | USB audio · Stereo IQ · Following rigctld dial and mode |
| Validation | Check the audio input, channel and CAT address (IP:port). |
| Validation | Choose an input, a positive dial frequency and a valid CAT port. |
| Validation | Swap requires stereo IQ. |
| Device | Input needs {needed} channel(s) at {rate} Hz. Choose another rate or device. |
| Capture | Stereo channels lost synchronization. |
| CAT | Unsupported CAT mode {mode}. Select USB or LSB. |
| CAT | Invalid radio frequency. |
| CLI | List CPAL capture device IDs and names. · CPAL input ID from tdigi audio-inputs (default: system input) · Follow the rigctld dial and sideband |
| CLI | rtl_tcp options cannot be combined with USB audio · Audio input options require --source usb_audio |

## FlexRadio SmartSDR

Working English for the desktop picker, CLI and radio errors.

- FlexRadio SmartSDR (experimental)
- Driver settings example `{"address":"192.168.1.20:4992","channel":1}`
- Listen for SmartSDR LAN broadcasts for five seconds
- SmartSDR slice index (default 0)
- SmartSDR DAX channel (default 1)
- Receive DAX audio instead of panadapter IQ
- Set the SmartSDR slice mode when opening DAX audio
- Bind to a SmartSDR GUI client ID
- FlexRadio options require `--source smartsdr`
- Choose only SmartSDR options for this source.
- Check the SmartSDR address, slice, DAX channel, mode and rate.
- SmartSDR tuning or DAX routing changed. Check the radio and restart capture.
- SmartSDR interlock did not confirm receive. Check the radio before changing the slice.
- SmartSDR packet loss. Restart capture.
- Invalid SmartSDR packet. Check the DAX stream and sample rate.
- Invalid SmartSDR reply. Reconnect to the radio.
- SmartSDR disconnected. Check the radio and network.
- SmartSDR timed out. Check the radio and network.
- SmartSDR rejected the command ({code}). Check radio settings.
- SmartSDR transmit unavailable. Check the TX slice, dial, DAX and interlock.
- SmartSDR audio stopped or late. Check the radio.
- Radio audio output unavailable.

## TCI radio

| Context | English text |
| --- | --- |
| Picker and readback | TCI (ExpertSDR / Thetis) · Following TCI receiver |
| Desktop manual transmission | TCI message · Send once |
| Driver settings | Check the TCI IP address, port, stream and sample rate. |
| Initialization | Invalid TCI response. Check the server and receiver number. |
| Stream | Invalid TCI stream. Check the sample rate and format. |
| Disconnect | TCI disconnected. Check the radio and reconnect. |
| Packet counter | TCI packet lost. Restart the stream. |
| Manual CAT | TCI reports PTT is active. Return to receive before changing radio settings. |
| Audio | Select USB, LSB, DIGU, DIGL or CW for TCI audio. |
| CAT | Unsupported TCI mode. · TCI power control is unavailable. |
| TX | TCI transmit unavailable. Check the dial, USB or DIGU mode, split, XIT and TX permission. |
| Stop | TCI transmission stopped. · TCI release not confirmed. Check PTT on the radio. |
| CLI options | TCI options require `--source tci` · TCI cannot use USB or rtl_tcp options |
| CLI transmission | Confirm authorization with `--licensed`. · Check the TCI transmit profile, station call and band. · Select a TCI source. · Check PTT on the radio. · TCI transmission scheduled. Press Ctrl+C to stop. |
| CLI commands | Read TCI state or change VFO A and modulation. · Send one scheduled FT8 or FT4 message with an enabled TCI profile. |
| CLI help | Zero-based TCI receiver (default 0). · Your local TDIGI settings with TCI PTT enabled. · Expected VFO A in Hz. The radio must already be tuned. · Confirm your licence covers this transmission and arm one message. |
| Desktop CAT | TCI radio control · VFO A (Hz) · Radio mode · Keep current mode · Apply to radio · Read radio |
| CLI summary | TDIGI — FT8/FT4/CW monitoring and manual TCI transmit |

## OpenHPSDR

| Area | English copy |
| --- | --- |
| Picker | OpenHPSDR / Hermes-Lite 2 / ANAN · OpenHPSDR |
| Settings | Enter the radio address and protocol. Use 1 for Hermes-Lite 2 or 2 for ANAN-G2. Example `{"endpoint":"192.168.1.20:1024","protocol":1,"attenuation_db":0}` |
| Manual TX | OpenHPSDR message · Send once · Send FT8 once · Send FT4 once |
| Discovery | OpenHPSDR timed out. Check the address and protocol. · Invalid OpenHPSDR discovery reply. · OpenHPSDR is already in use. |
| Stream | Invalid OpenHPSDR IQ packet. · OpenHPSDR lost IQ samples. · Hermes-Lite transmit FIFO error. · OpenHPSDR transmit underrun. |
| CLI | TDIGI — FT8/FT4/CW monitoring and manual OpenHPSDR transmission · OpenHPSDR protocol (1 for Hermes-Lite 2, 2 for ANAN-G2) · OpenHPSDR input attenuation in dB (0 to 31) |
| CLI | Radio protocol and attenuation require --source openhpsdr. · Select only OpenHPSDR options. |
| CLI | Send one scheduled FT8 or FT4 message using a trusted OpenHPSDR station profile · Confirm operating privileges and arm this transmission once · Confirm operating privileges with --arm. |

## Native serial CAT and audio presets

Working English for the USB audio picker, Audio settings, live status and single-message dialog.

| Context | Text |
| --- | --- |
| Picker | Radio preset · Manual dial or rigctld · CAT serial port · Baud rate · CI-V address |
| Model choices | Icom IC-705 · Icom IC-7300 · Icom IC-7610 · Icom IC-9700 · Icom IC-905 · Yaesu FTDX10 · Yaesu FTDX101D / MP · Yaesu FT-710 · Kenwood TS-890S · Kenwood TS-990S · Elecraft K4 · Elecraft KX3 |
| Before opening | Disable serial keying and USB SEND before connecting. Use VFO A or Main and turn off automatic CAT updates. |
| USB route | Select the radio’s USB audio input and match the CAT baud rate. |
| KX3 route | ACC1 for CAT. Use PHONES for audio or RX I/Q into a 48000 Hz stereo line input. |
| Tracking | Following the radio dial and mode |
| TX settings | IC-705 transmit · Transmit audio output · Choose the radio output · Enable IC-705 CAT PTT |
| TX setup | Use USB-D, USB modulation, simplex and a 3-minute timeout. Verify the output on a dummy load. |
| TX message | Send message · Standard message · {mode} standard message · {dial} · Cancel · Send once |
| Audio validation | Check the audio input, channel and CAT settings. · Choose either native CAT or rigctld. |
| Serial validation | Check the CAT port, baud rate and radio preset. · Choose a CI-V address from 02 to DF. · Native stereo IQ requires a KX3 and a 48000 Hz stereo input. |
| CAT errors | CI-V model mismatch. Check the radio preset. · Invalid CAT reply. Check the port, baud rate and radio preset. · Select USB, LSB or a supported data sideband on the radio. · Unexpected CAT traffic. Disable automatic updates on the radio. · CAT response timed out. |
| Keying guard | Check IC-705 dial, simplex, USB-D, USB modulation and 3-minute timeout. |
| CLI | Native CAT preset: ic705, ic7300, ic7610, ic9700, ic905, ftdx10, ftdx101, ft710, ts890s, ts990s, k4, kx3 · Serial port for native CAT. Disable RTS/DTR keying before connecting · Two hexadecimal digits, overriding the Icom preset address · Use two hexadecimal digits. · Unknown radio preset. · USB audio {rate} Hz, native CAT, offset={offset} Hz · CAT: {dial} Hz {sideband} · CAT: {dial} Hz |

### Local Big CTY diagnostics for CLI live and replay

Clap lists the missing flags in its standard required-argument diagnostic
when either country file is supplied without its partner or `--dx-info`.
The read errors include the operating system or UTF-8 error, or one of the
file checks below. Parser errors use the existing core wording.

| Key | English text | Context |
| --- | --- | --- |
| `cli.cty_dat_read` | Cannot read Big CTY DAT file ({e}) | Reading the DAT path. |
| `cli.cty_csv_read` | Cannot read Big CTY CSV file ({e}) | Reading the CSV path. |
| `cli.cty_file_type` | not a regular file | Directory, pipe or device. |
| `cli.cty_size` | Big CTY file exceeds 5,000,000 bytes | Applies independently to each file. |
| `cli.cty_count` | Big CTY requires at least 300 entities | Incomplete country list. |
| `cli.cty_header_size` | Big CTY country header exceeds 512 bytes | Long DAT record header. |
| `cli.cty_mismatch` | CTY files do not match | Missing CSV prefix. |
| `cli.cty_csv_format` | `invalid CTY CSV`, `invalid CTY DXCC code` | CSV rows. |
| `cli.cty_header` | `invalid CTY entity header`, `empty CTY entity prefix`, `incomplete CTY file` | DAT structure. |
| `cli.cty_location` | `invalid CTY zone`, `invalid CTY continent`, `invalid CTY latitude`, `invalid CTY longitude`, `invalid CTY coordinates` | DAT location fields. |
| `cli.cty_alias` | `invalid CTY alias`, `invalid CTY override`, `unterminated CTY override` | DAT aliases. |

## Offline WAV replay

| CLI context | English text |
| --- | --- |
| `m1 replay-wav` | Decode a recorded mono WAV in complete UTC slots |
| `--wav <FILE>` | Mono 16-bit PCM or 32-bit float WAV file |
| `--dial-hz <DIAL_HZ>` | USB dial frequency in Hz when the audio was recorded |
| `--start-utc <START_UTC>` | Time of the first sample in RFC 3339 format with a time zone |
| `--mode <MODE>` (`ft8`, `ft4`) | Decode one mode at the recorded dial |
| `--dx-info` | Append DX fields to digital decodes using bundled or local Big CTY data |
| `--own-grid` | Maidenhead locator for distance and bearing with --dx-info |
| `--jt9` | Path to the jt9 decoder (defaults to jt9 on PATH) |
| Source diagnostic | `WAV: rate={rate} Hz dial={dial} Hz mode={mode}` |
| Invalid timestamp | Use an RFC 3339 timestamp with a time zone for --start-utc |
| UTC conversion | The WAV start time is outside the UTC range |
| Recording duration | The WAV recording extends beyond the UTC range |
| File type | Could not read WAV file (not a regular file: {path}) |
| RIFF size | WAV file length does not match its header |
| RIFF chunks | Use a WAV file with one format chunk followed by one audio data chunk |
| Header or sample read | Could not read WAV file ({error}) |
| Channels or encoding | Use a mono 16-bit PCM or 32-bit float WAV file |
| Sample rate | Use a WAV sample rate between 12000 and 3200000 Hz in multiples of 50 Hz |
| Empty recording | The WAV file contains no samples |
| Float sample | WAV samples must be finite and between -1 and 1 |
| Sample index | WAV sample count overflow |

The command reuses the standard argument parser for missing or invalid values, the existing decoder and grid options, and the usual session errors and completion statistics.

## CLI JSON Lines

| Key | Exact text or public field names | Context |
| --- | --- | --- |
| `cli.jsonl` | `--jsonl` | Optional output format for `m1 replay`, `m1 replay-wav` and `m1 live`. |
| `cli.jsonl_help` | Write one JSON object per digital decode, CW character or text fragment to stdout | Help for both commands. |
| `cli.jsonl_record` | `kind`, `utc`, `slice`, `mode`, `dial_hz`, `df_hz`, `rf_hz`, `provenance`, `message` | Kinds are `digital`, `cw`, `text`. Provenance is `live` or `replay`. |
| `cli.jsonl_epoch` | `rf_epoch` | Connection attempt on multi-Kiwi records. |
| `cli.jsonl_digital` | `snr_db`, `dt_s`, `low_confidence`, `profile`, `partial`, `js8_speed`, `js8_frames`, `award`, `vucc` | JS8Call profiles are `Normal`, `Fast`, `Turbo`, `Slow`. Partial status depends on assembly metadata. |
| `cli.jsonl_cw` | `segment`, `mark_start_utc`, `tone_hz`, `wpm`, `confidence` | CW characters and word spaces. |
| `cli.jsonl_text` | `profile`, `segment`, `fragment_index` | Text profiles are `45.45 baud`, `31.25 baud`, `8/500`, `16/500`. |
| `cli.jsonl_dx` | `dx`, `call`, `dxcc`, `prefix`, `distance_km`, `bearing_deg`, `approx` | Nested digital fields for a successful `--dx-info` lookup. |
| `cli.decode_output_error` | `Could not write decoded output:` | Followed by the output error on stderr. A closed pipe stops reception quietly. |
| `cli.jsonl_utc_error` | Decode timestamp is outside the RFC 3339 range | A record timestamp could not be written as UTC. |
| `feed.inactive_plan` | Not in this band plan | No selected dial for this mode. |
| `feed.inactive_span` | Outside usable span | The full receiver passband does not fit. |
| `feed.inactive_js8` | JS8 decoder unavailable · Install js8 and tdigi-js8-text | Optional helpers missing or incompatible. |
| `feed.inactive_disabled` | Disabled in Working Frequencies | Saved dial disabled. |
| `feed.inactive_hidden` | Hidden in settings | Hidden mode pane. |
| `feed.inactive_receiver` | Receiver starting, Receiver stopping, Receiver stopped, Decoding paused, Waiting for signal capture, Decoder unavailable | Receiver and decoder state. |


## Desktop call history

| Key | Placeholder | Context |
| --- | --- | --- |
| `desktop.title` | TDIGI | Window title. Total Digital remains the brand tooltip. |
| `desktop.receiver` | Receiver settings | Source button tooltip. |
| `desktop.dial` | Edit listening frequency | Opens the frequency field in the audio controls. |
| `desktop.inspector` | Call history | Toolbar toggle and inspector label. |
| `desktop.activity` | Activity | Mode and filter navigation. |
| `desktop.all` | All | Show all visible modes. |
| `desktop.filter` | Show · All messages · CQ only · My call | Filter label and options. |
| `desktop.mine_empty` | No messages for my call. | No matching messages in the current mode. |
| `desktop.columns` | Decode columns | Shortcut to Advanced. |
| `desktop.panes` | Panes · Visible modes · Decoder settings… | View switches and shortcut to saved decoder settings. |
| `desktop.zoom` | Zoom out · Zoom in · Reset zoom | Controls next to Full IQ span. |
| `desktop.span` | {width} kHz | Current visible bandwidth. |
| `desktop.cursor` | {frequency} Hz | Frequency under the pointer. |
| `desktop.age` | −{seconds} s | Relative sample time on the waterfall. |
| `desktop.log_headers` | UTC · SGT · Mode · dB · DT · Hz · Message · Call · DXCC · Prefix · km · Bearing | Unified log. Hz is the offset from the slice dial. |
| `desktop.selection` | Selected signal | Inspector heading. |
| `desktop.selection_empty` | Select a message to see station details. | Inspector without a visible message. |
| `desktop.signal_details` | Freq (Hz) · Grid · Distance · Bearing | Station details. Frequency here is absolute. |
| `desktop.history` | Heard in this session | Earlier messages for this sender, across modes. |
| `desktop.history_item` | {time} {mode} {signal} dB | Select a retained decode. A dash means the decoder supplied no SNR. |

## Completed QSO uploads

| Key | English |
| --- | --- |
| `qrz.upload_completed` | Upload completed QSOs to QRZ Logbook |
| `qrz.upload_help` | Queued uploads resume when enabled. Save your key separately. If the keychain is unavailable on Linux or macOS, TDIGI saves it in a private config file. |
| `qrz.key_placeholder` | QRZ API key · paid access may be required |
| `qrz.test_key` | Test key |
| `qrz.book_status` | {owner} · {count} QSOs |
| `qrz.file_key` | Key saved in private config file |
| `qrz.queued` | queued |
| `qrz.uploaded` | uploaded |
| `qrz.failed` | failed · {reason} |
| `qrz.history_unavailable` | QRZ history unavailable. |
| `qrz.upload` | Upload to QRZ |
| `qrz.station_required` | Set a station callsign and a valid band for QRZ. |
| `contact.open` | Log completed QSO… |
| `contact.title` | Log completed QSO |
| `contact.confirm` | Confirm you worked this station. Check the UTC times and transmit frequency before logging. |
| `contact.start` | Start (UTC) |
| `contact.end` | End (UTC) |
| `contact.frequency` | Transmit frequency (Hz) |
| `contact.dx_grid` | DX grid |
| `contact.sent` | Report sent |
| `contact.received` | Report received |
| `contact.log` | Log QSO |
| `contact.error` | Could not log contact. |

## Local QSO log

| Context | English placeholder |
| --- | --- |
| Activity | QSO log · Close · Log completed QSO… · Search contacts · Call, band, mode or comment · Search · Previous · Next |
| Results | No matching contacts. · No contacts yet. · Edit contact · Other ADIF fields · Save changes · Delete contact · Delete {call} on {date} at {time} UTC from the local log? |
| Entry | DX call · Mode · Station callsign · My grid · From settings · Operator · Comment · QSL sent · QSL received · Unknown · Yes · No · Requested · Queued · Ignore |
| Edit | Submode · Frequency (MHz) · Start date · Start time · End date · End time · Report sent · Report received · DX grid · Y, N, R, Q or I · Y, N, R or I |
| Edit help | Use UTC dates (YYYYMMDD) and times (HHMM or HHMMSS). For FT4 or JS8, set mode to MFSK and enter the submode. |
| Import | ADIF file · Check duplicates · Import ADIF · Check for duplicates before importing. Existing contacts stay unchanged. Imports and edits are local only. |
| Counts | {count} new (check only) · {count} added · 1 duplicate · {count} duplicates · {count} SWL |
| File selection | Could not read this file. Choose an accessible UTF-8 ADIF file. |
| Files | Save a copy to Downloads · Export ADIF · Back up database · ADIF uses ASCII. Back up the database to keep all text. · Saved {path} · Replaced non-ASCII text with ? in {count} fields. Use backup to retain all text. |
| Conflicts | This contact is already in the QSO log. · Contact changed or deleted. Refresh the QSO log. · QSO log unavailable. |
| Delivery | Saved locally. QRZ upload failed: {error} · Saved locally. WSJT-X announcement failed: {error} |
| Validation | Record {number}: {error} · Missing {field}. · Invalid {field}. · Invalid text in {field}. · Blank {field}. · Invalid {field}. Use a 2, 4, 6 or 8 character Maidenhead locator. · Check MODE and SUBMODE. FT4 and JS8 use MFSK. |
| UTC and band | Use a UTC date in YYYYMMDD format from 1930 onwards. · Use HHMM or HHMMSS in UTC. · End of contact precedes the start. · Invalid UTC end date. · Use a decimal frequency in MHz. · Band and frequency in MHz disagree. · Enter a valid ADIF band or frequency in MHz. · Frequency outside ADIF bands. Use MHz. |
| QSL | QSL sent must be Y, N, I, R or Q. · QSL received must be Y, N, I or R. · Verified is import-only. · Logged QSO: invalid QSL status |
| CLI | Manage the local QSO log shared with TDIGI desktop. · List contacts as JSON, newest additions first. Search any field. · Import ADIF, skipping duplicates and SWL reports. · Validate and count duplicates without saving. · Edit a contact using ADIF FIELD=value pairs. FIELD= clears an optional value. · Delete a local contact by ID and revision from list. · Export all contacts to a new ADIF file. · Save a complete SQLite snapshot to a new file. |
| CLI errors | Expected FIELD=value. · Repeated field. · Cannot edit {name}. · Choose a regular ADIF log file. · The ADIF file would exceed 64 MiB. · Use ASCII for an ADIF file or omit the destination to save the original text locally. |
