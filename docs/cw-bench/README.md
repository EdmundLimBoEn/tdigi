# CW slice comparison on PR #303

**Keep Vail as an option and retain native as the default for now.**
Vail is clearly better for weak signals and difficult timing in this benchmark.
Native gives quicker copy at lower CPU cost on strong signals. Seven off-air
excerpts from one receiver support offering Vail, but provide little evidence
about long sessions, different bands or following a particular operator in a pileup.

Across 1,512 paired synthetic clips, Vail won 887, native won 105 and 520 tied.
Native / Vail CER was **43.5% / 4.4%**, ranging across seeds from 42.4–45.6%
and 2.9–5.4% respectively. Off-air CER was **34% / 20%**. The price was
**9.83 / 22.28 CPU ms per second** including USB and **1.46 / 1.92 s**
median time to first correct character on mutually successful synthetic clips.
On the fixed-text AWGN repeat, CER stayed within 28.9–29.0% / 1.2–1.7%.


[Harness](../../scripts/cw-bench/run.py) · [Slice driver](../../crates/tdigi-core/src/cw/shootout.rs) · [Per-clip data](results.csv) · [Reproduction](#how-to-reproduce)

## What changed the outcome

- **Weak signals** drove much of the gap. With standard timing, native printed
  nothing on all 36 clips at −5 and −10 dB. Vail scored 3.1% CER there.
  The gap persisted on random groups. This comparison includes the shipped native
  squelch, so it measures user-visible copy and cannot isolate the timing algorithm.
  Both engines stayed silent through five minutes of Gaussian noise alone.
- **Strong signals** favored native for immediate copy. From +5 through +20 dB
  with standard timing, native made zero edits. Vail sometimes added a leading T
  at 5 WPM, for example `TW6XYZ/P`. At 40 WPM, +20 dB and 30% jitter, native
  printed `G3IBC 4` for `G3ABC =` while Vail copied the exchange correctly.
- **Spacing and noise** exposed different failure modes. Native inserted spaces
  between individual letters at Farnsworth spacing. Its 91.5% QRN error is for
  the severe burst model below. Fading challenged both. At 20 WPM and +10 dB
  under QSB, native reduced `K1ABC 5NN 042` to `ABD SNN 2`, while Vail
  printed `K 1ABC 5NN 04 2`. Both lose words despite the difference in CER.
- **Nearby signals** were mixed. At +100 Hz Vail won every trial. With a +200 Hz
  competitor at 20 WPM and +20 dB, native copied `W6XYZ/P` while Vail started
  `DE6XYZ/P`. Native won more individual clips at both wider separations, while
  its weak-signal omissions cost more edits overall. Offset, pitch and text
  varied together, so this does not establish a precise separation threshold.
- **Off air**, Vail copied four complete clips and native three. Both copied only
  two of five beacon IDs exactly. Vail's partial weak calls earned character
  credit but none was a correct ID. The CQ excerpt contributes 23 of 50 real
  characters. Neither that one long success nor the small real sample warrants
  a default change.

## Reading the tables

Pairs are **native / Vail**. Lower CER and first-character latency are better.
The two WPM grids show CER in percent with three and 36 clips per cell respectively.
Word accuracy includes insertion penalties, so it can fall below zero.
N / V / tie counts paired clips by lower edit count.

### Keyed signal plus Gaussian noise (AWGN)

| WPM | +20 dB | +15 dB | +10 dB | +5 dB | +0 dB | -5 dB | -10 dB |
|---|---|---|---|---|---|---|---|
| 5 | 0.0 / 2.0 | 0.0 / 2.0 | 0.0 / 2.0 | 0.0 / 2.0 | 5.0 / 2.0 | 100.0 / 2.0 | 100.0 / 2.0 |
| 12 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 4.0 / 0.0 | 100.0 / 0.0 | 100.0 / 2.0 |
| 20 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 2.0 / 0.0 | 100.0 / 0.0 | 100.0 / 0.0 |
| 25 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 1.0 / 0.0 | 100.0 / 0.0 | 100.0 / 5.0 |
| 30 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 100.0 / 0.0 | 100.0 / 9.9 |
| 40 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 0.0 / 0.0 | 2.0 / 0.0 | 100.0 / 1.0 | 100.0 / 14.9 |

### All synthetic conditions

| WPM | +20 dB | +15 dB | +10 dB | +5 dB | +0 dB | -5 dB | -10 dB |
|---|---|---|---|---|---|---|---|
| 5 | 40.3 / 4.9 | 41.6 / 4.7 | 42.7 / 5.2 | 44.6 / 5.6 | 46.9 / 4.6 | 100.0 / 9.1 | 100.0 / 34.8 |
| 12 | 20.9 / 0.6 | 21.6 / 0.9 | 20.9 / 0.8 | 22.2 / 1.4 | 25.7 / 2.5 | 100.0 / 3.7 | 100.0 / 6.3 |
| 20 | 15.7 / 0.6 | 15.7 / 0.7 | 16.3 / 0.9 | 17.2 / 1.2 | 19.3 / 2.2 | 100.0 / 3.4 | 100.0 / 7.2 |
| 25 | 13.5 / 0.7 | 13.8 / 0.7 | 14.1 / 1.0 | 15.5 / 1.7 | 19.6 / 2.3 | 100.0 / 4.6 | 100.0 / 10.6 |
| 30 | 12.5 / 0.7 | 12.8 / 0.5 | 13.7 / 0.6 | 14.8 / 1.6 | 17.7 / 2.6 | 100.0 / 3.6 | 100.0 / 14.9 |
| 40 | 11.2 / 0.5 | 11.4 / 0.7 | 12.1 / 3.0 | 13.9 / 1.9 | 18.2 / 2.9 | 100.0 / 5.3 | 100.0 / 21.5 |

### Conditions and signal levels

| Clips | N | CER % | Word accuracy % | Paired first (s) | No match | Lower CER N / V / tie |
|---|---|---|---|---|---|---|
| Synthetic | 1512 | 43.5 / 4.4 | 37.0 / 90.6 | 1.46 / 1.92 | 433 / 0 | 105 / 887 / 520 |
| awgn | 126 | 28.9 / 1.1 | 70.5 / 96.8 | 1.31 / 1.89 | 36 / 0 | 9 / 45 / 72 |
| farnsworth | 126 | 64.6 / 1.5 | -118.2 / 95.9 | 1.58 / 1.95 | 36 / 0 | 0 / 126 / 0 |
| hand10 | 126 | 29.0 / 3.7 | 69.9 / 95.1 | 1.31 / 1.89 | 36 / 0 | 9 / 46 / 71 |
| hand20 | 126 | 29.6 / 2.2 | 67.8 / 95.4 | 1.31 / 1.89 | 36 / 0 | 6 / 50 / 70 |
| hand30 | 126 | 35.6 / 3.6 | 52.0 / 89.4 | 1.36 / 1.89 | 36 / 0 | 5 / 99 / 22 |
| speed | 126 | 30.8 / 3.2 | 67.7 / 95.8 | 1.50 / 2.06 | 36 / 0 | 3 / 53 / 70 |
| bug | 126 | 37.9 / 1.0 | 58.9 / 97.2 | 1.48 / 2.02 | 36 / 0 | 0 / 56 / 70 |
| qsb | 126 | 66.7 / 25.3 | 6.3 / 45.0 | 2.83 / 2.02 | 36 / 0 | 2 / 124 / 0 |
| qrm | 126 | 49.2 / 6.8 | 45.9 / 86.7 | 1.46 / 2.34 | 37 / 0 | 54 / 70 / 2 |
| qrn | 126 | 91.5 / 1.6 | -16.9 / 96.2 | 2.25 / 1.89 | 36 / 0 | 0 / 126 / 0 |
| clicks | 126 | 28.9 / 1.1 | 70.5 / 96.8 | 1.31 / 1.89 | 36 / 0 | 9 / 45 / 72 |
| drift | 126 | 29.1 / 1.3 | 69.8 / 96.6 | 1.34 / 1.76 | 36 / 0 | 8 / 47 / 71 |
| Random groups | 24 | 50.2 / 2.0 | 48.6 / 88.9 | 1.32 / 1.97 | 12 / 0 | 0 / 14 / 10 |
| Matched QSO baseline | 24 | 50.2 / 1.2 | 49.1 / 96.8 | 1.25 / 1.85 | 12 / 0 | 0 / 14 / 10 |
| Real | 7 | 34.0 / 20.0 | 71.4 / 78.6 | 1.28 / 1.84 | 3 / 0 | 0 / 4 / 3 |
| Beacons only | 5 | 63.6 / 45.5 | 40.0 / 40.0 | 1.33 / 1.84 | 3 / 0 | 0 / 3 / 2 |
| +20 dB, all | 216 | 19.0 / 1.3 | 54.2 / 95.7 | 1.36 / 1.92 | 0 / 0 | 22 / 79 / 115 |
| +15 dB, all | 216 | 19.5 / 1.4 | 53.7 / 95.5 | 1.41 / 1.92 | 0 / 0 | 22 / 79 / 115 |
| +10 dB, all | 216 | 20.0 / 1.9 | 53.7 / 94.5 | 1.46 / 1.92 | 1 / 0 | 24 / 78 / 114 |
| +5 dB, all | 216 | 21.4 / 2.2 | 51.4 / 94.0 | 1.46 / 1.98 | 0 / 0 | 23 / 80 / 113 |
| +0 dB, all | 216 | 24.6 / 2.9 | 46.2 / 92.9 | 1.48 / 1.98 | 0 / 0 | 9 / 144 / 63 |
| -5 dB, all | 216 | 100.0 / 5.0 | 0.0 / 89.7 | ∅ | 216 / 0 | 0 / 216 / 0 |
| -10 dB, all | 216 | 100.0 / 15.9 | 0.0 / 71.8 | ∅ | 216 / 0 | 5 / 211 / 0 |

### Sensitivity checks

| Clips | N | CER % | Word accuracy % | Paired first (s) | No match | Lower CER N / V / tie |
|---|---|---|---|---|---|---|
| AWGN +5 to +20 | 72 | 0.0 / 0.3 | 100.0 / 98.8 | 1.31 / 1.89 | 0 / 0 | 8 / 0 / 64 |
| AWGN −5 and −10 | 36 | 100.0 / 3.1 | 0.0 / 92.0 | ∅ | 36 / 0 | 0 / 36 / 0 |
| All +5 to +20 | 864 | 20.0 / 1.7 | 53.2 / 94.9 | 1.44 / 1.92 | 1 / 0 | 91 / 316 / 457 |
| All −5 and −10 | 432 | 100.0 / 10.4 | 0.0 / 80.7 | ∅ | 432 / 0 | 5 / 427 / 0 |
| QRM +100 Hz | 42 | 91.2 / 6.7 | 0.8 / 87.6 | 1.36 / 1.98 | 13 / 0 | 0 / 42 / 0 |
| QRM +200 Hz | 42 | 29.2 / 7.4 | 69.6 / 84.9 | 1.37 / 2.46 | 12 / 0 | 28 / 13 / 1 |
| QRM −300 Hz | 42 | 30.2 / 6.3 | 67.5 / 87.6 | 1.46 / 2.48 | 12 / 0 | 26 / 15 / 1 |

Before accepting bare prosign aliases, synthetic CER was 43.5% / 10.0%.

### Spread across seeds

| Clips | N | CER % | Word accuracy % | Paired first (s) | No match | Lower CER N / V / tie |
|---|---|---|---|---|---|---|
| Main seed 0 | 504 | 45.6 / 2.9 | 35.0 / 93.2 | 1.34 / 1.90 | 145 / 0 | 5 / 316 / 183 |
| Main seed 1 | 504 | 42.4 / 4.7 | 37.0 / 89.2 | 1.46 / 2.02 | 144 / 0 | 49 / 279 / 176 |
| Main seed 2 | 504 | 42.6 / 5.4 | 39.1 / 89.3 | 1.46 / 1.98 | 144 / 0 | 51 / 292 / 161 |
| Fixed text AWGN seed 1 | 42 | 28.9 / 1.7 | 70.4 / 95.2 | 1.37 / 1.95 | 12 / 0 | 4 / 14 / 24 |
| Fixed text AWGN seed 4 | 42 | 29.0 / 1.7 | 69.8 / 96.0 | 1.46 / 1.95 | 12 / 0 | 4 / 17 / 21 |
| Fixed text AWGN seed 7 | 42 | 29.0 / 1.2 | 69.8 / 95.5 | 1.37 / 1.95 | 12 / 0 | 4 / 15 / 23 |

### CPU and latency

| Set | Decoder | USB ms/s | Decoder ms/s | Total ms/s | First (s), any match | Empty clips |
|---|---|---|---|---|---|---|
| Synthetic | cw | 8.92 | 0.91 | 9.83 | 1.46 | 432 |
| Synthetic | vail | 8.92 | 13.36 | 22.28 | 1.98 | 0 |
| Real | cw | 12.29 | 1.17 | 13.46 | 1.28 | 3 |
| Real | vail | 12.29 | 24.86 | 37.15 | 1.88 | 0 |
| Noise | cw | 14.10 | 0.77 | 14.87 | ∅ | 10 |
| Noise | vail | 14.10 | 18.17 | 32.28 | ∅ | 10 |

### Off-air copy

| Real reference | Native output | Vail output | CER % | First (s) |
|---|---|---|---|---|
| CS3B | CS3B | CS3B | 0.0 / 0.0 | 1.28 / 1.84 |
| OH2B | OH2B | OH2B | 0.0 / 0.0 | 1.38 / 1.84 |
| OK1SP | OV1EA | OK1SP | 60.0 / 0.0 | 1.28 / 1.76 |
| RR9O | ∅ | RIE9O | 100.0 / 50.0 | ∅ / 1.88 |
| VK6RBP | ∅ | TBU6RD | 100.0 / 83.3 | ∅ / 3.16 |
| ZL6B | ∅ | LZD | 100.0 / 75.0 | ∅ / 2.50 |
| CQ CQ CQ CQ DE IK 1 WNO | CQ CQ CQ CQ DE IK 1 WNO | CQ CQ CQ CQ DE IK 1 WNO | 0.0 / 0.0 | 1.16 / 1.94 |

## How to reproduce

Run from the repository root on x86-64 Linux. This run used the PR #303 implementation at
`36b70458f0868edbb1d94a9d622d444f65e0ae85`, rustc 1.100.1, CPython 3.11.15 and an
i7-10510U. The seven scored WAVs are here. No receiver connection is needed for replay.

```sh
export CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared"
uv venv /tmp/tdigi-cw --python 3.11
. /tmp/tdigi-cw/bin/activate
uv pip install numpy==2.4.6 rapidfuzz==4.1.0
python scripts/cw-bench/test_bench.py
python scripts/cw-bench/run.py > /tmp/results.csv
python scripts/cw-bench/report.py /tmp/results.csv
```

[CSV](results.csv) has one row per decoder per clip. The harness also accepts
`--real`, `--groups` or `--controls` for subsets. The report validates the full set.
To add a beacon, put a mono 12 kHz signed 16-bit PCM WAV here named for
the expected call (for example `K1ABC.wav`). New clips default to 22 WPM.
Set a different speed or a longer transcript in the real cases in `run.py`.
Record the source and permission to redistribute alongside the clips.
The Rust driver is an ignored test to access private production APIs without adding a
shipping entry point. Each clip uses a fresh release test process. Mono 12 kHz f32
becomes I = 2 × mono, Q = 0 to compensate for rejection of the negative frequency image.
One production `UsbSlice` at zero offset receives 240-sample blocks and drains at EOF.
Each production `CwReceiver` receives an identical copy of every output block,
then `finish_replay`, just as in the continuous worker. Order alternates by case.
No oracle pitch, timing hints, decoder tuning or corrections to emitted text.

CPU uses Linux thread CPU time, summed and divided by total audio seconds.
Each slice total includes the common USB stage once and receiver creation, processing,
event collection, flush and drop. Excludes input generation, copying the common feed,
process launch, queues, UI, radio transport and scoring. Three clips could run concurrently
on a shared host. Treat costs as approximate, especially the short off-air samples.
10 ms/s is 1% of one logical CPU. A live wideband front end may cost more.

## Scoring

- Uppercase and collapse whitespace, keeping word boundaries and punctuation.
  `+`, `=` and `§` represent AR, BT and SK as single keyed symbols.
  The decoded column maps bracketed prosigns. The normalized column also accepts
  either engine's standalone AR, BT or SK spelling. That choice can forgive a split
  prosign. The references contain no such literal two-letter words.
- CER = total Levenshtein edits / reference characters. Word accuracy =
  1 − total word Levenshtein edits / reference words. Insertions count fully,
  so splitting nearly every letter into a word can yield negative accuracy.
  Empty copy costs all reference symbols. Noise-only controls have no denominator.
- First correct character is the end of the input block that released the first
  aligned matching non-space character, measured from clip start, including 0.5 s
  lead-in and USB delay. Use RapidFuzz's minimum-edit alignment before accepting
  bare two-letter aliases so a future letter cannot complete a timed match.
  EOF emissions count at clip duration. Resolution is 20 ms except at EOF.
  This measures streaming availability, independent of backdated timestamps.
  A chance match is possible. A missing match is blank in CSV and ∅ in tables.
  Paired medians use only clips where both had a match. The CPU table also gives
  medians over each receiver's own successful subset.

## Synthetic corpus

Each of 12 conditions crosses six character speeds, seven noise levels and three
seed/text/pitch combinations (538, 700, 872 Hz). A dit is 1.2/WPM seconds. Use
1/3-unit marks, 1/3/7-unit gaps, 5 ms raised-cosine edges and two seconds of
trailing background. Ground truth is in every CSV row. Signal peak is 0.04.
SNR references full key-down power before impairments against white noise in
2500 Hz. For real 12 kHz input the variance is
`(0.04² / 2) × (6000 / 2500) × 10^(−SNR/10)`. An FFT test checks the residual.
Conditions reuse underlying noise at a given seed and speed, scaling it across SNRs.

| Condition | Change to keyed signal plus Gaussian noise |
|---|---|
| awgn | Standard timing |
| farnsworth | 60% effective PARIS speed by stretching character and word spaces |
| hand10/20/30 | Independent uniform ±10%, ±20% or ±30% on every mark and gap |
| speed | Speed ramps from 80% to 120% over successive runs |
| bug | Dah duration independently multiplied by 1.2–1.6 |
| qsb | Sinusoidal amplitude 0.1–1.0 over 3.7 s with seed-dependent phase |
| qrm | Competing DE N0QRM 599 K at 115% speed, −6 dB, +100/+200/−300 Hz respectively |
| qrn | Six random 3 ms Gaussian bursts per second on average, RMS six times carrier peak |
| clicks | Hard switching without edge shaping |
| drift | Linear +50 Hz sweep over the clip |

The main seeds vary pitch and content together. The separate AWGN repeats hold
the W6XYZ/P message and 700 Hz fixed and vary only noise (seeds 1, 4, 7).
The random-group check uses six groups of five random letters/digits at 20 and
30 WPM at +10, 0, −5 and −10 dB with matching baseline cases. Ten 30 s noise
controls use independent Gaussian noise of RMS 0.04. Extra checks are excluded
from the main average. The grid weights rare extremes equally with routine copy.
Seed ranges describe this sample only. Reused text and noise make cells correlated.

## Real recordings and labels

Both recordings were receive-only from the public Wessex KiwiSDR
(`wessex.zapto.org:8073`, southern England) on 2027-01-02 UTC using
[kiwirecorder](https://github.com/jks-prv/kiwiclient/tree/0ceb35e35dd58c23f866409e7e0e256cee25d851),
USB 250–2900 Hz. Times are recorder host times. The WAV header reported
11999 Hz, treated as nominal 12000 Hz (0.0083% difference). Both extraction
scripts keep 0.5 s before the first mark and 0.15 s after the ID, then append
two seconds of silence. The CSV leaves real SNR blank.

1. **14.100 MHz**, dial 14099.3 kHz, 10:35:47 UTC, 192 s.
   [NCDXF/IARU schedule](https://www.ncdxf.org/beacon/) and
   [station order](https://www.ncdxf.org/beacon/BeaconClock.js) supply 22 WPM calls.
   `beacons.py` checks all 18 scheduled slots against the expected keyed envelope
   independent of either decoder. It searches ±1 s and 680–720 Hz in 5 Hz steps
   with 30 ms coherent windows. Keep correlation ≥0.45 and timing within 150 ms
   of the observed −180 ms offset. This exploratory cutoff separates five
   detections from 13 slots at ≤0.285. The weak IDs have less certain labels.
   Trim before the power ladder. This is an audible-ID sample, not a detection survey.

   | ID | Scheduled UTC | Offset s | Correlation |
   |---|---|---|---|
   | ZL6B | 10:36:40 | −0.150 | 0.515 |
   | VK6RBP | 10:36:50 | −0.135 | 0.532 |
   | RR9O | 10:37:10 | −0.210 | 0.483 |
   | OH2B | 10:38:10 | −0.220 | 0.879 |
   | CS3B | 10:38:20 | −0.215 | 0.851 |

2. **20 m traffic**, dial 14024.3 kHz, 10:40:17 UTC, 60 s.
   Independently read mark/gap durations from 20 ms tone envelopes at 640 and
   1700 Hz before running either decoder. `traffic.py` takes OK1SP at 5.995–9.890 s
   (also repeated starting at 13.69 s) and the first complete four-CQ sequence
   at 2.545–16.010 s. For `cq.wav` translate the positive spectrum down 1000 Hz
   to put the target at 700 Hz in both receivers' range. Keep the large transmitted
   gaps in IK 1 WNO. Speeds of 24 and 27 WPM are estimates. These excerpts
   overlap in time and contain competing signals. The target transcript excludes
   other stations, so selecting another station counts as an error.

Only the scored excerpts are included. Original capture SHA-256 values in order are
`014d5da4762fd9cf250700a08a7546d62a75b770a313c66ff2d5e7f0defccd3f` and
`23d5f734b1292fbda53800df6a4441f7e814d0a9a4aa7bacc41c8da3f4f928ca`.
