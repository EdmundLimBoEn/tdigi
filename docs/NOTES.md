# TDIGI / TDG mockups

Self-contained HTML drafts for Edmund's Total Digital app. Open `index.html` or any draft in a browser. All callsigns, SNRs, messages, hostnames, and API-key fields are placeholder data. Station call is K0EDL. Times are shown in SGT and UTC (SGT is UTC+8). Nothing in these files transmits, talks to the network, or stores a real secret.

Default waterfall is **one shared waterfall**. Settings can switch to a waterfall per mode, or (for an IC-7760) a wide 1.66 MHz waterfall plus a zoomed 14.030–14.126 MHz digital slice. The status bar shows the current input source (for example `SRC: IC-7760 · 1.92 MS/s`, or `SRC: RTL-SDR · 2.048 MS/s · SWL`).

Every draft has a **Settings** drawer (gear) and a **Logging** panel (Log button, or from Settings). Theme, waterfall mode, decode-engine toggles, and the SWL switch actually change the page. Nothing is persisted.

## Drafts

- **index.html** — Link list of all drafts.
- **tdigi-1-contest.html** — Dense contest view: band map and shared waterfall, 3×2 mode panes, QSO strip, dupe/mult counters.
- **tdigi-2-monitor.html** — Monitoring view: taller spectrum/waterfall and a combined activity feed (SGT, UTC, mode, freq, SNR, call, grid, message) with filter chips.
- **tdigi-3-split.html** — Split view: waterfall on the left, tabbed mode panes on the right. The FT8 tab uses the WSJT-X Improved Band activity / RX frequency split.
- **tdigi-4-sdr-console.html** — Dark instrument style, large waterfall, decoder panels docked along the bottom (attachable/closable chrome, placeholder only).
- **tdigi-5-cards.html** — Minimalist cards per mode, more whitespace, lighter information density.
- **tdigi-6-daylight.html** — Light, high-contrast field/daytime theme based on the contest layout, with larger type. (Theme can also be switched on any draft in Settings.)
- **tdigi-7-remote-client.html** — Browser client for remote / Tailscale use. Header shows a **placeholder** host `tdigi-host.tailnet-name.ts.net:8443`, a Tailscale badge, latency, bandwidth, and viewer count. Role is viewer vs operator. Starts in **SWL (listen-only)** with TX locked. Layout also works at phone width.
- **tdigi-8-logging.html** — Dedicated logging view of the same panel that is a drawer on the other drafts.

Preview screenshots (1440×900): `preview-1.png` … `preview-8.png`. Phone-width remote client: `preview-7-phone.png` (390×844).

## SWL (listen-only)

A visible **SWL** toggle sits in the title bar, the status bar, and Settings. When it is on, the page shows **SWL MODE — RX ONLY, TX DISABLED** and states that no PTT or CAT-TX is ever sent. Tune, TX, and other transmit controls are greyed out. The log button becomes **Log heard station**. LoTW and QRZ *contact* uploads are disabled; local heard-station ADIF stays available, and eQSL / SWL cards stay optional. The remote client defaults to SWL on.

## Remote access

The browser client is meant to be reached over Tailscale (for example `tdigi-host.tailnet-name.ts.net:8443` — placeholder only). Settings include: enable web server, bind address, port, Tailscale only (recommended) vs LAN, a masked auth token field (not a real secret), read-only default, and TX lock. Remote viewers cannot transmit unless that lock is explicitly turned off.

## Logging

Available on every draft and as `tdigi-8-logging.html`:

- Local ADIF with export/import, and heard-station logging
- LoTW via TQSL (status, last upload, confirmation count — placeholders)
- QRZ Logbook (masked API key field, auto-upload toggle, status)
- Optional eQSL, including SWL / heard-station reports
- Contest logger hooks: N1MM Logger+ UDP broadcast, Cabrillo export, contest name, exchange, dupe check, multipliers

**Upload QTH** defaults to **Oregon, OR, CN85** for QRZ / LoTW / ADIF uploads. 7.188 and the 3905 net also use Oregon. Only the 7.190 HHH net uses New York, FN30, as a per-contact override (an example row is in the log table). Station call remains K0EDL.


## Round 3 — standalone SDRs

TDIGI can take IQ from a transceiver or from a standalone SDR. Settings now has an **Input source** section:

- Icom IC-7760 — USB 3.0 IQ, 1.92 MHz
- Xiegu G90 — IQ via stereo sound card (48 or 96 kHz)
- SDR via SoapySDR — device dropdown: RTL-SDR, Airspy, SDRplay, HackRF, Other SoapySDR device
- Network IQ (rtl_tcp) — host:port field, placeholder `sdr-host.tailnet-name.ts.net:1234`

Sample rate, center frequency, and gain fields appear for the SDR and network sources. **All device lists and rates are mockup / placeholder values**, not claimed per-device specs.

If you pick a SoapySDR or rtl_tcp source (receive-only), SWL mode turns on and the toggle locks, with the note *RX-only source: pair with a transceiver to transmit*. Switching back to a transceiver unlocks the toggle (SWL stays on until you turn it off). The remote client (draft 7) shows the host’s source as read-only; change it on the host.

Preview of an SDR source with Settings open and SWL locked: `preview-sdr-source.png`.

## Open questions

- Should “Allow remote TX” ever be offered, or is SWL the only remote role?
- Contest logger: is N1MM Logger+ UDP the primary hook, or should others (like DXLog / Writelog) be listed too?
