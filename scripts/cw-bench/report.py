"""Validate the paired CSV and print Markdown tables."""

import csv
import sys
from statistics import median

from rapidfuzz.distance import Levenshtein as lev
from run import CONDITIONS, score

with open(sys.argv[1]) as f:
    rows = list(csv.DictReader(f))
pairs = list(zip(rows[::2], rows[1::2], strict=True))
seen = set()
for a, b in pairs:
    assert (a["decoder"], b["decoder"]) == ("cw", "vail")
    key = tuple(a[k] for k in ("condition", "seed", "wpm", "snr"))
    assert key not in seen
    seen.add(key)
    for k in ("condition", "seed", "wpm", "snr", "truth", "seconds", "usb_ns"):
        assert a[k] == b[k]
    for r in (a, b):
        assert all(str(v) == r[k] for k, v in score(r["truth"], r["decoded"]).items())
        assert (
            not r["first_ms"]
            or 0 < float(r["first_ms"]) <= 1000 * float(r["seconds"]) + 0.01
        )


def total(data, col):
    return sum(float(r[col]) for r in data)


def cer(data):
    return 100 * total(data, "edits") / total(data, "chars")


def word(data):
    return 100 * (1 - total(data, "word_edits") / total(data, "words"))


def first(data):
    times = [float(r["first_ms"]) for r in data if r["first_ms"]]
    return f"{median(times) / 1000:.2f}" if times else "∅"


def table(header):
    print("\n| " + header + " |")
    print("|" + "---|" * (1 + header.count("|")))


def row(label, group):
    sides = list(zip(*group))
    common = [p for p in group if all(r["first_ms"] for r in p)]
    wins = [
        sum(int(p[i]["edits"]) < int(p[1 - i]["edits"]) for p in group) for i in (0, 1)
    ]
    print(
        f"| {label} | {len(group)} | "
        + " | ".join(
            [" / ".join(f"{fn(d):.1f}" for d in sides) for fn in (cer, word)]
            + [
                " / ".join(first(d) for d in zip(*common)) or "∅",
                " / ".join(str(sum(not r["first_ms"] for r in d)) for d in sides),
                f"{wins[0]} / {wins[1]} / {len(group) - sum(wins)}",
            ]
        )
        + " |"
    )


def subset(data, field, val):
    return [p for p in data if p[0][field] == str(val)]


main = [p for p in pairs if p[0]["condition"] in CONDITIONS]
real = subset(pairs, "condition", "real")
base = subset(main, "condition", "awgn")
snrs = list(range(20, -11, -5))
speeds = (5, 12, 20, 25, 30, 40)
assert len(main) == 1512 and len(real) >= 7 and len(pairs) == 1630 + len(real)
for label, group in [
    ("Keyed signal plus Gaussian noise (AWGN)", base),
    ("All synthetic conditions", main),
]:
    print("\n### " + label)
    table("WPM | " + " | ".join(f"{d:+} dB" for d in snrs))
    for w in speeds:
        print(
            f"| {w} | "
            + " | ".join(
                " / ".join(
                    f"{cer(side):.1f}"
                    for side in zip(*subset(subset(group, "wpm", w), "snr", d))
                )
                for d in snrs
            )
            + " |"
        )

print("\n### Conditions and signal levels")
header = "Clips | N | CER % | Word accuracy % | Paired first (s) | No match | Lower CER N / V / tie"
table(header)
row("Synthetic", main)
for k in CONDITIONS:
    row(k, subset(main, "condition", k))
row("Random groups", subset(pairs, "condition", "groups"))
row(
    "Matched QSO baseline",
    [
        p
        for p in base
        if p[0]["wpm"] in ("20", "30") and p[0]["snr"] in ("10", "0", "-5", "-10")
    ],
)
row("Real", real)
row("Beacons only", subset(real, "wpm", 22))
for d in snrs:
    row(f"{d:+} dB, all", subset(main, "snr", d))
print("\n### Sensitivity checks")
table(header)
for label, cases in [("AWGN", base), ("All", main)]:
    row(label + " +5 to +20", [p for p in cases if int(p[0]["snr"]) > 0])
    row(label + " −5 and −10", [p for p in cases if int(p[0]["snr"]) < 0])
for seed, offset in enumerate(["+100", "+200", "−300"]):
    row(f"QRM {offset} Hz", subset(subset(main, "condition", "qrm"), "seed", seed))
literal = [
    100
    * sum(lev.distance(r["truth"], r["decoded"]) for r in side)
    / total(side, "chars")
    for side in zip(*main)
]
print(
    f"\nBefore accepting bare prosign aliases, synthetic CER was {literal[0]:.1f}% / {literal[1]:.1f}%."
)
print("\n### Spread across seeds")
table(header)
for i in range(3):
    row(f"Main seed {i}", subset(main, "seed", i))
for i in (1, 4, 7):
    row(
        f"Fixed text AWGN seed {i}",
        subset(base + subset(pairs, "condition", "repeat"), "seed", i),
    )
print("\n### CPU and latency")
table(
    "Set | Decoder | USB ms/s | Decoder ms/s | Total ms/s | First (s), any match | Empty clips"
)
for name, group in [
    ("Synthetic", main),
    ("Real", real),
    ("Noise", subset(pairs, "condition", "noise")),
]:
    for side in zip(*group):
        usb, rx = [
            total(side, k) / total(side, "seconds") / 1e6
            for k in ("usb_ns", "decoder_ns")
        ]
        print(
            f"| {name} | {side[0]['decoder']} | {usb:.2f} | {rx:.2f} | {usb + rx:.2f} | {first(side)} | {sum(not r['decoded'] for r in side)} |"
        )
print("\n### Off-air copy")
table("Real reference | Native output | Vail output | CER % | First (s)")
for a, b in real:
    print(
        f"| {a['truth']} | {a['decoded'] or '∅'} | {b['decoded'] or '∅'} | {cer([a]):.1f} / {cer([b]):.1f} | {first([a])} / {first([b])} |"
    )
