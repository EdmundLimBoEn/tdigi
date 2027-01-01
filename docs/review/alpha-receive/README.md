# Linux receive profile for 0.1.0 alpha

Compared `4259086f1` with `6cf8cebbe` on edserve, an eight-thread Core
i7-10510U running Ubuntu 24.04, Rust 1.100.1, WebKitGTK 2.52.6 and the
distribution's WSJT-X 2.7.0-rc3. All inputs were generated locally. The
desktop used Xvfb at 1440×900 with software rendering. Concurrent builds
on the host changed CPU availability and memory pressure throughout the
runs. Values describe this workload and machine.

## Decoder and Listen

The table shows medians across ten pairs, reversing which build ran
first in each successive pair. Each measurement followed one warmup.
CPU time sums user and system time for the CLI and its reaped descendants,
including the external jt9 decoder. Each WAV replay starts a fresh CLI
and decodes one complete, aligned slot. Wall time includes scheduling,
launch, conversion, file I/O and shutdown.

| Workload | CPU ms before | CPU ms after | Wall ms before | Wall ms after |
| --- | ---: | ---: | ---: | ---: |
| FT8, one 15 s slot | 937 | 944 | 936 | 943 |
| FT4, one 7.5 s slot | 296 | 269 | 296 | 268 |
| Listen USB, export 10 s from 240 kS/s | 417 | 173 | 426 | 182 |

The FT8 and FT4 timings overlap across runs. Two earlier five-run
series varied with load and order. FT8 went from 1,354 to 1,277 ms of
CPU in one series and from 1,303 to 1,623 ms in the other. See the
[CLI samples](cli.csv) for all three series. No decoder speedup is
established here.

A 1 ms gprofng clock trace of the initial FT8 fixture attributed 93% of
inclusive CPU samples to jt9. A separate strace showed 404 polls and
404 waitid calls during a loaded replay. The desktop trace spent about
0.03% in DecoderPipes polling.
There was little evidence for changing cancellation timing, worker counts
or decoder depth. The capture loop now validates one immutable IQ block
before sharing it with all slices. Each slice sizes its output from the
number of complete resampler blocks and remaining filter delay.

In a separate gprofng heap trace of the FT8 replay with child tracing off,
USB output growth took 274 allocations and 1,576,592 cumulative bytes
before. The final push and drain took 23 allocations and 720,000 bytes
together, exactly 180,000 float frames. Cumulative allocation volume is
distinct from peak resident memory.

In the original USB export, 83% of exclusive CPU samples were in
Demodulator::push, concentrated in the scalar complex FIR loop. The
channel filter now accumulates adjacent outputs together while retaining
the tap order for each sample. The median export used 58% less CPU.
The two earlier series also showed reductions of 62% and 53%.
The WAVs matched byte for byte. A separate comparison used Python
`Random(4259086)` signed 16-bit IQ bytes with AM, NFM, WFM, USB, LSB and
CW at 240, 256 and 2,048 kS/s. For each mode and rate, it tested one
sample either side of a 5 ms block and a random length between 100 and
200 ms. All 54 pairs matched and contained the expected frame count.

### Audio onset and continuity

The desktop's burst test runs actual USB DSP, drift conversion, queue and
stereo callback code against a virtual 48 kHz clock. Measure from the
first captured IQ sample through the first output sample above 0.01 in
absolute value. The first transfer takes 64 ms. USB filter delay leaves
too little PCM to clear the 96 ms prefill after two transfers, so sound
begins on the third, rounded to the next callback and including ramp-up.

| Callback frames | Onset ms, regular bursts | Onset ms, jittered bursts |
| ---: | ---: | ---: |
| 128 | 192.31 | 197.65 |
| 256 | 192.31 | 197.65 |
| 480 | 194.31 | 204.31 |
| 512 | 192.31 | 202.98 |
| 1,024 | 192.31 | 213.65 |

Before and after were identical. Each case used 24 bursts, with up to
16 ms of arrival jitter and 7 ms of simulated processing spread. Both
builds recorded zero underruns, missing or dropped frames, steady-state
jumps or silent milliseconds. This did not reproduce choppy Listen.
Physical output latency, driver xruns and real receiver timing remain
unmeasured.

## Desktop

A 2 ms gprofng clock trace under load attributed 65% of sampled Rust
desktop CPU to USB slice processing, including 44% in FFT resampling.
The display FFT used only 0.2%. The resampler, FFT parameters and the
125 ms IPC interval are unchanged. During this trace only 194 of 213
produced rows reached the canvas. Two IQ windows can complete between
publisher ticks. Keeping one extra live row allows a single IPC event
to carry both, while larger backlogs still discard old rows. A view or
epoch change clears the history. Replay retains its 256-row limit.

The renderer uses a reusable 256-entry histogram for the upper median
and a reusable max-pooled pixel buffer for the waterfall and trace.
In Node 22.23.1, finding the median took 97.7 µs per row before
and 4.4 µs after. Pooling 2,048 bins into 1,440 pixels took 163.7 and
37.3 µs respectively. These are CPU medians of three 4,096-row batches
after one warmup. They isolate JavaScript work. The desktop measurements
below include WebKit, canvas drawing and IPC.

On the 15 s wide replay, both builds painted all 120 rows. Both CLIs
and desktops agreed on four expected FT8/FT4 messages, UTCs, dials and
audio frequencies from 30,720,000 IQ samples. The newest pixels and
sampled history matched across builds. The pixel and carrier contrast
checks from `scripts/smoke-ui.sh` rejected the flattened spectrum control.

### Short runs at 240 kS/s

Each series alternated the two builds for five fresh launches apiece,
measuring 20 s of rendering per launch. The second series started with
the final build after host load eased. See [launch samples](launches.csv).
Startup runs from launching the desktop to the loopback
server accepting the connection. This includes WebKit and UI setup
through source selection and excludes the receiver's one-second settling
discard. Startup varied too much to infer a speedup.

| Median | Busy before | Busy after | Lighter before | Lighter after |
| --- | ---: | ---: | ---: | ---: |
| Launch to connection, s | 5.09 | 5.52 | 2.28 | 2.19 |
| Range across launches, s | 3.93–8.24 | 3.57–7.92 | 1.61–4.87 | 1.45–3.13 |
| Produced rows | 160 | 160 | 161 | 160 |
| Painted rows | 133 | 159 | 160 | 160 |
| Painted rows/s | 6.51 | 7.93 | 7.87 | 7.97 |

### Two hours at 2.048 MS/s

The two real desktops ran concurrently on 2027-01-01 from about 11:55
to 13:55 UTC. Each consumed its own paced loopback stream. An earlier
240 kS/s test ran alongside them until 13:21. See [process CPU and app
counters](soak.json) and [per-minute memory samples](memory.csv).

| Metric | Before | After |
| --- | ---: | ---: |
| Elapsed seconds in the UI | 7,210.18 | 7,210.35 |
| IQ samples captured | 14,767,800,320 | 14,768,144,384 |
| Slots decoded | 1,441 | 1,440 |
| Rows produced | 57,681 | 57,683 |
| Rows delivered and painted | 55,242 | 57,683 |
| Waterfall rows painted per second | 7.66 | 8.00 |
| Canvas draw calls per second | 7.66 | 7.70 |
| Spectrum IPC events | 55,242 | 55,497 |
| Spectrum traffic, KiB/s | 63.06 | 65.85 |
| Rust desktop CPU, % of one core | 58.29 | 53.70 |
| WebKit web process CPU, % of one core | 13.76 | 13.40 |

The final run painted every row, including 2,186 extra rows batched
into existing events. The baseline missed 2,439 rows. Delivering the
extra data cost about 2.8 KiB/s. A canvas draw can paint multiple rows,
so the row rate differs from the draw rate. Neither run reported lost IQ,
overflows, unknown gaps, dropped or failed slots, or dropped audio blocks
or events. These live runs started at different UTC slot boundaries.
The synthetic carriers produced no decoded messages.

CPU uses Linux process ticks from seconds 10 to 7,205 of the stream.
This measures long-lived processes present at both endpoints and misses
short-lived decoder children. The CLI slot measurements include those
children. The comparison covers one pair of soaks under shared load.

| Process and build | RSS at 5 min, MiB | 60 min | 120 min | Sampled peak | Anonymous at 5 min | 120 min |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Desktop before | 208.35 | 198.03 | 197.93 | 208.56 | 51.74 | 52.45 |
| Desktop after | 209.07 | 198.37 | 197.96 | 209.21 | 51.87 | 52.26 |
| WebKit web before | 337.32 | 245.16 | 237.88 | 459.93 | 171.53 | 76.99 |
| WebKit web after | 337.26 | 241.21 | 237.08 | 462.80 | 169.72 | 76.16 |
| WebKit network before | 47.15 | 47.01 | 46.91 | 47.15 | 7.31 | 7.31 |
| WebKit network after | 47.18 | 47.02 | 46.91 | 47.18 | 7.31 | 7.30 |

RSS includes shared file pages, so summing it can double-count memory.
The final desktop's anonymous memory grew 0.39 MiB between minutes 5 and
120 and stayed between 52.24 and 52.43 MiB throughout the second hour.
Both WebKit web processes peaked at minute 10 and ended below their
five-minute samples. These observations cover steady receive with an
empty message feed. They cannot rule out growth during long sessions
with many decoded messages.

## Reproduce

Use separate checkout-specific target directories. Run this branch's
scripts against each release binary, including the baseline. On Linux
install the desktop build dependencies, WSJT-X including ft8sim and jt9,
Xvfb, xauth, dbus-run-session and ImageMagick. Set `OUT` to a fresh
directory for each build and run.

```sh
checkout=$(git rev-parse --show-toplevel) || exit 1
export CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared/tdigi$checkout"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=2
cargo build --locked --release -p tdigi-app -p tdigi-cli --features tdigi-app/custom-protocol
bin="$CARGO_TARGET_DIR/release"
python3 scripts/benchmark-receive.py --cli "$bin/tdigi" --runs 5
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session -- \
  python3 scripts/benchmark-sdr-cpu.py --app "$bin/tdigi-desktop" \
  --out "${OUT:?set OUT}" --rate 2048000 --seconds 7210
cargo test --locked --release -p tdigi-app --features custom-protocol \
  bursty_rtl_iq_plays_continuously -- --nocapture
```

For the paired CLI series repeat the CLI command with `--runs 1` on
each binary, alternating baseline-first and final-first for ten pairs.
For the launch series use `--rate 240000 --seconds 20` and a distinct
output directory per run. The desktop benchmark writes a screenshot
and `benchmark.json`. The stream contains two carriers and deterministic
noise. It exercises the active receiver and decoders without a busy
message feed. The per-slot fixture runs check known messages separately.
The host disallows perf events, so the profiles used gprofng clock
sampling (`collect app -p 1` for the CLI, `-p 2 -F off` for the desktop)
and separate allocation tracing (`-p off -H on -F off`). Timings in the
tables were collected without those profilers.

Run the JavaScript timing from each checkout. The last column
should match across builds for each operation.

```sh
node --experimental-default-type=module --input-type=module <<'JS'
import {Scope} from "./crates/tdigi-app/ui/spectrum.js";
let seed = 89712;
const frames = Array.from({length: 64}, () => ({
  centerHz: 14050000, rateHz: 2048000,
  bins: Array.from({length: 2048}, () =>
    (seed = (Math.imul(1664525, seed) + 1013904223) >>> 0) >>> 24)
}));
const scope = Object.create(Scope.prototype);
for (const workload of ["range", "levels"]) {
  for (let n = 0; n < 4; n++) {
    let sum = 0;
    const start = process.cpuUsage();
    for (let i = 0; i < 4096; i++) {
      const frame = frames[i % 64];
      sum += workload === "range" ? scope.range(frame.bins).low :
        scope.levels(frame, 1440)[i % 1440];
    }
    const t = process.cpuUsage(start);
    console.log(workload, (t.user + t.system) / 4096, sum);
  }
}
JS
```
