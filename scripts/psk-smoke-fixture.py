"""Generate a deterministic BPSK31 USB IQ replay with the upstream Varicode table."""
import array
import math
import pathlib
import sys

out = pathlib.Path(sys.argv[1])
table = (pathlib.Path(__file__).resolve().parents[1] / "crates/tdigi-core/src/text/varicode.txt").read_text().splitlines()
rate = 24000
offset = 7000
bits = "0" * 80 + "".join(table[ord(ch)] + "00" for ch in "CQ TEST 73") + "0" * 40
iq = array.array("f", [0.0]) * 8274
start = len(iq) // 2
level = 1.0
for symbol, bit in enumerate(bits):
    next_level = -level if bit == "0" else level
    for n in range(768):
        amp = 0.6 * (level + (next_level - level) * (1 - math.cos(math.pi * n / 768)) / 2)
        phase = math.tau * (offset + 1502.5) * (start + symbol * 768 + n) / rate
        iq.extend((amp * math.cos(phase), amp * math.sin(phase)))
    level = next_level
iq.extend([0.0] * rate)
if sys.byteorder != "little":
    iq.byteswap()
with (out / "psk.cf32").open("wb") as file:
    iq.tofile(file)
(out / "examples" / "psk.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../psk.cf32
  format: cf32le
  rate: {rate}
  freq_hz: 14063000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: psk, mode: PSK31, offset_hz: {offset}, decoder: psk31}}
""")
