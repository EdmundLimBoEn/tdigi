# TDIGI Astra run log

Started 16 December 2026 UTC on edserve. The starting point was `origin/main` at
`7a47238`. Each change has its own branch from the current main and stays open
for Edmund to review. This branch carries only the log. There are no merges,
releases, tags, deployments, or hardware transmissions in this run.

## Plan

1. Check the IC-705 command reference against the existing IC-7760 driver.
   Reuse the serial transport and framing, exercise the model on a simulated
   wire, and record the hardware gaps in [the radio matrix](RADIOS.md).
2. Reproduce the stalled continuous decoder test under load, isolate the race,
   and prove delivery of FT8 while the continuous worker remains blocked.
3. Trace failures in capture, decode, and rig control. Prioritize reproducible
   hangs, silent loss and misleading success. Give each fix a regression test.
4. Compare desktop commands and saved settings with the CLI. Exercise missing
   operations through the built executable and keep both frontends on the
   same core behavior.
5. Exercise protocol and file parsers with malformed, truncated and large
   inputs. Keep minimal failing examples and reusable checks where useful.
6. Improve development and runtime costs where a measurement justifies it.

## Verification and decisions

- Refresh main and check open PRs and their changed paths before each item.
  The initial scan found 17 open PRs. In particular, #32 and #44 already
  change live session delivery, #41 changes cancellation tests, #46 changes
  ADIF band limits and #31 changes radio registration. Keep their work separate.
- Use Rust 1.100.1, the shared Cargo target from the contributor guide, and
  local WSJT-X tools. Run the workspace build, tests, strict Clippy and
  formatting, plus Linux CI feature checks and direct exercises. Each PR
  records the commands, results, shared files and remaining gaps.
- Keep test traffic local. A simulated serial device can verify protocol
  behavior. Radio firmware, USB, audio routing and RF require separate
  operator testing. No physical radio is part of this run.
- Inspect disk space between items. Never clean the shared target or another
  checkout. Avoid UI changes and log any new user-facing text for review.

## Progress

- **16 Dec, planning.** Read the contributor guide, product and radio notes,
  CI workflows and open change lists. The checkout has no project AGENTS.md.
  Available disk space was 45 GiB. The baseline debug workspace passed
  370 tests (18 ignored) and the desktop passed 29 JavaScript tests.
- **16 Dec, IC-705 scope.** The existing model entry lacks a default address.
  [Icom's reference](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf)
  describes relative VFO selection and one data flag. Use a separate CAT
  adapter and share the CI-V bus. No new PTT provider or sample source.
- **16 Dec, load reproduction.** On unmodified main, three concurrent debug
  copies of the stalled-worker test sharing one CPU with two busy processes
  failed in both rounds (6/6). The FT8 callback hit a closed gate at
  `session.rs:2396` after 53–66 seconds. The gate times out 30 seconds
  after worker launch, including all preceding signal processing.

## Next

Verify the IC-705 driver on a simulated wire, then change the test gate and
repeat the same load experiment.
