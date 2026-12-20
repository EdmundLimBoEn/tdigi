# WebSDR receive inputs

## Connecting and tuning

`KiwiIqSource` in `crates/tdigi-core` receives KiwiSDR and Web-888 IQ on one `SND` socket. It never follows HTTP upgrade redirects. A receiver password requires `https://` or `wss://` and lives only in memory. `badp=0` means authentication succeeded. A refusal, timeout or operator kick stops the socket. A single-socket session never reconnects.

The pipeline rate comes from `MSG audio_rate`. The measured rate in `MSG sample_rate` must cover TDIGI's usable RF span at that rate. For a 12 kHz receiver this means at least 10,800 samples per second to cover ±5,400 Hz. A lower input clock can produce a mirror of one signal on another dial after interpolation. TDIGI checks the rate when both fields arrive and on later updates. The resampler still limits the ratio to 0.5× through 2×. A receiver without a measured rate starts at the nominal rate.

Startup and frequency changes wait for a nonempty `SND` frame with a fresh sequence number and the new-frequency flag. TDIGI timestamps the first retained IQ frame before handing it to the decoder. A reset at the same frequency needs only the next fresh IQ frame.

Before sending a frequency change, TDIGI discards queued IQ and processes pending control messages. If the queue exceeds the read budget, the connection closes before the command goes out. The `SND` protocol carries no request ID, so a marker still in transit can arrive after the command.

Following [kiwiclient](https://github.com/jks-prv/kiwiclient/blob/master/kiwi/client.py), TDIGI subtracts the advertised `freq_offset` in kHz before tuning. Displayed frequencies remain RF frequencies. An invalid or changing offset stops reception.

Paste a browser URL or type a hostname, IPv4 address or bracketed IPv6 address. Bare addresses use port 8073. HTTP and WS default to 80, HTTPS and WSS to 443. Explicit ports and proxy paths are preserved. Browser queries and fragments are discarded. Camping and wideband paths are unsupported.

One regular IQ connection feeds several local decoders. At 12,000 S/s the 20 m center is 14.078500 MHz. The IQ span is 14.072500–14.084500 MHz. The requested filter cuts are ±5 kHz, with another 500 Hz reserved inside each edge. FT8 and FT4 use 3 kHz above their dials and the JS8 plan reserves 2 kHz. [JS8 requires optional helpers](../helpers/js8/README.md). Higher negotiated rates expand the default filter and trigger replanning. Select **Listen** to move to an inactive mode. RTTY, PSK31 and Olivia dials are receive starting points. Working Frequencies overrides take precedence.

For `kind: kiwi`, only the default pair `low_cut_hz: -5000` and `high_cut_hz: 5000` expands with the sample rate. TDIGI sends custom cuts unchanged to each receiver. It reserves 500 Hz at each edge of the overlap between the cuts and the rate-dependent filter. The selected mode must fit. Other digital modes join it when space allows. On 20 m, cuts of 0 to 4000 Hz fit FT8 alone at a +500 Hz offset, while 0 to 3500 Hz is too narrow.

CW and text presets keep zero offset when possible. TDIGI shifts the IQ center as needed to cover the CW search window (350–1100 Hz), RTTY tones (1415 and 1585 Hz), Olivia channel (1250–1750 Hz) or PSK31 carrier (1500 Hz) above the selected RF dial. Explicit plans keep their specified centers and offsets.

For automatic band presets with the default IQ cuts, the desktop and `tdigi m1 live` use each receiver's negotiated rate to choose the center and the modes that fit. A reconnect recalculates only that receiver. The requested plan must pass validation and have an enabled primary slice before connecting. Working Frequencies and mode exclusions still apply. Existing slices take priority over new companions. When a wider passband adds no active dial, the receiver stays at the confirmed center. When a wider receiver adds FT8 or FT4 to a JS8-only plan, TDIGI skips those additional modes if it cannot find an executable `jt9`. A plan that already required `jt9` still needs it. If the center changes, decoding waits for confirmation. The desktop shows the live slices and offsets. The CLI prints adjusted offsets for a single receiver. Explicit plans and fixed custom cuts keep the original center and offsets, which must still fit the connected rate. The saved profile stays unchanged.

For a manual 85-second check on an authorized receiver, run `cargo run --release -p tdigi-core --example kiwi-live -- HOST:8073 /path/to/jt9`. Automated tests use loopback receivers.

OpenWebRX remains deferred. Its socket carries demodulated audio and needs a path outside `UsbSlice`. OpenWebRX+ `mod=iq` is also deferred.

The protocol references below describe the upstream implementations. Do not copy GPL or AGPL sources.

Citations are `commit:path:lines` on the default branch of each repo unless noted.

| Repo | Commit | Role |
| --- | --- | --- |
| [jks-prv/Beagle_SDR_GPS](https://github.com/jks-prv/Beagle_SDR_GPS) | `efb38e2b25137029cb37a96a94e03366f8d2871e` | Kiwi server + browser |
| [jks-prv/kiwiclient](https://github.com/jks-prv/kiwiclient) | `cd2cf8c86241ace0ee7d2d4f42fe8d0cf2d3dab3` | Python client (`kiwi/client.py`) |
| [RaspSDR/server](https://github.com/RaspSDR/server) | `6445a00742e35935a4b2e43453b5a1e3afc7699e` | Web-888 server (Kiwi fork) |
| [jketterl/openwebrx](https://github.com/jketterl/openwebrx) | `640c5b0b3e19b10d823a7ee703f2a683ec848eac` (`develop`) | OpenWebRX |
| [luarvique/openwebrx](https://github.com/luarvique/openwebrx) | `9bfc9212f51c2f6088052a2f114c8e34da4dc908` | OpenWebRX+ |

## KiwiSDR

### URL

WebSocket, port usually 8073. Parser in `rx/rx_server.cpp:296-341`:

| Path | Who |
| --- | --- |
| `/<msec>/SND` or `/<msec>/W/F` | kiwiclient (`kiwi/client.py:163`). Optional `/wb/<msec>/SND` and `?camp`. |
| `/ws/kiwi/<msec>/SND` and `/ws/kiwi/<msec>/W/F` | Browser (`web/kiwi/kiwi_util.js:2342-2344`). `wss://` when the page is https. |
| `/ws/no_wf/<msec>/SND` | Same builder when `no_wf` is set. |
| `/kiwi/<msec>/SND` or `/wb/<msec>/SND` | Older `<type>/<msec>/<stream>` form, still parsed (`rx_server.cpp:306-330`). |

Stream names are exactly `SND` and `W/F` (`rx/rx_server.cpp:74-75`). There is no `W2F` symbol in this tree. The timestamp must be unique per connection (browser uses `Date.now()`).

### Handshake

Text frames. Until auth, the server accepts only `SET auth`, `SET options`, and `SET keepalive` (`rx/rx_cmd.cpp:267-275`).

- No password: `SET auth t=kiwi p=` (`kiwi/client.py:203`, empty password keeps `t=kiwi`).
- User password: `SET auth t=prot p=<password>` (same line; `#` is ignored so `ipl=` can be parsed, `rx/rx_cmd.cpp:351-354`).
- Optional time-limit password: `SET auth t=kiwi p=# ipl=<tlimit>` (`kiwi/client.py:195-201`).
- Then `SET ident_user=<callsign>` (browser percent-encodes, `web/openwebrx/openwebrx.js:13634`). The server truncates to `ident_len`, which is at least 16 (`kiwi.h:138`, `rx/rx_cmd.cpp:1880-1884`). A callsign fits. Missing/unprintable idents are stored as the remote IP or `(bad identity)`.

The sound task starts with compression on (`rx/rx_sound.cpp:235`) and will drop the connection as a hang if four keepalives arrive before `CMD_ALL` (`rx/rx_sound.cpp:382-383`, `rx/rx_sound_cmd.h:35-40`). `CMD_ALL` is freq + mode + passband + AGC + `AR OK`. One tune line sets the first three.

After `MSG audio_rate=<int>` the client must answer `SET AR OK in=<that> out=<nonzero>` (`kiwi/client.py:503-504` uses `out=44100`; the browser sends the WebAudio rate, `web/openwebrx/audio.js:457`). `out=0` does not set the bit (`rx/rx_sound_cmd.cpp:643-647`).

Required tune, once `MSG sample_rate` arrives (`kiwi/client.py:505-514`):

```
SET mod=iq low_cut=-5000 high_cut=5000 freq=14074.000
SET agc=1 hang=0 thresh=-100 slope=6 decay=1000 manGain=50
SET squelch=0 param=0
SET compression=0
SET keepalive
```

`freq` is kHz, three decimals (`kiwi/client.py:335`). `SET mod=` is parsed as `mod`, `low_cut`, `high_cut`, `freq`, optional `param` (`rx/rx_sound_cmd.cpp:170-171`). IQ passband default in the Python client is ±5000 Hz (`kiwi/client.py:285`). USB default there is 300..2700 (`:279`). Current squelch form is `param=` (`rx/rx_sound_cmd.cpp:453-454`); `max=` still parses the on/off integer and is ignored for the tail. `SET compression=0` is mandatory before any non-IQ audio. IQ/stereo/wideband never set the compressed flag (`rx/rx_sound.cpp:1313-1314`). `SET little-endian` (`rx/rx_sound_cmd.cpp:389`) switches samples off the default big-endian. Send `SET keepalive` at least every 60 s after auth, 20 s before (`kiwi.h:130-131`). The browser uses 5 s (`web/openwebrx/openwebrx.js:541`). kiwiclient sends it on each new UTC second while SND/W/F bytes arrive (`kiwi/client.py:559-570`).

### Framing

Each WebSocket binary payload starts with a 3-byte tag: `MSG`, `SND`, or `W/F` (`kiwi/client.py:214-216`).

`MSG` text starts at byte 4 (skip the byte after the tag, `kiwi/client.py:552`). Space-separated `key=value`. Important keys:

| Key | Meaning |
| --- | --- |
| `audio_rate` | Integer `snd_rate` to echo in `SET AR OK`. |
| `sample_rate` | Measured Hz, e.g. 12001.188. Use this for the sample clock. |
| `too_busy` | No free channel (`rx/rx_server.cpp:526`). Value is `rx_chans`. |
| `ip_limit` / `kiwi_kick` | The receiver's listening limit or an operator action ended the session. TDIGI omits the client address and operator message from diagnostics. |
| `exclusive_use` / `wb_only` / `password_timeout` | Standalone refusal messages for a reserved receiver, a wideband-only receiver or an expired login. |
| `redirect` | Admin overflow URL (`rx/rx_server.cpp:626-629`). Do not follow in a loop. |
| `down` | Often `reason_disabled=... down=<n>` when the receiver is disabled (`rx/rx_server.cpp:411`). kiwiclient treats any `down` as fatal (`kiwi/client.py:495-496`). |
| `badp` | 0 authentication succeeded; 1 bad password or only passworded channels left; 2 still learning local IP; 3 admin IP denied; 4 no admin password; 5 duplicate IP; 6 database update; 7 admin already open (`kiwi/client.py:480-494`). |
| `camp` / `audio_camp` / `camp_disconnect` | Camping, not a second tuner. |
| `audio_adpcm_state` | `index,prev` to preset the IMA decoder when camping a compressed stream. |

`SND` header (`rx/rx_sound.h:43-71`), little-endian multi-byte fields except the S-meter:

| Offset | Field |
| --- | --- |
| 0..2 | `SND` |
| 3 | flags (one byte) |
| 4..7 | `seq` u32 LE |
| 8..9 | S-meter u16 BE. dBm = value/10 − 127 (`rx/rx_sound.cpp:1304-1309`, `kiwi/client.py:595-598`). |
| 10..19 | IQ only: `last_gps_solution` u8, `dummy` u8, `gpssec` u32 LE, `gpsnsec` u32 LE. |
| 10 or 20 | samples |

Flags (`web/openwebrx/audio.js:37-44`, set in `rx/rx_sound.cpp:1311-1329`): `0x01` LPF changed, `0x02` ADC overflow, `0x04` new freq, `0x08` IQ/stereo, `0x10` IMA ADPCM, `0x20` restart, `0x40` squelch, `0x80` little-endian samples. Bits above `0xFF` arrive as `MSG audio_flags2`, not in this byte.

Samples are interleaved int16. Default is big-endian (`rx/rx_sound.cpp:1167-1176` and `:1213-1218`). After `SET little-endian`, ARM native LE. IQ is I then Q and is never compressed. Scale by 32768 into `Complex32`. Mono audio is one int16 per sample. With `0x10`, IMA ADPCM: one byte holds two 4-bit codes, low nibble first (`kiwi/client.py:87-94`), 4:1 vs int16 (`rx/rx_sound.cpp:1202-1205`). Do not use that path for decoders.

GPS fields are zeroed for external sockets when the admin hides timestamps (`rx/rx_sound.cpp:1357-1364`).

Waterfall is a second socket. After `W/F` plus one skipped byte, three u32 LE (`x_bin`, `flags<<16|zoom`, `seq`) then bins (`web/openwebrx/openwebrx.js:5125-5132`). Not required to decode.

### Rates and one channel

`snd_rate` is the integer in `MSG audio_rate` (`rx/rx_sound.cpp:164`).

| Firmware | `snd_rate` | Actual ADC/decimation (`kiwi.config:177-211`) |
| --- | --- | --- |
| RX4 / RX8 / RX14 (the public default is RX4) | 12000 | 66.6666 MHz / 5555 ≈ 12001.188 Hz |
| RX3, or `USE_24K_WIDE` | 20250 or 24000 | ≈ 20251.094 Hz, or ≈ 23998.056 Hz |
| Wideband URL `/wb/...` | 12000 complex, then × rx2 decim | 72–300 kHz IQ (`kiwi.config:108`, `main.cpp:412-425`) |

`validate_rate` accepts 12000, 20250, and 24000 (multiples of 50). It does not accept 12001.188. Resample to the integer `audio_rate`, and keep `sample_rate` as the clock. Wideband is a different product (one 72k+ IQ channel on RX0). v1 should not request `/wb/`.

TDIGI uses the measured clock to choose each output sample time. Direct, aligned samples pass through unchanged. Fractional clocks and downsampling use a windowed sinc filter so a strong signal is less likely to appear at a second dial. This needs up to 96 later input samples (8 ms at 12 kHz). At a stream boundary it uses the nearest captured pair where a full window is unavailable. Packet splits alone do not create a new boundary. An IQ gap starts a separate filter history, and a retune discards the old tail.

The clock correction cannot recover signals outside the received bandwidth. Near the edge of that bandwidth the filter can attenuate signals. The clock and dial trials used a local simulated server.

One `SND` socket is one RX channel and one passband (`rx/rx_server.cpp:537-548`). Camping (`?camp`, then `SET MON_CAMP=<n>` after `MSG monitor`, `kiwi/client.py:515-520`) copies someone else's audio. `N_CAMP` is 4 (`config.h:52`). Do not camp.

The owner sets the inactivity timeout (`inactivity_timeout_mins`, default 0 = off). The server sends `MSG inactivity_timeout=<minutes>`. The daily limit uses `MSG ip_limit=<minutes>,<address>`. Repeated attempts after that limit can get the client blocked by [KiwiSDR](https://github.com/jks-prv/Beagle_SDR_GPS/blob/efb38e2b25137029cb37a96a94e03366f8d2871e/rx/rx_cmd.cpp#L505-L539) and [Web-888](https://github.com/RaspSDR/server/blob/6445a00742e35935a4b2e43453b5a1e3afc7699e/rx/rx_cmd.cpp#L417-L453).

## Web-888

[RaspSDR/server](https://github.com/RaspSDR/server) is a Kiwi fork ("Clone from kiwisdr"). The same `SND` / `W/F` paths and `SET auth t=kiwi` are what third-party clients use. Product copy claims Kiwi protocol compatibility and 13 RX plus 13 waterfall ([rx-888.com/web](https://www.rx-888.com/web/)). In this firmware, `rx_chans` is the low nibble of the FPGA signature, not a constant (`main.cpp:249-250`).

Audio is not the ADC rate. HF ADC is 122.88 MHz (`init/clk.h:29`). Declared rate is `snd_rate = 12000 * (1 + config)` with config clamped to 0..3, so 12, 24, 36, or 48 kHz (`main.cpp:236-256`). HF 122.88 MHz / (12000 × 256) is an integer, so a config of 0 really is 12 kHz. VHF uses a selected airband clock; this commit panics if that clock is not divisible by `snd_rate * 256` (`main.cpp:257-264`). Older firmware ran airband at 12300 Hz while advertising 12000 ([RaspSDR/server#95](https://github.com/RaspSDR/server/issues/95)). Trust `MSG sample_rate`, and do not assume every Web-888 is 12 kHz.

## OpenWebRX and OpenWebRX+

URL is `ws(s)://<page-origin>/ws/` (`htdocs/openwebrx.js:1055-1068` on jketterl `640c5b0`).

Text handshake, exact prefix (`owrx/connection.py:494-512`):

```
SERVER DE CLIENT client=openwebrx.js type=receiver
```

Server answers `CLIENT DE SERVER server=openwebrx version=<ver>`, then JSON. Next the client sends (`htdocs/openwebrx.js:984-990`):

```
{"type":"connectionproperties","params":{"output_rate":<8000..12000>,"hd_output_rate":<36000..48000>}}
```

Those ranges are what `AudioEngine.findRate` accepts (`htdocs/lib/AudioEngine.js:229-239`). DSP defaults if unset are `output_rate=12000` and `hd_output_rate=48000` (`owrx/dsp.py:458-459`).

Tune with (`htdocs/lib/Demodulator.js:309-334`):

```
{"type":"dspcontrol","action":"start"}
{"type":"dspcontrol","params":{"mod":"usb","low_cut":0,"high_cut":3000,"offset_freq":<Hz from RF center>,"squelch_level":-150}}
```

`mod`, `low_cut`, `high_cut`, `offset_freq`, `squelch_level`, plus secondary and digital keys, are the validated properties (`owrx/dsp.py:422-433`). `offset_freq` is Hz relative to the SDR center, not a Kiwi absolute kHz. FT8/FT4 are USB with bandpass 0..3000 Hz (`owrx/modes.py:83-87`, `:143-144`). Upstream USB itself is 300..3000 (`:124`); CW is 700..900. OpenWebRX+ narrows USB to 150..2750 (`owrx/modes.py:142` at `9bfc921`).

Binary frames are one type byte plus payload (`htdocs/openwebrx.js:906-947`):

| Byte | Payload |
| --- | --- |
| `0x01` | Waterfall FFT. Float32, or IMA ADPCM with a 10-sample pad. |
| `0x02` | Demodulated audio. |
| `0x03` | Secondary FFT (same coding as `0x01`). |
| `0x04` | HD demodulated audio (WFM and similar), not IQ. |

Default compression is ADPCM (`owrx/config/defaults.py:17`). ADPCM audio is decoded to int16 (`AudioEngine.js:283-287`); uncompressed audio is int16. The server encodes with `AdpcmEncoder` after converting to int16 (`csdr/chain/clientaudio.py:28-29`). There is no client command that turns compression off; it is server config (`audio_compression` is `adpcm` or not).

Upstream does not expose IQ. The only client audio is the demodulator output (`owrx/connection.py:375-379`). `secondary_demod` is a JSON text message (`:398-399`), a second decoder on the same audio, not a second RF slice.

OpenWebRX+ adds `mod=iq` (`owrx/modes.py:146`, bandpass 0..48000) implemented by `IqStream` at a fixed 48000 Hz complex (`csdr/chain/analog.py:197-206`). It is an `HdStereo` mode, so samples leave on type `0x06` (`owrx/connection.py:503-504`, `owrx/dsp.py:676-677`). The client chain converts complex float to interleaved complex int16 and will ADPCM-encode that if the server compression is `adpcm` (`csdr/chain/clientaudio.py:6-26`, `:61-70`). That is still one passband per socket, and it is not the upstream protocol. v1 should not depend on it.

Session limit: `max_clients` default 20 (`owrx/config/defaults.py:6`). Over the limit the socket gets JSON `{"type":"backoff","reason":"Too many clients"}` and is closed (`owrx/client.py:34-37`, `owrx/connection.py:153-157`). The browser then backs off from 1 s, doubling, capped at 512 s, and jumps to 16 s on `backoff` (`htdocs/openwebrx.js:1037-1046`, `:883-889`). Do not copy that reconnect loop. One user click, one try, stop on `backoff`.

## Decision

| Source | What the socket carries | How TDIGI would decode |
| --- | --- | --- |
| Kiwi / Web-888 `mod=iq`, `compression=0` | Complex int16 at 12 kHz (or 20250/24000, or Web-888 12–48 kHz). One passband. | `IqSource`. Each `UsbSlice` offset is its dial minus the IQ center. |
| Kiwi `mod=usb` | Mono int16 at the same rate, already demodulated. Default compression on. | Not `UsbSlice`. Emit `AudioBlock` at 12 kHz. |
| OpenWebRX `0x02` | Mono int16 USB (often ADPCM) at 8–12 kHz. Dial = center + `offset_freq`. | Same audio path. No IQ. |
| OpenWebRX+ `0x06` `mod=iq` | ~48 kHz complex int16, possibly ADPCM. | Later. Not v1. |
| Kiwi `/wb/` | 72–300 kHz IQ | Out of v1. One wide channel, different URL. |

`IqSource` (`crates/tdigi-core/src/source.rs:53-81`) wants `rate_hz`, `rf_center_hz`, `start_utc`, and `Complex32` blocks. `validate_rate` (`:103-111`) allows 12000..=3_200_000 in steps of 50 Hz. `UsbSlice` (`crates/tdigi-core/src/slice.rs:13`, `:24-31`) makes 12 kHz USB and rejects an offset that cannot fit a 3.5 kHz passband inside Nyquist. At 12 kHz the converter accepts dial offsets from −6 to +2.5 kHz before receiver filter margins.

FT8/FT4 need about 3 kHz of USB audio above a known dial (upstream bandpass 0..3000). CW wants a few hundred Hz; JS8/RTTY/PSK/Olivia are the same USB audio at 12 kHz with their own tone placement. The decoder never sees RF. For Kiwi IQ, each `UsbSlice` mixes and filters its own channel.

v1: Kiwi-compatible IQ only (KiwiSDR and Web-888), user-typed URL, `mod=iq`, `compression=0`, `SET little-endian`, rate taken from `MSG audio_rate` after checking `validate_rate`. OpenWebRX stays documented until an audio-only feed exists that does not enter `UsbSlice`.

## Etiquette

- The user opts in and types the URL. No directory, no scraper, no default public host.
- `ident_user` is the user's callsign.
- One `SND` socket per configured slice. No waterfall or camp sockets. Multiple slots on one receiver require explicit opt-in.
- A single socket stops on a refusal or close. Multi-slice sessions retry transient failures independently. Redirects are never followed.
- Password is optional and user-supplied, for a private receiver. Send it only on that socket.
- Receive only. There is no TX command in this design.

## Licences

Implement the bytes ourselves. Do not copy GPL or AGPL source in.

- Beagle_SDR_GPS: `_LICENSE` says the tree is mostly GPL 2/3 and MIT. `rx/rx_sound.h` is LGPL 2. The bundled `web/openwebrx` is GPL-3 (Andras Retzler, 2013-2014).
- kiwiclient: no `LICENSE` file in the repo. Treat it as reference only, including its IMA tables.
- jketterl/openwebrx and luarvique/openwebrx: AGPL-3.0.
- RaspSDR/server: GitHub reports no SPDX. The README says it is a KiwiSDR clone. Same rule.

## Rust shape and mock test

Sketch only. Fits `IqSource` and `set_rx_center` (`source.rs:75-79`): success resets the next block to index 0 and a new UTC origin.

```rust
struct KiwiIqConfig {
    url: String,           // receiver address or URL
    password: Option<String>,
    callsign: String,
    dial_hz: i64,
    low_cut_hz: i32,       // default -5000
    high_cut_hz: i32,      // default 5000
}

// KiwiIqSource: IqSource
// info.rate_hz = MSG audio_rate (reject if validate_rate fails)
// info.rf_center_hz = dial_hz
// read_block -> Complex32 from SND IQ int16
// set_rx_center -> SET mod=iq ... freq=<hz/1000>, then index 0
```

An audio-only source must not implement this by stuffing mono into I and 0 into Q and then running `UsbSlice`. Add a later `fn push_audio(&mut self, block: AudioBlock)` beside the IQ session, used for Kiwi `mod=usb` and OpenWebRX `0x02`. v1 does not build that type.

Mock server, localhost only:

1. Accept one WebSocket. Reply to `SET auth t=kiwi p=` with a binary frame `MSG audio_rate=12000 sample_rate=12001.188000` (tag, one spacer byte, then the text, matching `kiwi/client.py:552`).
2. After `SET AR OK`, `SET mod=iq`, `SET agc=`, and `SET compression=0`, send `MSG sample_rate=12001.188000`.
3. SND IQ frame, compression off, big-endian samples, seq starting at 1: `SND` | `0x08` | `seq` u32 LE | S-meter `0x04 0xF6` (1270 → 0 dBm) | gps byte `0` | dummy `0` | `gpssec` u32 LE | `gpsnsec` u32 LE | I `0x00 0x64` | Q `0xFF 0x9C` (100, −100). Expect `Complex32` near `100/32768` and `-100/32768`, `rate_hz == 12000`, and a following seq gap reported as `GapKind::Discontinuity`.
4. A second test sends `MSG too_busy=4` and asserts the source returns `End` and does not open another socket.
5. Do not point the test at a host that is not `127.0.0.1`.

## Multiple simultaneous IQ slices

The single-socket `KiwiIqSource` still stops on a refusal or disconnect. The
additive `source::multi_kiwi::MultiKiwiSource` owns one to three `SlicePlan`s and
runs a separate `Session` for each socket. It fans their decode events into one
band session ID with independent receiver IDs. Sample clocks and IQ blocks
are never mixed. Each decoder's dial is its socket centre plus the configured
offset. Record audio offsets retain the absolute RF mapping.

A single connection can span several periods of uninterrupted IQ. FT8, FT4
and JS8Call slots keep the RF epoch in which they were captured. A gap
advances that epoch even when the socket stays open. A late decode can
still be displayed, but once the reporter has seen the new epoch it cannot
add that older observation as a new spot. Continuous modes keep their own
segment numbers. Use `run_with_attempt` for the connection attempt that
produced an event, including a delayed event from an earlier connection.

In Settings, choose **Add slice**, enter a second (optionally third) address and
choose a mode. Public receivers should use one slot per receiver. Reusing a host
requires **Allow multiple slots on the same receiver**, even across schemes or
ports. The check ignores hostname case and trailing dots. It treats equivalent
IPv6 spellings as one address and recognizes IPv4-mapped addresses such as
`[::ffff:192.0.2.1]` and `192.0.2.1`. It does no DNS lookup, so different names
can still point to one receiver. Confirm consent after editing addresses or modes.

The primary password is used only for the exact same normalized endpoint.
Equivalent IP addresses alone do not share a password. Core SlicePlan callers
can supply independent passwords. All URLs use the existing smart parser.

The primary digital slice reuses smart centering (20 m: 14.078500 MHz for FT8,
FT4 and, when helpers are installed, JS8Call). Extra CW/Olivia/RTTY/PSK31 slices
reuse the selected band's working frequencies. Up to three separate waterfalls
show receiver, centre, connection state and retry delay, above one decode view.
A dropped receiver's waterfall dims until it reconnects. Its new connection
starts with a blank waterfall, even at the same sample rate. Other receivers
keep their history.
Stop receiving before changing the multi-slice band/layout. Audio monitoring and
interactive retuning remain available in single-socket mode only.

Before connecting, TDIGI checks the primary receiver's slices at the configured
sample rate and each extra receiver's slices at 12 kHz. Each socket checks its
slices again at the rate the receiver offers. If the passband is too narrow,
only that socket retries.

The desktop and the open Receiver tab show the primary receiver’s sample
rate after it connects. During retries they keep its last successful rate
until it reconnects. Secondary receivers keep their own rates. **Stop**
restores the saved tuning in Settings, so applying a decoder path leaves
the configured rate, centre and offset unchanged.

An explicit listening limit (`ip_limit`) or operator kick (`kiwi_kick`) leaves
that slice **Stopped** with its reason and no automatic retry. The other
slices keep receiving. If all receivers stop this way, the band session
ends with an error.

Other failures retry after 2, 4, 8, 16, 32, then at most 60 seconds. A connection
that runs at least 30 seconds resets its backoff. The `too_busy`, `exclusive_use`
and `backoff` refusals appear as **Too busy**. Other retryable errors appear
as **Dropped**, preserving the reason. A retry never follows a server redirect.
Twenty seconds without IQ also times out. Stop cancels all sockets and waits,
including retry waits.

Decode delivery uses a bounded shared queue. Each socket keeps only its newest
pending spectrum row. The runner delivers each connection status change in
order, so the row reaches the consumer before any later disconnect or retry.
Bounded per-session decoder queues isolate capture from a slow consumer.

Cross-socket duplicate detection stores at most
4096 records and compares mode, decoded text, absolute RF (25 Hz tolerance), and
UTC (1 second for digital slots, 150 ms for streaming characters). A match is
suppressed once per contributing socket. If the first digital decode had low
confidence, the first confident copy from another socket also reaches the
listener and becomes the reference for later matches. This lets a complete
JS8 message through even if an earlier partial had identical text. Repeated
characters on a single socket and messages in later slots are retained.
Host-arrival clocks can differ. Larger timing or frequency errors may still
produce duplicate records. Source identity and epochs remain on retained events.

Explicit receive YAML can include additional independent slices:

```yaml
swl: true
source:
  type: web_sdr
  url: http://receiver-one.example:8073
  rate: 12000
  freq_hz: 14078500
  opted_in: true
  allow_shared_receiver: false
  extra_slices:
    - url: https://receiver-two.example
      center_hz: 14030000
      slices:
        - {name: cw, mode: CW, decoder: cw, offset_hz: 0}
slices:
  - {name: ft8, mode: FT8, decoder: jt9, offset_hz: -4500}
  - {name: ft4, mode: FT4, decoder: jt9, offset_hz: 1500}
```

The CLI routes this configuration through the same multi-slice runner; the
single-IQ registry entry rejects multi-socket plans instead of silently dropping
extra slices. The `kiwi-live` example accepts comma-separated URLs, choosing
digital, CW and RTTY in order. Repeated endpoints additionally need
`--allow-shared`. Its duration remains 85 seconds. Live use is manual only;
`source::multi_kiwi::tests` uses local WebSocket servers and generated Morse IQ.
