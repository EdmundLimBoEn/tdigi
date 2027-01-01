# JS8Call adapters (optional system dependency)

TDIGI's JS8 backend accepts the headless WAV decoder from JS8Call
**2.2.0-ga**, commit `99018054a3b273f7086f4e086f5b848c645c23c8`,
with the matching codec. Ubuntu 24.04 package `js8call=2.2.0+ds-5build2`
provides `/usr/bin/js8`. Newer JS8Call releases are not assumed compatible.
The receive adapter reports `tdigi-js8-text 2.2.0 protocol 2`; rebuild old adapters.

Install the matching system package and build the receive-only text adapter:

```sh
sudo apt install js8call=2.2.0+ds-5build2 qtbase5-dev pkg-config g++
git clone --depth 1 --branch v2.2.0-ga https://github.com/js8call/js8call
helpers/js8/build.sh js8call /absolute/path/tdigi-js8-text
export TDIGI_JS8=/usr/bin/js8
export TDIGI_JS8_TEXT=/absolute/path/tdigi-js8-text
```

Alternatively put both executables on PATH. TDIGI checks the adapter version
and the WAV decoder's help, then decodes a known Normal frame with both
helpers. The adapter must return the expected data frame and exact text,
including the final space used to join frames. TDIGI caches the result for
the process. Supported band presets enable JS8 after these checks pass.
Explicit JS8 file slices require both helpers.

The headless js8 2.2 binary has no version switch. Set `mode: JS8Call`
(Normal), `JS8Fast`, `JS8Turbo`, or `JS8Slow` and
`decoder: js8call` in the slice YAML. Each slice has one configured speed and
independent UTC framing; no arbitrary mixed-speed detector is claimed.

Arch operators must supply the equivalent pinned 2.2 decoder and Qt5 adapter;
Windows operators must supply compatible EXEs/DLLs (the helper build script is
currently Linux-only). Neither binary is bundled in TDIGI packages. The CI
Linux job builds the adapter for fixture testing, not redistribution.

JS8Call is GPL-3.0-or-later with WSJT-X and JS8Call upstream copyright notices;
the legacy decoder lib subset is GPL-3. Preserve upstream COPYING, file
notices and Qt/FFTW/runtime notices. Source:
https://github.com/js8call/js8call/tree/99018054a3b273f7086f4e086f5b848c645c23c8
and the matching Ubuntu source package for its patched executable. The
adapter's source and build script are in this repo; any future bundle must
publish the actual matching dependency source, patches and manifests next
to the binaries. The optional encoder links upstream Varicode, genjs8, CRC12 and encode174
in a separate program. It accepts a callsign and message and returns tone
indices without opening audio, a GUI, shared memory or a rig. See the
[transmit guide](../../docs/TEXT-TX.md) for the build and qualification steps.

Written by gpt-6.2-sol in Codex on behalf of Edmund.

The example `examples/m4-a2-rtl-tcp.yaml` explicitly tunes the continuous
RTTY channel at a 1500 Hz audio midpoint (USB mark 1585, space 1415);
45.45 baud, 5-bit US Baudot letters/figures, 1 start and stop polarity
check. USOS is disabled: figures remain active over spaces until a letters shift or carrier loss. No reverse polarity or automatic channel search is claimed.
A gap resets the receiver. The displayed RF frequency is the nominal
channel midpoint, not a measured carrier. Load the YAML in the source
picker or use the CLI's configuration workflow.

PSK31 is an in-tree tuned differential BPSK31 receiver (31.25 symbols/s,
nominal 1500 Hz carrier, no QPSK or automatic frequency discovery). Its
Varicode table is preserved from the pinned fldigi source; see the third-party
notices. The tuned receiver reacquires after carrier loss and tracks small
clock-rate changes and gradual carrier drift. A short initial fragment may be lost while acquiring a
midstream signal; the remaining full Varicode characters are emitted.

Olivia 8/250 (`OLIVIA8_250`), 8/500 (`OLIVIA`), 16/500 (`OLIVIA16`) and
32/1000 (`OLIVIA32`) use the in-tree fldigi MFSK adapter at a 1500 Hz audio center.
All profiles require upstream synchronization S/N, in-band tone concentration
and band energy before emitting text. The guard may reject weak signals or
a delayed FEC tail and does not guarantee rejection of arbitrary noise. No
unqualified profile autodetection is claimed. See the vendor README
for source and license provenance.

For JS8 assembly, decoded frame diagnostics retain the raw case-sensitive
token, flags, measured SNR/DT/audio offset, UTC slot and speed. The receiver
joins only unique adjacent-offset candidates from consecutive slots on the
same capture segment. The tested directed MSG sequence verifies the upstream
16-bit checksum; the tested compound sender/recipient sequence reconstructs
both calls. A failed live slot ends any unfinished message. TDIGI keeps the
earlier frames as partials and skips the failed slot. The single-receiver
CLI identifies incomplete messages by slice, UTC and audio frequency on
stderr so stdout retains its existing format. A rejected checksum remains
diagnostic only, even if verification of a different message in that
slot fails. Unresolved placeholders and ambiguous sequences remain
partial. Some compound variants remain unverified.
`helpers/js8/fixture.cpp` is an offline-only generator for the
directed and compound frame vectors used by the tests, and is not part of
the receive executable.
