"""Run from repository root on Linux with numpy and rapidfuzz."""

import csv
import json
import os
import re
import subprocess
import sys
import wave
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from rapidfuzz.distance import Levenshtein as lev

RATE = 12000
OUT = Path("docs/cw-bench")
CQ = "CQ CQ CQ CQ DE IK 1 WNO"
MORSE = {
    s: code
    for code, s in re.findall(
        r'\("([.-]+)", "([^"]+)"\)',
        Path("crates/tdigi-core/src/cw/table.rs").read_text(),
    )
}
MORSE.update({"+": MORSE["<AR>"], "=": MORSE["<BT>"], "§": MORSE["<SK>"]})
TEXT = [
    "CQ TEST DE K1ABC 5NN 042 MA TU +",
    "W6XYZ/P DE G3ABC = RST 579 NAME ED §",
    "R 599 001 NY, QTH? 73 DE JA2XYZ +",
]
CONDITIONS = [
    "awgn",
    "farnsworth",
    "hand10",
    "hand20",
    "hand30",
    "speed",
    "bug",
    "qsb",
    "qrm",
    "qrn",
    "clicks",
    "drift",
]


def key(text, wpm, kind, rng):
    runs = []
    for i, ch in enumerate(text):
        if ch == " ":
            continue
        if i:
            runs.append((False, 7 if text[i - 1] == " " else 3))
        for j, mark in enumerate(MORSE[ch]):
            if j:
                runs.append((False, 1))
            runs.append((True, 1 if mark == "." else 3))
    pos = int(0.5 * RATE)
    marks = []
    for i, (on, units) in enumerate(runs):
        scale = 1
        if kind.startswith("hand"):
            jitter = int(kind[4:]) / 100
            scale = rng.uniform(1 - jitter, 1 + jitter)
        if kind == "speed":
            scale = 1 / (0.8 + 0.4 * i / (len(runs) - 1))
        if kind == "bug" and on and units == 3:
            scale = rng.uniform(1.2, 1.6)
        if kind == "farnsworth" and not on and units > 1:
            scale = (50 / 0.6 - 31) / 19
        end = pos + round(units * scale * RATE * 1.2 / wpm)
        if on:
            marks.append((pos, end))
        pos = end
    env = np.zeros(pos + 2 * RATE)
    ramp = np.sin(np.linspace(0, np.pi / 2, 60)) ** 2
    for start, end in marks:
        env[start:end] = 1
        if kind != "clicks":
            env[start : start + 60] = ramp
            env[end - 60 : end] = ramp[::-1]
    return env


def synth(kind, seed, wpm, snr, text):
    timing, noise, impulse = [np.random.default_rng([seed, wpm, i]) for i in range(3)]
    env = key(text, wpm, kind, timing)
    n = len(env)
    t = np.arange(n) / RATE
    hz = [538, 700, 872][seed % 3]
    phase = hz * t
    if kind == "drift":
        phase += 25 * t * t / t[-1]
    x = env * np.sin(2 * np.pi * phase)
    if kind == "qsb":
        x *= 0.55 + 0.45 * np.cos(2 * np.pi * t / 3.7 + seed)
    if kind == "qrm":
        other = key("DE N0QRM 599 K " * 6, wpm * 1.15, "", timing)[:n]
        x += 0.5 * other * np.sin(2 * np.pi * (hz + [100, 200, -300][seed]) * t)
    if kind == "qrn":
        for i in impulse.integers(0, n - 36, round(6 * t[-1])):
            x[i : i + 36] += 6 * impulse.standard_normal(36)
    sigma = np.sqrt(0.5 * 10 ** (-snr / 10) * (RATE / 2) / 2500)
    return 0.04 * (x + sigma * noise.standard_normal(n))


def transcript(truth, events):
    chars, times = [], []
    for end, s in events:
        for ch in (
            s.upper().replace("<AR>", "+").replace("<BT>", "=").replace("<SK>", "§")
        ):
            if ch.isspace():
                if not chars or chars[-1] == " ":
                    continue
                ch = " "
            chars.append(ch)
            times.append(end)
    got = "".join(chars).strip()
    first = ""
    for tag, _, _, start, stop in lev.opcodes(truth, got):
        if tag == "equal":
            index = next((i for i in range(start, stop) if got[i] != " "), None)
            if index is not None:
                first = round(times[index] * 1000 / RATE, 2)
                break
    return got, first


def score(truth, decoded):
    aliases = {"AR": "+", "BT": "=", "SK": "§"}
    normalized = " ".join(aliases.get(word, word) for word in decoded.split())
    edits = lev.distance(truth, normalized)
    word_edits = lev.distance(truth.split(), normalized.split())
    return {
        "normalized": normalized,
        "edits": edits,
        "chars": len(truth),
        "word_edits": word_edits,
        "words": len(truth.split()),
        "cer": round(edits / len(truth), 6) if truth else "",
        "word_accuracy": round(1 - word_edits / len(truth.split()), 6) if truth else "",
    }


def build():
    output = subprocess.check_output(
        [
            "cargo",
            "test",
            "--release",
            "-p",
            "tdigi-core",
            "--lib",
            "--no-run",
            "--message-format=json",
        ]
    )
    (binary,) = [
        j["executable"]
        for j in map(json.loads, output.splitlines())
        if j.get("executable")
    ]
    return binary


def run(case):
    kind, seed, wpm, snr, truth = case
    if kind == "real":
        label = "cq" if truth == CQ else truth
        with wave.open(str(OUT / (label + ".wav"))) as f:
            assert (f.getframerate(), f.getnchannels(), f.getsampwidth()) == (
                RATE,
                1,
                2,
            )
            x = np.frombuffer(f.readframes(f.getnframes()), "<i2") / 32768
    elif kind == "noise":
        x = np.random.default_rng(seed).normal(0, 0.04, RATE * 30)
    else:
        x = synth(*case)
    env = os.environ.copy()
    env.pop("VAIL_FIRST", None)
    if (seed + wpm + int(snr or 0)) % 2:
        env["VAIL_FIRST"] = "1"
    raw = subprocess.check_output(
        [BINARY, "--exact", "cw::shootout::compare", "--ignored", "--nocapture"],
        input=x.astype("<f4").tobytes(),
        env=env,
    )
    rows = []
    for line in raw.splitlines():
        if not line.startswith(b"RESULT "):
            continue
        name, front, rx, events, flush = json.loads(line[7:])
        got, first = transcript(truth, events)
        sec = len(x) / RATE
        rows.append(
            dict(
                condition=kind,
                seed=seed,
                wpm=wpm,
                snr=snr,
                decoder=name,
                seconds=round(sec, 6),
                truth=truth,
                decoded=got,
                **score(truth, got),
                first_ms=first,
                eof_events=flush,
                usb_ns=front,
                decoder_ns=rx,
            )
        )
    assert {r["decoder"] for r in rows} == {"cw", "vail"} and len(rows) == 2
    return sorted(rows, key=lambda r: r["decoder"])


if __name__ == "__main__":
    BINARY = build()
    cases = [
        (k, s, w, d, txt)
        for k in CONDITIONS
        for s, txt in enumerate(TEXT)
        for w in (5, 12, 20, 25, 30, 40)
        for d in range(20, -11, -5)
    ]
    controls = [
        ("repeat", seed, w, d, TEXT[1])
        for seed in (4, 7)
        for w in (5, 12, 20, 25, 30, 40)
        for d in range(20, -11, -5)
    ]
    controls += [("noise", i, 0, "", "") for i in range(10)]
    groups = []
    for seed in range(3):
        rng = np.random.default_rng(100 + seed)
        text = " ".join(
            "".join(rng.choice(list("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"), 5))
            for _ in range(6)
        )
        groups.extend(
            ("groups", seed, w, d, text) for w in (20, 30) for d in (10, 0, -5, -10)
        )
    cases += controls + groups
    cases += [
        (
            "real",
            i,
            {"cq": 27, "OK1SP": 24}.get(p.stem, 22),
            "",
            CQ if p.stem == "cq" else p.stem,
        )
        for i, p in enumerate(sorted(OUT.glob("*.wav")))
    ]
    if "--groups" in sys.argv:
        cases = groups
    if "--controls" in sys.argv:
        cases = controls
    if "--real" in sys.argv:
        cases = [c for c in cases if c[0] == "real"]
    with ThreadPoolExecutor(3) as pool:
        for i, rows in enumerate(pool.map(run, cases)):
            if not i:
                writer = csv.DictWriter(sys.stdout, rows[0], lineterminator="\n")
                writer.writeheader()
            writer.writerows(rows)
            sys.stdout.flush()
