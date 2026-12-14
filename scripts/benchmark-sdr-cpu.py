#!/usr/bin/env python3
"""Measure a desktop build against a paced, continuous 2.048 MS/s rtl_tcp source.

Run under xvfb-run and dbus-run-session. Only the process tree started here is sampled.
"""

import argparse
import json
import math
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time


def sample_tree(root):
    processes = {}
    for entry in Path("/proc").glob("[0-9]*"):
        try:
            stat = (entry / "stat").read_text().rsplit(")", 1)[1].split()
            processes[int(entry.name)] = (int(stat[1]), int(stat[11]) + int(stat[12]),
                                           (entry / "comm").read_text().strip())
        except (OSError, ValueError, IndexError):
            continue
    family = {root}
    while True:
        children = {pid for pid, (parent, _, _) in processes.items() if parent in family}
        if children <= family:
            break
        family |= children
    return {pid: (ticks, name) for pid, (_, ticks, name) in processes.items() if pid in family}


def stream(listener, rate, ready, stop):
    with listener:
        conn, _ = listener.accept()
        with conn:
            conn.sendall(b"RTL0" + bytes(8))
            conn.settimeout(.1)
            while not stop.is_set():
                try:
                    if not conn.recv(1024):
                        return
                except socket.timeout:
                    break
            block_samples = 8192
            payload = bytearray(block_samples * 2)
            noise = 0x12345678
            for n in range(block_samples):
                noise = (1664525 * noise + 1013904223) & 0xffffffff
                random = ((noise >> 16) / 65535 - .5) * .12
                a = math.tau * 24000 * n / rate
                b = math.tau * 56000 * n / rate
                i = .20 * math.cos(a) + .12 * math.cos(b) + random
                q = .20 * math.sin(a) + .12 * math.sin(b) + random
                payload[2*n] = max(0, min(255, round(127.5 + 127.5*i)))
                payload[2*n+1] = max(0, min(255, round(127.5 + 127.5*q)))
            conn.settimeout(None)
            deadline = time.monotonic()
            ready.set()
            try:
                while not stop.is_set():
                    conn.sendall(payload)
                    deadline += block_samples / rate
                    stop.wait(max(0, deadline - time.monotonic()))
            except (BrokenPipeError, ConnectionResetError):
                pass


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--app", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--seconds", type=int, default=60)
    parser.add_argument("--rate", type=int, default=2048000)
    args = parser.parse_args()
    out = Path(args.out).resolve()
    out.mkdir(parents=True, exist_ok=True)
    report = out / "report.json"
    screenshot = out / "waterfall.png"
    report.unlink(missing_ok=True)
    screenshot.unlink(missing_ok=True)
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(1)
    endpoint = f"127.0.0.1:{listener.getsockname()[1]}"
    ready, stop = threading.Event(), threading.Event()
    worker = threading.Thread(target=stream, args=(listener, args.rate, ready, stop), daemon=True)
    worker.start()
    with tempfile.TemporaryDirectory(prefix="tdigi-bench-") as work:
        runtime = Path(work) / "runtime"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1",
                   WEBKIT_DISABLE_DMABUF_RENDERER="1", XDG_RUNTIME_DIR=str(runtime))
        command = [str(Path(args.app).resolve()), "--smoke-report", str(report),
                   "--smoke-perf-endpoint", endpoint, "--smoke-perf-seconds", str(args.seconds),
                   "--smoke-perf-rate", str(args.rate)]
        process = subprocess.Popen(command, cwd=work, env=env)
        try:
            assert ready.wait(30), "desktop did not connect to rtl_tcp source"
            started = time.monotonic()
            measurements = {}
            for label, offset in (("start", 10), ("end", args.seconds - 5)):
                while time.monotonic() - started < offset and process.poll() is None:
                    time.sleep(.1)
                assert process.poll() is None, "desktop exited during CPU window"
                measurements[label] = (time.monotonic(), sample_tree(process.pid))
                if label == "start":
                    subprocess.run(["import", "-window", "root", str(screenshot)], check=True, timeout=15)
            deadline = started + args.seconds + 30
            while not report.exists() and process.poll() is None and time.monotonic() < deadline:
                time.sleep(.1)
            assert report.exists(), "desktop did not write the performance report"
            before, after = measurements["start"], measurements["end"]
            duration = after[0] - before[0]
            hz = os.sysconf("SC_CLK_TCK")
            cpu = {}
            for pid, (ticks, name) in after[1].items():
                if pid not in before[1]:
                    continue
                group = "Rust desktop" if pid == process.pid else name
                cpu[group] = cpu.get(group, 0) + 100 * (ticks - before[1][pid][0]) / hz / duration
            observation = json.loads(report.read_text())
            result = {"rateHz": args.rate, "seconds": duration, "cpuPercent": cpu,
                      "capturedSamples": observation["state"]["counters"]["capturedSamples"],
                      "spectrumPayloadBytes": len(json.dumps(observation["state"]["spectrum"], separators=(",", ":"))),
                      "performance": observation.get("performance")}
            (out / "benchmark.json").write_text(json.dumps(result, indent=2) + "\n")
            report.unlink()
            print(json.dumps(result, indent=2))
        finally:
            stop.set()
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    main()
