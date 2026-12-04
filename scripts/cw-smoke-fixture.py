"""Generate a deterministic, clean CW-only IQ fixture for the desktop smoke."""
import array
import math
import pathlib
import sys

out = pathlib.Path(sys.argv[1])
rate = 24_000
center = 14_052_300
offset = 7_000
tone = 700
dit = rate * 60 // 1000  # 20 WPM
alphabet = {"C": "-.-.", "Q": "--.-", "T": "-", "E": ".", "S": "..."}
samples = array.array("f")


def span(mark, length):
    first = len(samples) // 2
    for i in range(first, first + length):
        phase = math.tau * ((offset + tone) * i % rate) / rate
        samples.extend((0.5 * math.cos(phase), 0.5 * math.sin(phase)) if mark else (0., 0.))


span(False, rate // 2)
for word_i, word in enumerate(("CQ", "TEST")):
    if word_i:
        span(False, 7 * dit)
    for char_i, char in enumerate(word):
        if char_i:
            span(False, 3 * dit)
        for symbol_i, symbol in enumerate(alphabet[char]):
            if symbol_i:
                span(False, dit)
            span(True, dit * (3 if symbol == "-" else 1))
span(False, 2 * rate)

if sys.byteorder != "little":
    samples.byteswap()
with (out / "cw.cf32").open("wb") as file:
    samples.tofile(file)
(out / "examples" / "cw.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../cw.cf32
  format: cf32le
  rate: {rate}
  freq_hz: {center}
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: cw, mode: CW, offset_hz: {offset}, decoder: cw}}
""")
