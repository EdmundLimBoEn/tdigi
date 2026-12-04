"""Generate known-text, receive-only JS8 Normal IQ from upstream v2.2 tone vectors."""
import array
import math
import pathlib
import sys

out = pathlib.Path(sys.argv[1])
rate = 24000
offset = 7000
tones = [
    "4256130662756604151552666571120633554256130674270267562477226415127107544256130",
    "4256130470205266655173746110560711364256130707266753136645472217777216124256130",
]
with (out / "js8.cf32").open("wb") as f:
    for frame in tones:
        pcm = array.array("f", [0.0]) * (rate * 30)
        phase = 0.0
        for symbol, tone in enumerate(frame):
            step = math.tau * (offset + 1500 + int(tone) * 6.25) / rate
            for n in range(3840):
                i = 2 * (rate // 2 + symbol * 3840 + n)
                phase += step
                pcm[i] = 0.6 * math.cos(phase)
                pcm[i + 1] = 0.6 * math.sin(phase)
        if sys.byteorder != "little":
            pcm.byteswap()
        pcm.tofile(f)
(out / "examples" / "js8.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../js8.cf32
  format: cf32le
  rate: {rate}
  freq_hz: 14071000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: js8, mode: JS8Call, offset_hz: {offset}, decoder: js8call}}
""")
