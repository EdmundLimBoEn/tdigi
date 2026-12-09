"""Generate independent Olivia USB-only and LSB-only test captures."""
import pathlib
import subprocess
import sys
import numpy as np
from scipy.signal import hilbert, resample_poly

out = pathlib.Path(sys.argv[1])
generator = sys.argv[2]
rate = 24000
offset = 7000
for tones in (8, 16):
    raw = subprocess.check_output([generator, str(tones), "CQ TEST 73"])
    pcm = np.frombuffer(raw, dtype="<f4")
    bb = resample_poly(hilbert(pcm), 3, 1)
    bb *= 0.9 / max(abs(bb))
    carrier = np.exp(2j * np.pi * offset * np.arange(len(bb)) / rate)
    mode = "OLIVIA" if tones == 8 else "OLIVIA16"
    for name, signal in [(f"olivia{tones}", bb), (f"olivia{tones}-lsb", bb.conj())]:
        samples = (signal * carrier).astype("<c8")
        samples.tofile(out / f"{name}.cf32")
        if "--iq8" in sys.argv[3:]:
            np.rint(samples.view(np.float32) * 127).clip(-127, 127).astype("i1").tofile(out / f"{name}.iq8")
        (out / "examples" / f"{name}.yaml").write_text(f"""swl: true
source:
  type: file
  path: ../{name}.cf32
  format: cf32le
  rate: {rate}
  freq_hz: 14100000
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: olivia, mode: {mode}, offset_hz: {offset}, decoder: olivia}}
""")
