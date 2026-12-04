"""Generate 8/500 and 16/500 known-text IQ from the independent fldigi fixture tool."""
import array
import math
import pathlib
import subprocess
import sys

out = pathlib.Path(sys.argv[1])
generator = sys.argv[2]
rate = 24000
offset = 7000
for tones in (8, 16):
    raw = subprocess.check_output([generator, str(tones), "CQ TEST 73"])
    pcm = array.array("f")
    pcm.frombytes(raw)
    if sys.byteorder != "little":
        pcm.byteswap()
    scale = 0.9 / max(abs(x) for x in pcm)
    iq = array.array("f")
    for i, a in enumerate(pcm):
        b = pcm[i + 1] if i + 1 < len(pcm) else 0
        for j in range(3):
            amp = (a + (b - a) * j / 3) * scale
            phase = math.tau * offset * (3 * i + j) / rate
            iq.extend((amp * math.cos(phase), amp * math.sin(phase)))
    if sys.byteorder != "little":
        iq.byteswap()
    with (out / f"olivia{tones}.cf32").open("wb") as file:
        iq.tofile(file)
    mode = "OLIVIA" if tones == 8 else "OLIVIA16"
    (out / "examples" / f"olivia{tones}.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../olivia{tones}.cf32
  format: cf32le
  rate: {rate}
  freq_hz: 14100000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: olivia, mode: {mode}, offset_hz: {offset}, decoder: olivia}}
""")
