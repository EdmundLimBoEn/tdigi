#!/usr/bin/env python3
"""Linux offline TDIGI receive timings, including child decoder CPU."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import resource
import statistics
import struct
import subprocess
import tempfile
import time
import wave


def cpu_ms():
    usage = resource.getrusage(resource.RUSAGE_CHILDREN)
    return 1000 * (usage.ru_utime + usage.ru_stime)


def measure(command, work, count, verify):
    cpu, elapsed = [], []
    for i in range(count + 1):
        before = cpu_ms()
        start = time.monotonic()
        run = subprocess.run(command, cwd=work, capture_output=True, text=True,
                             env=dict(os.environ, XDG_CACHE_HOME=str(work),
                                      XDG_CONFIG_HOME=str(work), XDG_DATA_HOME=str(work)))
        wall = 1000 * (time.monotonic() - start)
        used = cpu_ms() - before
        if run.returncode:
            raise RuntimeError(run.stderr)
        verify(run)
        if i:
            elapsed.append(round(wall, 3))
            cpu.append(round(used, 3))
    return {"cpuMs": cpu, "wallMs": elapsed, "medianCpuMs": statistics.median(cpu),
            "medianWallMs": statistics.median(elapsed)}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", required=True, type=Path)
    parser.add_argument("--runs", default=5, type=int)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    cli = str(args.cli.resolve())
    results = {}
    with tempfile.TemporaryDirectory(prefix="tdigi-rx-") as folder:
        root = Path(folder)
        subprocess.run(["ft8sim", "CQ K1ABC FN42", "1200", "0", "0", "0", "1", "99"],
                       cwd=root, check=True, stdout=subprocess.DEVNULL)
        fixture = Path(__file__).resolve().parents[1] / "crates/tdigi-cli/tests/data/ft4-first.wav"
        with wave.open(str(fixture)) as src, wave.open(str(root / "ft4.wav"), "wb") as dst:
            dst.setparams(src.getparams())
            dst.writeframes(src.readframes(src.getnframes()) + bytes(2 * (90000 - src.getnframes())))
        for mode, wav, dial, message, df in [
            ("ft8", "000000_000001.wav", 14074000, "CQ K1ABC FN42", 1200),
            ("ft4", "ft4.wav", 14080000, "CQ K2ABC FN31", 1500),
        ]:
            def verify(run):
                row = json.loads(run.stdout)
                if (row["message"] != message or row["mode"] != mode.upper()
                        or abs(row["df_hz"] - df) > 3 or "decoded 1 slots, dropped 0" not in run.stderr):
                    raise RuntimeError(run.stdout + run.stderr)

            results[mode] = measure([cli, "m1", "replay-wav", "--wav", wav,
                                     "--start-utc", "2026-12-04T12:00:00Z", "--mode", mode,
                                     "--dial-hz", str(dial), "--jsonl"], root, args.runs, verify)

        # One second of IQ repeats at exactly the same phase.
        rate = 240000
        iq = bytearray()
        for n in range(rate):
            phase = math.tau * 25200 * n / rate
            iq.extend(struct.pack("<hh", round(8192 * math.cos(phase)), round(8192 * math.sin(phase))))
        (root / "tone.iq").write_bytes(iq * 10)
        audio = root / "listen.wav"
        hashes = set()

        def verify_audio(_run):
            data = audio.read_bytes()
            start = data.index(b"data") + 8
            if len(data) - start != 480000 * 4:
                raise RuntimeError("unexpected 48 kHz frame count")
            # Check one second in the middle, away from both filter transients.
            pcm = struct.unpack_from("<48000f", data, start + 4 * 48000 * 4)
            crossings = sum(a <= 0 < b for a, b in zip(pcm, pcm[1:]))
            if abs(crossings - 1200) > 1 or max(pcm) < 0.01:
                raise RuntimeError("expected a 1200 Hz USB tone")
            hashes.add(hashlib.sha256(data).hexdigest())
            audio.unlink()

        results["usb10s"] = measure([cli, "m1", "listen-wav", "--iq", "tone.iq",
                                     "--format", "s16le", "--rate", str(rate), "--center", "14050000",
                                     "--offset", "24000", "--mode", "usb", "--output", str(audio)],
                                    root, args.runs, verify_audio)
        if len(hashes) != 1:
            raise RuntimeError("inconsistent PCM output")
        results["usb10s"]["sha256"] = hashes.pop()
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
