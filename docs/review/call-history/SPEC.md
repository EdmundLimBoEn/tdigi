# Call history · desktop specification check

Compared the [round-one inventory](http://edserve.tail125275.ts.net:8791/app-redesign/inventory.html), [option 2](http://edserve.tail125275.ts.net:8791/app-redesign2/pro-mac/) and the desktop at `489631e11` with the new workspace. The table follows the original order. The three frequency-row entries are different controls on each editable row.

All 181 original targets have a route. 148 stay in place and 33 move. No controls were dropped. The HTML comparison found all 249 existing IDs, 20 new IDs and no duplicates. For generated controls I checked the band loop, seven mode definitions, visibility and column builders, color rules and frequency editor. The form submit, confirmation and plot targets use their existing enclosing form, confirmation handler and event surface. The native replay suite covers representative paths. This is a reachability review, not a claim that every radio was connected or a transmitter was keyed.

## Features and differences from option 2

| Area | Outcome and reason |
| --- | --- |
| Identity | TDIGI keeps the liquid mark. Total Digital moved to the brand tooltip. Removed Contest, an old layout name, and the mockup gallery link. The application window stays in the receiver. |
| Transport | Source opens the Receiver tab. Start receive and Stop share one position according to session state. Frequency, band, Listen and audio remain in the toolbar. Clicking the large dial opens the listening frequency editor when available. |
| Presets | Replaced the mockup band menu with all ten original keys for one-click field retuning. File replay keeps its band lock. There is no extra sidebar from option 1 or focus workspace from option 3. |
| TX | Kept receive-only indication, transmission state, watchdog, arm and emergency stop beside the band row. This keeps Stop TX visible while the status text changes. Existing licence confirmation, one-shot flows, dialog stop and Ctrl+Alt+Shift+T where supported remain. The prototype’s simulated TX result is gone. |
| Spectrum | Full-width measured trace and rolling FFT history, slice labels and markers, relative power labels, elapsed ticks, cursor Hz and selection line. Moved the frequency numbers below the waterfall for direct wheel tuning. Floor, ceiling, bin size and scope status moved to IQ. Discrete color samples replace the decorative ramp. |
| Timing | Relative ticks use the full-band FFT stride and produced-frame count, skipping missing intervals. Suppressed for a changed FFT stride. The selected frequency line replaces the mockup’s fixed time bracket because the IPC frames lack absolute sample timestamps. The line requires the same session and matching receiver and RF epoch when supplied. |
| Gestures | Wheel and pinch zoom about the cursor. Only plain vertical wheel on a number steps Listen. Gaps zoom. Horizontal and Shift scroll pan. Empty plot drag pans after 4 px. Click tunes. The span and Full IQ span buttons restore the full source range. Plus and minus zoom about center. Live controls lock after replay ends. |
| Listen | Toggle, status, audio disclosure, AM, NFM, WFM, USB, LSB, CW, fine tuning, dial and filter handles, arrow keys, volume, AGC, squelch, edges, BFO and de-emphasis retain source and rate guards. Borrowed the inline audio controls from option 3 so a floating menu never covers a signal during adjustment. |
| Activity | All sorts by UTC slot, then absolute RF, then sequence. UTC and SGT include seconds and slot fractions. Dates and full frequency are available on hover. Hz is relative to each slice. One mode tab opens its original mode-specific table, metadata, profile, engine, WPM, counts, pause reasons and applicable Listen action. PSK31 stays available after replay. |
| Text and filtering | Kept continuous text assembly, JS8 SNR and partial frames, CW confidence, message warnings, award and own-call precedence. CQ filters message modes only. My call matches exact call tokens. Display defaults change to blue and neutral tones. Custom colors remain operator-controlled. |
| Panes | Replaced simultaneous panes and individual collapse buttons with mode tabs and a Panes menu. Each switch hides just the view without stopping reception. Keep one available. Decoder settings opens Advanced, where saved switches still require stopping first. PR #326 can move that section to its own tab. |
| Inspector | Click, Enter, Space or arrow keys select messages. The sidebar button hides the inspector. Sender, entity, absolute Hz, grid, distance and bearing come from the decode. A tilde indicates an estimate. History spans modes within the retained session, up to the existing 500 records. Selecting an earlier message restores its mode in All, clears filters and scrolls to it. No station grouping for unresolved hashes. |
| KiwiSDR | Inactive mode Listen, independent addresses, mode groups, per-slice dial, connection, retry, error and miniature waterfall remain. |
| Status | Heartbeat, phase, count, station, receiver status, error, UTC and SGT clocks remain. Legend shares the footer at normal widths. IQ expands to center, rate, gain, configuration, captured IQ, loss, overflows, gaps, slots, drops, clipping, CW and timing. |
| Settings | Button or Ctrl/Command + comma, tabs with arrow navigation, edit state, Stop TX, errors, Escape, cancel, reload and apply. General retains synchronization and observation time. Receiver retains USB dial preview and all driver-specific fields. Frequencies retains working-mode rows. |
| Reporting | Keeps PSK Reporter consent, eligibility, queue, sent, datagram, dropped, deduplicated and expired counts, last send and error. WSJT-X retains destination, clients and delivery status. QRZ retains sync status and time. |
| Recording | Pending #328, outside the 181 controls on main. Reserve Record, elapsed time and dropped count in the receive transport, errors below it, and raw IQ in General. The mockup’s simulated timer and success messages are omitted because this base cannot save a session. |
| Other open work | #327 retains the Listen transport and audio path. #330 fits the band keys and JS8Call and RTTY tabs. #329 fits Receiver → USB audio → Radio preset. #331 can supply resolved sender metadata to the inspector. None of those backend changes are duplicated here. |

## Replay comparison

The mockup and desktop use the same one-minute, 24 kS/s synthetic IQ fixture centered on 14.078 MHz. The recording combines WSJT-X FT8 and FT4 channel symbols with the JS8 smoke waveform. The Linux Tauri release build read the CF32 recording via a versioned file profile with grid OJ11, then finished with 72 FT4, 58 FT8 and one JS8Call decode. These are test signals. No radio or transmitter was required.

In both desktop captures, selecting the fourth row with the mouse locates P44W at 14.081635 MHz. The app computes grid FK52, 18,225 km and 331°. The finished receiver shows the full 24 kHz, including unoccupied spectrum. The mockup crops to 10 kHz, shows simulated reception and uses a different trace instant. The desktop displays SGT as well as UTC and keeps the full band row. Close the inspector for more log width. The Linux captures use the system font fallbacks for the macOS stacks.

| Option 2 | Desktop |
| --- | --- |
| [![Mockup at 1440 × 900](mockup-1440.png)](mockup-1440.png) | [![Desktop at 1440 × 900](desktop-1440.png)](desktop-1440.png) |
| [![Mockup at 1280 × 800](mockup-1280.png)](mockup-1280.png) | [![Desktop at 1280 × 800](desktop-1280.png)](desktop-1280.png) |

## Original controls

| No. | Original target | Label | Status and route |
| ---: | --- | --- | --- |
| 1 | `ic705-text` | Standard message | Kept · IC-705 → Send message dialog |
| 2 | `ic705-cancel` | Cancel | Kept · IC-705 → Send message dialog |
| 3 | `ic705-message · submit` | Send once | Kept · IC-705 → Send message dialog |
| 4 | `tx-arm` | Arm TX | Moved · band row, beside watchdog for immediate access |
| 5 | `tx-send` | Send message | Moved · band row, beside watchdog for immediate access |
| 6 | `tx-stop` | Stop TX | Moved · band row, beside watchdog for immediate access |
| 7 | `settings` | Settings | Kept · toolbar → Settings |
| 8 | `tci-message` | TCI message | Kept · TCI transmission strip |
| 9 | `tci-send` | Send once | Kept · TCI transmission strip |
| 10 | `start` | Start receive | Moved · shared toolbar transport, according to receiver phase |
| 11 | `stop` | Stop | Moved · shared toolbar transport, according to receiver phase |
| 12 | `filter` | Show | Moved · above log to filter all visible rows |
| 13 | `openhpsdr-message` | OpenHPSDR message | Kept · OpenHPSDR transmission strip |
| 14 | `openhpsdr-submit` | Send once | Kept · OpenHPSDR transmission strip |
| 15 | `trace` | RF spectrum trace | Kept · full-width plot and active Listen overlay |
| 16 | `waterfall` | RF waterfall | Kept · full-width plot and active Listen overlay |
| 17 | `listen-marker` | Listening frequency | Kept · full-width plot and active Listen overlay |
| 18 | `listen-low-handle` | Filter low edge | Kept · full-width plot and active Listen overlay |
| 19 | `listen-high-handle` | Filter high edge | Kept · full-width plot and active Listen overlay |
| 20 | `scope-full` | Full IQ span | Moved · zoom controls below waterfall to preserve plot area |
| 21 | `listen-toggle` | Listen | Moved · toolbar beside receive transport |
| 22 | `listen-settings` | Audio ▾ | Moved · toolbar beside receive transport |
| 23 | `listen-mode` | Mode | Kept · audio disclosure, subject to demodulator |
| 24 | `listen-frequency` | Freq (MHz) | Kept · audio disclosure, subject to demodulator |
| 25 | `listen-down` | Decrease frequency | Kept · audio disclosure, subject to demodulator |
| 26 | `listen-up` | Increase frequency | Kept · audio disclosure, subject to demodulator |
| 27 | `listen-fine` | Fine step | Kept · audio disclosure, subject to demodulator |
| 28 | `listen-volume` | Volume | Kept · audio disclosure, subject to demodulator |
| 29 | `listen-agc` | AGC | Kept · audio disclosure, subject to demodulator |
| 30 | `listen-squelch` | Squelch (dBFS) | Kept · audio disclosure, subject to demodulator |
| 31 | `listen-low` | Filter low (Hz) | Kept · audio disclosure, subject to demodulator |
| 32 | `listen-high` | Filter high (Hz) | Kept · audio disclosure, subject to demodulator |
| 33 | `listen-bfo` | BFO (Hz) | Kept · audio disclosure, subject to demodulator |
| 34 | `listen-deemphasis` | De-emphasis (µs) | Kept · audio disclosure, subject to demodulator |
| 35 | `receiver-detail` | IQ | Kept · status bar → IQ |
| 36 | `tx-stop-dialog` | Stop TX | Kept · Settings header and tab strip |
| 37 | `dismiss` | Close settings | Kept · Settings header and tab strip |
| 38 | `tab-general` | General | Kept · Settings header and tab strip |
| 39 | `tab-receiver` | Receiver | Kept · Settings header and tab strip |
| 40 | `tab-audio` | Audio | Kept · Settings header and tab strip |
| 41 | `tab-frequencies` | Frequencies | Kept · Settings header and tab strip |
| 42 | `tab-reporting` | Reporting | Kept · Settings header and tab strip |
| 43 | `tab-colors` | Colors | Kept · Settings header and tab strip |
| 44 | `tab-advanced` | Advanced | Kept · Settings header and tab strip |
| 45 | `source-picker` | Source | Kept · Settings → Receiver → Source |
| 46 | `kind` | Source type | Kept · Settings → Receiver → Source |
| 47 | `config` | Receive YAML path | Kept · Settings → Receiver → File |
| 48 | `endpoint` | rtl_tcp endpoint | Kept · Settings → Receiver → rtl_tcp |
| 49 | `profile` | Receiver profile | Kept · Settings → Receiver → rtl_tcp |
| 50 | `converter` | Converter offset (Hz) | Kept · Settings → Receiver → rtl_tcp |
| 51 | `websdr-url` | Receiver address | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 52 | `websdr-password` | Password (optional, HTTPS or WSS only) | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 53 | `websdr-add-slice` | Add slice | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 54 | `websdr-url-2` | Slice 2 receiver address | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 55 | `websdr-mode-2` | Slice 2 mode | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 56 | `websdr-url-3` | Slice 3 receiver address | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 57 | `websdr-mode-3` | Slice 3 mode | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 58 | `websdr-shared` | Allow multiple slots on the same receiver | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 59 | `websdr-opt-in` | Connect to these receivers and share my station callsign if set | Kept · Settings → Receiver → KiwiSDR / Web-888 |
| 60 | `usb-device` | Audio input | Kept · Settings → Receiver → USB audio and radio preset |
| 61 | `usb-scan` | Refresh inputs | Kept · Settings → Receiver → USB audio and radio preset |
| 62 | `usb-channel` | Input channels | Kept · Settings → Receiver → USB audio and radio preset |
| 63 | `usb-swap` | Swap I and Q | Kept · Settings → Receiver → USB audio and radio preset |
| 64 | `usb-rate` | Sample rate (Hz) | Kept · Settings → Receiver → USB audio and radio preset |
| 65 | `usb-center` | Radio dial (Hz) | Kept · Settings → Receiver → USB audio and radio preset |
| 66 | `usb-radio` | Radio preset | Kept · Settings → Receiver → USB audio and radio preset |
| 67 | `native-port` | CAT serial port | Kept · Settings → Receiver → USB audio and radio preset |
| 68 | `native-baud` | Baud rate | Kept · Settings → Receiver → USB audio and radio preset |
| 69 | `native-address` | CI-V address | Kept · Settings → Receiver → USB audio and radio preset |
| 70 | `usb-cat-kind` | Follow dial and mode | Kept · Settings → Receiver → USB audio and radio preset |
| 71 | `usb-cat` | CAT address (IP:port) | Kept · Settings → Receiver → USB audio and radio preset |
| 72 | `ic7760-port` | Serial port | Kept · Settings → Receiver → IC-7760 |
| 73 | `ic7760-virtual-port` | Virtual port | Kept · Settings → Receiver → IC-7760 |
| 74 | `ic7760-address` | CI-V address | Kept · Settings → Receiver → IC-7760 |
| 75 | `ic7760-baud` | Baud rate | Kept · Settings → Receiver → IC-7760 |
| 76 | `ic7760-keying` | Push-to-talk method | Kept · Settings → Receiver → IC-7760 |
| 77 | `ic7760-audio` | Audio input | Kept · Settings → Receiver → IC-7760 |
| 78 | `ic7760-audio-scan` | Refresh inputs | Kept · Settings → Receiver → IC-7760 |
| 79 | `ic7760-channel` | Input channel | Kept · Settings → Receiver → IC-7760 |
| 80 | `ic7760-receiver` | Receiver | Kept · Settings → Receiver → IC-7760 |
| 81 | `scan` | Scan for devices | Kept · Settings → Receiver → SoapySDR |
| 82 | `device` | Device | Kept · Settings → Receiver → SoapySDR |
| 83 | `channel` | RX channel (from 0) | Kept · Settings → Receiver → SoapySDR |
| 84 | `driver-rate` | Sample rate (S/s) | Kept · Settings → Receiver → driver configuration |
| 85 | `driver-center` | Center frequency (Hz) | Kept · Settings → Receiver → driver configuration |
| 86 | `driver-settings` | Driver settings (JSON) | Kept · Settings → Receiver → driver configuration |
| 87 | `select-source` | Select source | Kept · Settings → Receiver → Source |
| 88 | `tci-frequency` | VFO A (Hz) | Kept · Settings → Receiver → TCI radio |
| 89 | `tci-modulation` | Radio mode | Kept · Settings → Receiver → TCI radio |
| 90 | `tci-apply` | Apply to radio | Kept · Settings → Receiver → TCI radio |
| 91 | `tci-read` | Read radio | Kept · Settings → Receiver → TCI radio |
| 92 | `center-input` | RF center (Hz) | Kept · Settings → Receiver → selected source |
| 93 | `offset-input` | Slice offset (Hz) | Kept · Settings → Receiver → selected source |
| 94 | `rate-input` | Sample rate (S/s) | Kept · Settings → Receiver → selected source |
| 95 | `gain-mode` | Gain mode | Kept · Settings → Receiver → selected source |
| 96 | `gain-input` | Manual gain (dB) | Kept · Settings → Receiver → selected source |
| 97 | `fallback` | Custom jt9 fallback path (optional) | Kept · Settings → Receiver → selected source |
| 98 | `apply` | Apply settings | Kept · Settings → Receiver → selected source |
| 99 | `my-call` | My Call: | Kept · Settings → General |
| 100 | `my-grid` | My Grid: | Kept · Settings → General |
| 101 | `iaru-region` | IARU Region: | Kept · Settings → General |
| 102 | `station-antenna` | Antenna Description | Kept · Settings → General |
| 103 | `adif-file` | ADIF log | Kept · Settings → General |
| 104 | `adif-import` | Import log | Kept · Settings → General |
| 105 | `country-dat` | Country prefixes (DAT) | Kept · Settings → General |
| 106 | `country-csv` | Country list (CSV) | Kept · Settings → General |
| 107 | `country-import` | Import countries | Kept · Settings → General |
| 108 | `audio-output` | Output: | Kept · Settings → Audio |
| 109 | `ic705-output` | Transmit audio output | Kept · Settings → Audio |
| 110 | `ic705-enable` | Enable IC-705 CAT PTT | Kept · Settings → Audio |
| 111 | `frequency-band` | Band | Kept · Settings → Frequencies |
| 112 | `frequency-add` | Add | Kept · Settings → Frequencies |
| 113 | `frequency-reset` | Reset | Kept · Settings → Frequencies |
| 114 | `reporting-enabled` | Enable PSK Reporter Spotting | Kept · Settings → Reporting |
| 115 | `reporting-disable` | Disable spotting | Kept · Settings → Reporting |
| 116 | `wsjtx-enabled` | Send WSJT-X UDP messages | Kept · Settings → Reporting |
| 117 | `wsjtx-host` | Server address | Kept · Settings → Reporting |
| 118 | `wsjtx-port` | Port | Kept · Settings → Reporting |
| 119 | `wsjtx-client-id` | Client ID | Kept · Settings → Reporting |
| 120 | `wsjtx-ttl` | Multicast TTL | Kept · Settings → Reporting |
| 121 | `qrz-key` | Logbook API key | Kept · Settings → Reporting |
| 122 | `qrz-save` | Save key | Kept · Settings → Reporting |
| 123 | `qrz-delete` | Delete key | Kept · Settings → Reporting |
| 124 | `qrz-sync` | Sync logbook | Kept · Settings → Reporting |
| 125 | `decode-depth` | Decode depth | Kept · Settings → Advanced |
| 126 | `settings-reload` | Reload settings | Kept · settings form actions |
| 127 | `preferences-apply` | Apply settings | Kept · settings form actions |
| 128 | `bands · 160` | 160 m | Moved · band row for direct selection without a menu |
| 129 | `bands · 80` | 80 m | Moved · band row for direct selection without a menu |
| 130 | `bands · 60` | 60 m | Moved · band row for direct selection without a menu |
| 131 | `bands · 40` | 40 m | Moved · band row for direct selection without a menu |
| 132 | `bands · 30` | 30 m | Moved · band row for direct selection without a menu |
| 133 | `bands · 20` | 20 m | Moved · band row for direct selection without a menu |
| 134 | `bands · 17` | 17 m | Moved · band row for direct selection without a menu |
| 135 | `bands · 15` | 15 m | Moved · band row for direct selection without a menu |
| 136 | `bands · 12` | 12 m | Moved · band row for direct selection without a menu |
| 137 | `bands · 10` | 10 m | Moved · band row for direct selection without a menu |
| 138 | `mode-visible-0` | FT8 decoder | Kept · Advanced → Decoder modes → FT8 |
| 139 | `tune-mode · FT8` | Listen on FT8 | Moved · FT8 tab → Listen on available KiwiSDR slice |
| 140 | `rows · FT8` | FT8 activity | Moved · FT8 tab for more reading room, also shown in All |
| 141 | `mode-visible-1` | FT4 decoder | Kept · Advanced → Decoder modes → FT4 |
| 142 | `tune-mode · FT4` | Listen on FT4 | Moved · FT4 tab → Listen on available KiwiSDR slice |
| 143 | `rows · FT4` | FT4 activity | Moved · FT4 tab for more reading room, also shown in All |
| 144 | `mode-visible-2` | JS8Call decoder | Kept · Advanced → Decoder modes → JS8Call |
| 145 | `tune-mode · JS8Call` | Listen on JS8Call | Moved · JS8Call tab → Listen on available KiwiSDR slice |
| 146 | `rows · JS8Call` | JS8Call activity | Moved · JS8Call tab for more reading room, also shown in All |
| 147 | `mode-visible-3` | Olivia decoder | Kept · Advanced → Decoder modes → Olivia |
| 148 | `tune-mode · Olivia` | Listen on Olivia | Moved · Olivia tab → Listen on available KiwiSDR slice |
| 149 | `rows · Olivia` | Olivia activity | Moved · Olivia tab for more reading room, also shown in All |
| 150 | `mode-visible-4` | RTTY decoder | Kept · Advanced → Decoder modes → RTTY |
| 151 | `tune-mode · RTTY` | Listen on RTTY | Moved · RTTY tab → Listen on available KiwiSDR slice |
| 152 | `rows · RTTY` | RTTY activity | Moved · RTTY tab for more reading room, also shown in All |
| 153 | `mode-visible-5` | CW decoder | Kept · Advanced → Decoder modes → CW |
| 154 | `tune-mode · CW` | Listen on CW | Moved · CW tab → Listen on available KiwiSDR slice |
| 155 | `rows · CW` | CW activity | Moved · CW tab for more reading room, also shown in All |
| 156 | `mode-visible-6` | PSK31 decoder | Kept · Advanced → Decoder modes → PSK31 |
| 157 | `tune-mode · PSK31` | Listen on PSK31 | Moved · PSK31 tab → Listen on available KiwiSDR slice |
| 158 | `rows · PSK31` | PSK31 activity | Moved · PSK31 tab for more reading room, also shown in All |
| 159 | `column-call` | Call | Kept · Advanced → Decode columns, shortcut above log |
| 160 | `column-entity` | DXCC country | Kept · Advanced → Decode columns, shortcut above log |
| 161 | `column-prefix` | DXCC prefix | Kept · Advanced → Decode columns, shortcut above log |
| 162 | `column-distance` | Distance (km) | Kept · Advanced → Decode columns, shortcut above log |
| 163 | `column-bearing` | Bearing (°) | Kept · Advanced → Decode columns, shortcut above log |
| 164 | `rule-cq` | CQ in message · enabled | Kept · Settings → Colors |
| 165 | `fg-cq` | CQ in message · foreground | Kept · Settings → Colors |
| 166 | `bg-cq` | CQ in message · background | Kept · Settings → Colors |
| 167 | `rule-own_call` | My Call in message · enabled | Kept · Settings → Colors |
| 168 | `fg-own_call` | My Call in message · foreground | Kept · Settings → Colors |
| 169 | `bg-own_call` | My Call in message · background | Kept · Settings → Colors |
| 170 | `rule-new_grid` | New Grid · enabled | Kept · Settings → Colors |
| 171 | `fg-new_grid` | New Grid · foreground | Kept · Settings → Colors |
| 172 | `bg-new_grid` | New Grid · background | Kept · Settings → Colors |
| 173 | `rule-new_dxcc` | New DXCC · enabled | Kept · Settings → Colors |
| 174 | `fg-new_dxcc` | New DXCC · foreground | Kept · Settings → Colors |
| 175 | `bg-new_dxcc` | New DXCC · background | Kept · Settings → Colors |
| 176 | `frequency-row` | Frequency (MHz) | Kept · Settings → Frequencies |
| 177 | `frequency-row` | Enabled | Kept · Settings → Frequencies |
| 178 | `frequency-row` | Remove | Kept · Settings → Frequencies |
| 179 | `tx-arm · confirmation` | Amateur licence confirmation | Kept · Arm TX → licence confirmation |
| 180 | `listen-passband` | Listen passband | Kept · full-width plot and active Listen overlay |
| 181 | `scope-plot` | Click to tune, drag to pan, wheel to zoom | Kept · full-width plot and active Listen overlay |
