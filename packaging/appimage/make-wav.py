#!/usr/bin/env python3
"""Generate the mixed audio fixture from the same simulator and oracle as parity."""
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ws"))
from compare import generate, write_mix

sim, output = (Path(arg).resolve() for arg in sys.argv[1:])
with tempfile.TemporaryDirectory() as scratch:
    path = Path(scratch)
    signals = [
        generate(sim, path, 0, "CQ K1ABC FN42", 1200),
        generate(sim, path, 1, "K1ABC W9XYZ -12", 2200),
    ]
    write_mix(output, signals, [0.22, 0.16], 180000)
