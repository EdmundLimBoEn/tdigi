"""Extract two independently transcribed targets from the 10:40:17 Wessex capture."""

import sys
import wave

import numpy as np
from run import OUT, RATE

with wave.open(sys.argv[1]) as f:
    assert (f.getframerate(), f.getnchannels(), f.getsampwidth()) == (11999, 1, 2)
    samples = np.frombuffer(f.readframes(f.getnframes()), "<i2")

for label, start, end in [("OK1SP", 5.995, 9.89), ("cq", 2.545, 16.01)]:
    clip = samples[round(start * RATE) : round(end * RATE)]
    if label == "cq":
        # Retune 1700 Hz to 700 Hz, keeping the other positive USB content above 1 kHz.
        bins = np.fft.rfft(clip)
        shift = round(1000 * len(clip) / RATE)
        clip = np.fft.irfft(bins[shift:], n=len(clip))
        clip = np.rint(clip).clip(-32768, 32767).astype("<i2")
    with wave.open(str(OUT / (label + ".wav")), "wb") as f:
        f.setparams((1, 2, RATE, 0, "NONE", ""))
        f.writeframes(clip.tobytes() + bytes(2 * RATE * 2))
