#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
# ft4sim_mult is not distributed in the Windows WSJT-X 3.0.2 installer.
# Keep its small reference WAVs here so the same replay oracle runs on every OS.
# The simulator randomizes DT and noise; regeneration is not bit-identical.
data="$(cd "$(dirname "$0")" && pwd)"
sim="$(command -v ft4sim_mult)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
# ft4sim_mult reads fixed width rows; reported frequencies are input * 960/576.
printf 'File 1\n%34s%3d%5.1f%5d %-37s\nFile 2\n%34s%3d%5.1f%5d %-37s\n' \
    '' 25 0 900 'CQ K2ABC FN31' \
    '' 25 0 1200 'K2ABC W1XYZ -09' > messages.txt
"$sim" 1 2
cp 000000_000001.wav "$data/ft4-first.wav"
cp 000000_000002.wav "$data/ft4-second.wav"
