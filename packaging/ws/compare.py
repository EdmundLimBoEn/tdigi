#!/usr/bin/env python3
"""Differential receive-only WAV replay against a verified, private WS reference."""
import argparse
from array import array
from pathlib import Path
import random
import re
import shutil
import subprocess
import sys
import tempfile
import wave

ROW = re.compile(r"^\s*(\d{4,6})\s+(-?\d+)\s+(-?[\d.]+)\s+(\d+)\s+([~+])\s+(.+?)\s*$")
FINISHED = re.compile(r"^<DecodeFinished>\s+(\d+)\s+(\d+)\s+(\d+)\s*$")


def generate(simulator, scratch, index, message, frequency):
    output = scratch / f"sim-{index}"
    output.mkdir()
    subprocess.run([str(simulator), message, str(frequency), "0", "0", "0", "1", "99"],
                   cwd=output, check=True, capture_output=True, timeout=60)
    wav, = output.glob("*.wav")
    with wave.open(str(wav), "rb") as source:
        assert (source.getnchannels(), source.getsampwidth(), source.getframerate()) == (1, 2, 12000)
        data = array("h", source.readframes(source.getnframes()))
    if sys.byteorder != "little":
        data.byteswap()
    return data


def write_mix(path, signals, weights, n, noise=0.0):
    rng = random.Random(260924)
    result = array("h")
    for i in range(n):
        val = sum(w * s[i] for s, w in zip(signals, weights) if i < len(s))
        val += noise * rng.gauss(0.0, 1.0) if noise else 0.0
        result.append(max(-32768, min(32767, int(val))))
    if sys.byteorder != "little":
        result.byteswap()
    with wave.open(str(path), "wb") as out:
        out.setparams((1, 2, 12000, 0, "NONE", "not compressed"))
        out.writeframes(result.tobytes())


def decode(binary, wav, work, mode):
    work.mkdir()
    shutil.copy(wav, work / wav.name)
    period = "15" if mode == 8 else "7.5"
    output = subprocess.run([str(binary), f"-{mode}", "-p", period, "-m", "1", "-d", "2",
                             "-w", "0", "-a", ".", "-t", ".", wav.name], cwd=work,
                            capture_output=True, text=True, timeout=180, check=True).stdout
    print(f"{binary.name} / {work.name}:\n{output}", flush=True)
    rows = []
    completions = []
    for line in output.splitlines():
        if match := ROW.fullmatch(line):
            utc, snr, dt, df, marker, message = match.groups()
            message = re.sub(r"\s+a\d\s*$", "", message).strip()
            rows.append((message, marker, utc, int(snr), float(dt), int(df)))
        elif match := FINISHED.fullmatch(line):
            completions.append(tuple(map(int, match.groups())))
    if len(completions) != 1:
        raise AssertionError(f"Expected one decode completion, got {completions}")
    if completions[0][1] != len(rows):
        raise AssertionError(f"Completion count mismatch: {completions}, {rows}")
    return sorted(rows), completions[0]


def compare(reference, candidate, fixture, scratch, case, expected, mode=8):
    old, old_end = decode(reference, fixture, scratch / f"{case}-reference", mode)
    new, new_end = decode(candidate, fixture, scratch / f"{case}-candidate", mode)
    assert old_end == new_end, (old_end, new_end)
    assert len(old) == len(new), (old, new)
    for received, rebuilt in zip(old, new):
        assert received[:3] == rebuilt[:3], (received, rebuilt)
        # Quantization and FFTW/compiler variation can alter individual metrics.
        assert abs(received[3] - rebuilt[3]) <= 2, (received, rebuilt)
        assert abs(received[4] - rebuilt[4]) <= 0.100001, (received, rebuilt)
        assert abs(received[5] - rebuilt[5]) <= 4, (received, rebuilt)
    for message, frequency in expected:
        assert any(row[0] == message and abs(row[5] - frequency) <= 4 for row in new), (message, frequency, new)
    if case == "silence":
        assert new == []
    if case == "golden":
        assert len(new) == 2
    print(f"{case}: parity verified (SNR ±2 dB, DT ±0.1 s, DF ±4 Hz)", flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    for name in ("reference", "candidate", "simulator"):
        ap.add_argument(f"--{name}", required=True, type=Path)
    ap.add_argument("--ft4sim", type=Path)
    args = ap.parse_args()
    reference, candidate, sim = (p.resolve(strict=True) for p in (args.reference, args.candidate, args.simulator))
    with tempfile.TemporaryDirectory(prefix="tdigi-ws-parity-") as tmp:
        scratch = Path(tmp)
        wav_dir = scratch / "wav"
        wav_dir.mkdir()
        wav = wav_dir / "261204_120000.wav"
        messages = [("CQ K1ABC FN42", 1200), ("K1ABC W9XYZ -12", 2200), ("CQ K2ABC EM12", 1360)]
        signals = [generate(sim, scratch, i, *msg) for i, msg in enumerate(messages)]
        write_mix(wav, signals[:2], [0.22, 0.16], 180000)
        compare(reference, candidate, wav, scratch, "golden", messages[:2])
        write_mix(wav, [], [], 180000)
        compare(reference, candidate, wav, scratch, "silence", [])
        write_mix(wav, signals[:1], [0.008], 180000, noise=2000.)
        compare(reference, candidate, wav, scratch, "weak", messages[:1])
        write_mix(wav, signals, [0.22, 0.16, 0.08], 180000)
        compare(reference, candidate, wav, scratch, "crowded", messages)
        if args.ft4sim:
            ft4sim = args.ft4sim.resolve(strict=True)
            signal = generate(ft4sim, scratch, 4, *messages[0])
            write_mix(wav, [signal], [0.2], 90000)
            compare(reference, candidate, wav, scratch, "ft4", messages[:1], 5)


if __name__ == "__main__":
    main()
