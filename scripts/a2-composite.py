"""Combine all qualified mode waveforms with the independent FT8/FT4 fixture.

The individual synthetic captures have their own 24 kHz IQ source. Shift
each to baseband, resample to the existing 96 kHz shared recording rate,
and move to a distinct, nonoverlapping USB dial.
"""
import pathlib
import sys
import numpy as np
from scipy.signal import resample_poly

out = pathlib.Path(sys.argv[1])
rate = 96000
center = 14050000
channels = [
    ("cw", "CW", "cw", -30_000),
    ("rtty", "RTTY", "rtty", -20_000),
    ("psk", "PSK31", "psk31", -10_000),
    ("js8", "JS8Call", "js8call", 40_000),
    ("olivia8", "OLIVIA", "olivia", -40_000),
    ("olivia16", "OLIVIA16", "olivia", 10_000),
]
base = resample_poly(np.fromfile(out / "combined-iq/combined.cf32", dtype="<c8"), 2, 5)
length = max(len(base), *[(out / f"{name}.cf32").stat().st_size // 8 * 4 for name, *_ in channels])
# Complete UTC slots, including the second JS8 frame; leave extra carrier-free tail.
length = max(30 * rate, length)
iq = np.zeros(length, dtype=np.complex64)
iq[:len(base)] = base * 0.9

for name, _, _, offset in channels:
    samples = np.fromfile(out / f"{name}.cf32", dtype="<c8")
    n = np.arange(len(samples))
    bb = samples * np.exp(-2j * np.pi * 7000 * n / 24000)
    up = resample_poly(bb, 4, 1)
    n = np.arange(len(up))
    shifted = up * np.exp(2j * np.pi * offset * n / rate)
    iq[:len(up)] += shifted * 0.36 / max(abs(shifted))
iq *= min(1, 0.9 / np.max(abs(iq)))
iq.astype("<c8").tofile(out / "a2-composite.cf32")

config = f"""swl: true
source:
  type: file
  path: ../a2-composite.cf32
  format: cf32le
  rate: {rate}
  freq_hz: {center}
  start_utc: "2026-12-04T12:00:00Z"
slices:
  - {{name: ft8, mode: FT8, offset_hz: 24000, decoder: jt9}}
  - {{name: ft4, mode: FT4, offset_hz: 30000, decoder: jt9}}
"""
for name, mode, decoder, offset in channels:
    config += f"  - {{name: {name}, mode: {mode}, offset_hz: {offset}, decoder: {decoder}}}\n"
(out / "examples/a2-composite.yaml").write_text(config)
