# A2 receive verification

The tests generate offline sample files; they neither key a rig nor play RF
audio. They assert decoded text from the production IQ source, USB slicer,
session event bus and mode decoder.

## Edserve, 4 December 2026 (pre-review performance run)

Release CLI, separate 24 ksample/s synthetic captures; user + system CPU
time including the slicer, receiver and child processes, as measured by
`getrusage(RUSAGE_CHILDREN)`. JS8 used the headless Ubuntu Noble 2.2 package
and the then-current protocol-1 text adapter. The revised adapter uses protocol 2. These are measurements of the original run,
not sensitivity, guaranteed real-time or other-platform performance claims.

| Input | Exact output | CPU seconds |
|---|---|---:|
| JS8 Normal, two 15 s slots | HELLO WORLD THIS IS A RECEIVE ONLY RADIO TEST | 1.808 |
| RTTY 45.45/170 | CQ TEST 73 | 0.124 |
| BPSK31 | CQ TEST 73 | 0.321 |
| Olivia 8/500 | CQ TEST 73 | 1.168 |
| Olivia 16/500 | CQ TEST 73 | 1.719 |

A 96 ksample/s, 30.75 s composite (one source, eight independent USB slices)
decoded the two FT8 messages, both FT4 slots, CW `CQ TEST`, each continuous
text channel's `CQ TEST 73`, and the JS8 sentence. Eight complete digital
slots decoded, zero dropped slots, zero clipped samples, 15.14 user + 0.58
system CPU seconds, 30.18 s wall time on a busy host.

Additional generated IQ checks, including the post-review regressions:

- JS8 Normal/Fast/Turbo/Slow: exact sentence, zero output for noise and wrong
  dial. Directed `K1ABC: K2ABC MSG RECEIVE ONLY TEST`, with upstream CRC-16
  verification; compound `K1ABC/P: K2ABC/P ACK `; a valid physical frame
  containing a wrong message checksum is rejected to diagnostics. Ambiguous
  offsets and missing UTC slots are not joined.
- RTTY second message `73 CQ 73 TEST`; noise/wrong dial emitted no text,
  wrong baud and shift fail the exact-text oracle.
- PSK31 second message `Cq 73, radio!` at -2.5 Hz carrier error and +500 ppm
  clock error; midstream +750 ppm acquisition recovers the exact suffix.
  Noise and wrong dial emitted no text; gradual ±12 Hz carrier ramps are regression tested.
- Olivia both profiles: second message `Radio A2 test.`; noise and wrong
  dial emitted no text in the tested fixtures, including the 60 s Astra channel-shaped Gaussian IQ control and a separate deterministic 60 s audio control. USB-only captures decode known text and LSB-only captures must emit no text. The sync and band guard does not guarantee rejection of arbitrary noise.

All were synthetic tuned tests. Live RF sensitivity, wide automatic channel
discovery, arbitrary Olivia profiles and all possible JS8 directed/compound
variants remain unqualified. JS8 is optional and requires the pinned
separately installed helpers; Windows/Arch helper installation has not been
qualified.

## Reproduce

From a checkout with the optional JS8 helper configured (see
[receiver guide](../helpers/js8/README.md)):

```sh
cargo test --release --locked -p tdigi-core text:: -- --nocapture
cargo test --release --locked -p tdigi-core js8::iq_tests -- --ignored --nocapture --test-threads=1
c++ -std=c++14 -O2 -Icrates/tdigi-core/vendor/olivia scripts/olivia-fixture.cpp -o /tmp/tdigi-olivia-fixture
TDIGI_OLIVIA_FIXTURE=/tmp/tdigi-olivia-fixture cargo test --release --locked -p tdigi-core text::olivia::tests::exact_olivia_8_and_16_through_iq -- --ignored --exact --nocapture
```

The native Linux desktop smoke invokes each independent waveform generator
and verifies the actual panel DOM before capturing the PNG. The composite
is generated from the independent FT8/FT4 fixture, not decoder output.

```sh
TDIGI_JS8=/usr/bin/js8 TDIGI_JS8_TEXT=/absolute/path/tdigi-js8-text \
  bash scripts/smoke-ui.sh --out /tmp/tdigi-a2-smoke
```

CI native Linux bundles the individual JS8, RTTY, PSK31, Olivia 8/500,
Olivia 16/500 and all-mode composite screenshots with their observed
JSON and SHA-256 manifest in the smoke artifact.

Written by gpt-6.2-sol in Codex on behalf of Edmund.

The independent minimodem 0.24 reference also decoded the actual generated
RTTY USB slice to exactly `CQ TEST 73`; minimodem is a test-only dependency.
A live event delivery test fills one text slice's allowance while leaving
another slice deliverable and counts the dropped fragments without blocking.
