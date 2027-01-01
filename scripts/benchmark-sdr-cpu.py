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


def stream(listener, rate, connected, ready, stop):
    with listener:
        conn, _ = listener.accept()
        connected.append(time.monotonic())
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
    if args.seconds <= 15:
        parser.error("--seconds must exceed the 10 s warmup and 5 s cooldown")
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
    connected = []
    worker = threading.Thread(target=stream, args=(listener, args.rate, connected, ready, stop), daemon=True)
    worker.start()
    with tempfile.TemporaryDirectory(prefix="tdigi-bench-") as work:
        runtime = Path(work) / "runtime"
        runtime.mkdir(mode=0o700)
        env = dict(os.environ, GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1",
                   WEBKIT_DISABLE_DMABUF_RENDERER="1", XDG_RUNTIME_DIR=str(runtime),
                   XDG_CACHE_HOME=work, XDG_CONFIG_HOME=work, XDG_DATA_HOME=work)
        command = [str(Path(args.app).resolve()), "--smoke-report", str(report),
                   "--smoke-perf-endpoint", endpoint, "--smoke-perf-seconds", str(args.seconds),
                   "--smoke-perf-rate", str(args.rate)]
        launch = time.monotonic()
        process = subprocess.Popen(command, cwd=work, env=env)
        try:
            if not ready.wait(30):
                raise RuntimeError("desktop did not connect to rtl_tcp source")
            started = time.monotonic()
            measurements = {}
            offsets = sorted({0, 10, args.seconds - 5, *range(60, args.seconds, 60)})
            memory = []
            for offset in offsets:
                while time.monotonic() - started < offset and process.poll() is None:
                    time.sleep(.1)
                if process.poll() is not None:
                    raise RuntimeError("desktop exited during CPU window")
                now = time.monotonic()
                tree = sample_tree(process.pid)
                if offset in (10, args.seconds - 5):
                    measurements[offset] = (now, tree)
                rss, anonymous = {}, {}
                for pid, (_, name) in tree.items():
                    group = "Rust desktop" if pid == process.pid else name
                    try:
                        status = Path(f"/proc/{pid}/status").read_text()
                    except (FileNotFoundError, ProcessLookupError):
                        continue
                    for line in status.splitlines():
                        for label, totals in (("VmRSS:", rss), ("RssAnon:", anonymous)):
                            if line.startswith(label):
                                totals[group] = totals.get(group, 0) + int(line.split()[1])
                memory.append({"seconds": round(now - started, 3), "rssKiB": rss,
                               "anonymousKiB": anonymous})
                print(json.dumps(memory[-1]), flush=True)
                if offset == 10:
                    subprocess.run(["import", "-window", "root", str(screenshot)], check=True, timeout=15)
            deadline = started + args.seconds + 30
            while not report.exists() and process.poll() is None and time.monotonic() < deadline:
                time.sleep(.1)
            if not report.exists():
                raise RuntimeError("desktop did not write the performance report")
            # The report precedes normal shutdown. Let the desktop close its
            # decoder and WebKit processes before removing their temporary profile.
            if process.wait(timeout=15):
                raise RuntimeError(f"desktop exited with status {process.returncode}")
            before, after = measurements[10], measurements[args.seconds - 5]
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
                      "launchToConnectMs": (connected[0] - launch) * 1000,
                      "memory": memory, "counters": observation["state"]["counters"],
                      "capturedSamples": observation["state"]["counters"]["capturedSamples"],
                      "spectrumPayloadBytes": len(json.dumps(observation["state"]["spectrum"], separators=(",", ":"))),
                      "performance": observation.get("performance")}
            (out / "benchmark.json").write_text(json.dumps(result, indent=2) + "\n")
            report.unlink()
            print(json.dumps({k: v for k, v in result.items() if k != "memory"}, indent=2))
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
