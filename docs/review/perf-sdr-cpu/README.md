# Live SDR CPU benchmark

`scripts/benchmark-sdr-cpu.py` supplies a continuous, paced 2.048 MS/s
`rtl_tcp` IQ stream with two carriers and noise. It runs the real desktop
WebKit window at 1440×900 under Xvfb and captures a screenshot after ten
seconds. The app's smoke instrumentation observes FFT production, delivery,
canvas paints, event count and payload bytes, and decode feed DOM work for
60 seconds. The script samples `/proc` CPU ticks for the Rust and WebKit
processes over a fixed 45-second window, from 10 to 55 seconds after the
receiver connects. CPU percentages are fractions of one core.

From the repository root, build a release desktop binary using this worktree's
`CARGO_TARGET_DIR`, then run:

```sh
xvfb-run -a -s '-screen 0 1440x900x24' dbus-run-session -- \
  python3 scripts/benchmark-sdr-cpu.py --app "${CARGO_TARGET_DIR:-target}/release/tdigi-desktop" \
  --out docs/review/perf-sdr-cpu/after
```

The `before` and `after` directories hold the process measurements and actual
waterfall screenshots. The replay does not exercise a physical SDR or the
ThinkPad GPU. This host denies `perf` counters and sampling with
`perf_event_paranoid=4`, so the profile uses process ticks and in-app counters.
The benchmark is sensitive to other workloads on edserve; compare the process
numbers with the `produced` and `delivered` frame counts and captured sample
totals before drawing conclusions.

| Process | Before | After | Reduction |
| --- | ---: | ---: | ---: |
| Rust desktop | 43.1% | 22.1% | 49% |
| WebKitWebProcess | 24.1% | 9.4% | 61% |
| WebKitNetworkProcess | 0.0% | 0.0% | — |

The baseline delivered 472 of 481 produced rows; the final build delivered
and drew all 480 produced rows. The 8,418-byte spectrum payload arrived at
about 8 events per second (~67 KB/s). The final run had 120 status events
(~6.7 KB/s), 30 idle TX status queries, and zero decode events or decode feed
DOM rebuilds. The synthetic IQ has carriers and noise but no valid FT8/FT4
messages, so this run does not measure a busy decode feed. The smoke fixtures
verify real decodes separately.

The original mixer calculated a trigonometric phasor for each input sample
and wrote resampler channels one sample at a time. The new mixer advances a
phasor, anchors it every 1,024 absolute samples, and fills contiguous
resampler buffers per chunk. This keeps arbitrary IQ block partitions
equivalent. FFT production and waterfall painting stay at about 8 Hz.
Status publication no longer runs solely because an FFT row was produced;
progress still publishes every 500 ms. An idle TX status check runs every
two seconds, returning to 500 ms while armed or active. Rendering waits while
the window is hidden and paints queued rows when it becomes visible.
