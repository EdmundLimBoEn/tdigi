"""Extract scheduled 14.100 MHz IDs from the Wessex 10:35:47 UTC recording."""

import sys
import wave

import numpy as np
from run import OUT, RATE, key

CALLS = [
    "4U1UN",
    "VE8AT",
    "W6WX",
    "KH6RS",
    "ZL6B",
    "VK6RBP",
    "JA2IGY",
    "RR9O",
    "VR2B",
    "4S7B",
    "ZS6DN",
    "5Z4B",
    "4X6TU",
    "OH2B",
    "CS3B",
    "LU4AA",
    "OA4B",
    "YV5B",
]


def match(y, ref, hz):
    z = y * np.exp(2j * np.pi * hz * np.arange(len(y)) / RATE)
    p = abs(np.convolve(z, np.ones(360), mode="same")[::60])
    w = np.lib.stride_tricks.sliding_window_view(p, len(ref))[:401]
    v = (w @ ref) / np.linalg.norm(ref) / (w.std(1) * len(ref) ** 0.5)
    t = v.argmax()
    return v[t], t / 200 - 1, hz


with wave.open(sys.argv[1]) as f:
    assert (f.getframerate(), f.getnchannels(), f.getsampwidth()) == (11999, 1, 2)
    x = np.frombuffer(f.readframes(f.getnframes()), "<i2")
for i, call in enumerate(CALLS):
    slot = 13 + 10 * i
    y = x[(slot - 1) * RATE : (slot + 5) * RATE]
    ref = key(call, 22, "", None)[6000:-24000:60]
    ref -= ref.mean()
    corr, offset, hz = max(match(y, ref, h) for h in range(680, 721, 5))
    print(call, round(corr, 3), offset, hz)
    if corr < 0.45 or abs(offset + 0.18) > 0.15:
        continue
    start = round((slot + offset) * RATE)
    clip = x[start - 6000 : start + len(ref) * 60 + 1800]
    with wave.open(str(OUT / (call + ".wav")), "wb") as f:
        f.setparams((1, 2, RATE, 0, "NONE", ""))
        f.writeframes(clip.tobytes() + bytes(2 * RATE * 2))
