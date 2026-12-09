"""Generate deterministic clean CW-only IQ fixtures for the desktop smoke."""
import array
import math
import pathlib
import sys

out = pathlib.Path(sys.argv[1])
rate = 24_000
center = 14_052_300
offset = 7_000
tone = 700
alphabet = {"C": "-.-.", "Q": "--.-", "T": "-", "E": ".", "S": "...", "0": "-----"}


def fixture(name, wpm, transmissions):
    dit = rate * 6 // (5 * wpm)
    samples = array.array("f")

    def span(mark, length):
        first = len(samples) // 2
        for i in range(first, first + length):
            phase = math.tau * ((offset + tone) * i % rate) / rate
            samples.extend((0.5 * math.cos(phase), 0.5 * math.sin(phase)) if mark else (0., 0.))

    span(False, rate // 2)
    for tx_i, transmission in enumerate(transmissions):
        if tx_i:
            span(False, 4 * rate)
        for word_i, word in enumerate(transmission.split()):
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
    with (out / f"{name}.cf32").open("wb") as file:
        samples.tofile(file)
    (out / "examples" / f"{name}.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../{name}.cf32
  format: cf32le
  rate: {rate}
  freq_hz: {center}
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: cw, mode: CW, offset_hz: {offset}, decoder: cw}}
""")


fixture("cw", 20, ["CQ TEST"])
fixture("cw-slow", 8, ["CQ000", "TEST"])
