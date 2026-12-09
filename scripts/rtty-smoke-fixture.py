"""Deterministic Baudot FSK IQ replay, sampled continuously at 24 kHz."""
import array
import math
import pathlib
import sys

out = pathlib.Path(sys.argv[1])
rate = 24000
offset = 7000
letters = "\0E\nA SIU\rDRJNFCKTZLWHYPQOBG\0MXV\0"
figures = "\x003\n- \x0787\r$4',!:(5\x22)2#6019?&\x00./;\x00"
codes = [31]
shifted = False
for ch in "CQ TEST 73":
    if ch != " " and ch.isdigit() != shifted:
        shifted = ch.isdigit()
        codes.append(27 if shifted else 31)
    codes.append((figures if shifted else letters).index(ch))
bits = [(1, 14)]
for code in codes:
    bits += [(0, 1)] + [(code >> i & 1, 1) for i in range(5)] + [(1, 1.5)]
bits += [(1, 14)]
phase = 0.0
ticks = 0.0
iq = array.array("f")
for bit, length in bits:
    ticks += length
    end = round(ticks * rate / 45.45)
    step = math.tau * (offset + (1585 if bit else 1415)) / rate
    for _ in range(len(iq) // 2, end):
        phase += step
        iq.extend((0.5 * math.cos(phase), 0.5 * math.sin(phase)))
if sys.byteorder != "little":
    iq.byteswap()
with (out / "rtty.cf32").open("wb") as file:
    iq.tofile(file)
(out / "examples" / "rtty.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../rtty.cf32
  format: cf32le
  rate: {rate}
  freq_hz: 14076000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: rtty, mode: RTTY, offset_hz: {offset}, decoder: rtty}}
""")
