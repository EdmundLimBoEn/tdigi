#!/usr/bin/env python3
"""Exercise real FT loopback, Ctrl-C, deadlines and ADIF without a physical radio."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("tdigi", type=Path)
parser.add_argument("jt9", type=Path)
args = parser.parse_args()
command = [args.tdigi.resolve(), "grind", "--simulate", "--jt9", args.jt9.resolve()]


def run(*flags):
    result = subprocess.run([*command, *flags], env=env, text=True,
                            capture_output=True, check=True, timeout=300)
    return [json.loads(line) for line in result.stdout.splitlines()]


def verify(events, count):
    logs = []
    heard = {}
    for event in events:
        direction, _, message = event["text"].partition(" · ")
        fields = direction.split()
        if fields[0] not in ("RX", "TX"):
            continue
        mode = fields[1]
        period = {"FT4": 7500, "FT8": 15000}[mode]
        slot, offset = divmod(event["utcMillis"], period)
        assert offset == 0
        target, sender, extra = message.split()
        if fields[0] == "RX":
            heard[mode, sender] = slot
            continue
        assert sender == "K0EDL"
        assert fields[2] == ("odd" if slot % 2 else "even")
        if target != "CQ":
            assert (slot - heard[mode, target]) % 2 == 1, event
        if event["log"]:
            log = event["log"]
            assert extra in ("RR73", "73") and log["comments"] == "SIM"
            assert log["dxCall"] == target and target != "W9XYZ"
            assert log["reportSent"] and log["reportReceived"]
            assert log["mode"] == mode
            logs.append((mode, target))
    assert len(set(logs)) == len(logs) == count, logs
    stats = events[-1]["stats"]
    assert stats["qsos"] == count and stats["perHour"] > 0
    assert abs(stats["successPercent"] - 100 * count / stats["attempts"]) < 0.001
    print(logs, stats)


with tempfile.TemporaryDirectory() as tmp:
    env = dict(os.environ, HOME=tmp, XDG_CONFIG_HOME=tmp, XDG_DATA_HOME=tmp,
               XDG_CACHE_HOME=tmp, OMP_NUM_THREADS="1")
    path = Path(tmp) / "sim.adi"
    events = run("--max-qsos", "8", "--adif", path)
    verify(events, 8)
    assert any("Gave up: not copying us" in e["text"] for e in events)
    assert path.read_text().count("<eor>") == 8
    verify(run("--auto-reply", "--ft8", "--max-qsos", "2"), 2)
    cq = run("--ft4", "--idle-cq", "--cq-period", "odd", "--max-qsos", "5")
    assert any("TX FT4 odd" in e["text"] and "CQ K0EDL OJ11" in e["text"] for e in cq)
    verify(cq, 5)
    start = time.monotonic()
    run("--seconds", "1", "--max-qsos", "0")
    assert time.monotonic() - start < 5
    with subprocess.Popen([*command, "--seconds", "0", "--max-qsos", "0"],
                          env=env, stdout=subprocess.PIPE, text=True) as process:
        try:
            for line in process.stdout:
                if json.loads(line)["text"].startswith("TX "):
                    break
            else:
                raise AssertionError("no loopback TX")
            process.send_signal(signal.SIGINT)
            assert process.wait(timeout=5) == 0
        finally:
            if process.poll() is None:
                process.kill()
    print("Time cap and Ctrl-C passed")
