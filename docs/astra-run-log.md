# TDIGI Astra run log

## Standing instruction from Edmund

Improve TDIGI, Edmund’s software for licensed radio amateurs, until you
judge it a good time to stop. Work through several worthwhile, independent
improvements in the same turn. Do not wrap up after a single PR.

Use your own judgment. Stop after a solid stretch of genuinely useful
work or when the remaining ideas are marginal, speculative or address
only extremely rare edge cases. Do not run indefinitely or aim to exhaust
the usage limit. Keep this log and [PR #51](https://github.com/EdmundLimBoEn/tdigi/pull/51)
up to date, and explain briefly why you chose that stopping point.

Prioritize real improvements to decoding, audio capture, rig control,
error handling, CLI parity with the desktop app, test coverage, developer
experience and performance. Avoid overoptimizing extremely rare edge cases.

- Start each independent outcome from current `origin/main`. Run real
  verification before opening or updating a PR and record exact tested
  commit SHAs here. Leave every PR open for Edmund’s review.
- Never merge PRs, create releases or tags, deploy or push to `main`.
  Do not redesign the UI.
- Keep edserve healthy. Use two or four Cargo jobs as RAM permits. Clean
  up your own temporary build artifacts as you go and preserve the shared
  Cargo target directory.

## Run history

Started 16 December 2026 UTC on edserve. The starting point was `origin/main` at
`7a47238`. Each outcome has its own review branch. This branch carries only the log.
I have not merged any PR, made any releases, created tags, deployed or transmitted.

## Verification on 28 December

The radio backend PRs #283 through #289 are in
[main at e0bbd5cc](https://github.com/EdmundLimBoEn/tdigi/commit/e0bbd5ccfeb6c7b37f1f0c4ba9263b17e880df68).
The starting inventory had 133 open Astra code PRs. Of those, **31 applied
cleanly, 5 conflicted only in documentation and 97 conflicted in code**.
Thirty-four conflicts touched the CLI entry point. The initial GitHub checks
showed 70 passing branches and 63 with failures. These counts exclude this
log and other contributors’ branches.

All **133 original code PRs** now include this main revision. Each
passed a local workspace build, tests, strict Clippy and its focused
checks. I also opened **32 separate fixes** (#291–#302 and #304–#323).
All 165 tested code revisions are in [current checks](#current-checks).
The [conflict table](#conflicts-on-the-radio-backend-base) covers every
pair. See [hosted checks](#hosted-checks) for CI failures.

The results below refer to the listed commits on
`e0bbd5ccfeb6c7b37f1f0c4ba9263b17e880df68`. Earlier counts in the
[review queue](#review-queue) and the combination notes describe their
original bases. The tests use local fixtures, simulated transports and
virtual audio devices. No physical radio or RF path was tested.

### Current checks

Each revision was tested in a clean checkout. The first 159 code PRs used
per-checkout build directories. Starting with #318, I reused
`$HOME/.cache/cargo-target-shared` for individual and combined builds
on edserve. The checks used
Rust 1.100.1, two Cargo jobs, debug symbols disabled for the development
and test profiles, and the installed `jt9` and `ft8sim` helpers.

```sh
export CARGO_TARGET_DIR="$HOME/.cache/cargo-target-shared" CARGO_BUILD_JOBS=2
git diff --check e0bbd5ccfeb6c7b37f1f0c4ba9263b17e880df68
cargo fmt --all --check
cargo build --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
node --experimental-default-type=module --test crates/tdigi-app/tests/*.test.mjs
cargo clippy --locked --workspace --all-targets --features custom-protocol,soapy -- -D warnings
```

The table records fresh local passes only. Extra checks and limitations
are recorded per change. GitHub checks can have different results.

| PR | Tested commit | Rust | Node | Reproduction or direct check |
| --- | --- | ---: | ---: | --- |
| Main | [`e0bbd5ccfeb6c7b37f1f0c4ba9263b17e880df68`](https://github.com/EdmundLimBoEn/tdigi/commit/e0bbd5ccfeb6c7b37f1f0c4ba9263b17e880df68) | 686 | 90 | Radio backends #283 through #289. The workspace passed with 19 ignored tests. |
| [#245](https://github.com/EdmundLimBoEn/tdigi/pull/245) | [`0ac9087aad833e34fb51d408526712558ae4e553`](https://github.com/EdmundLimBoEn/tdigi/commit/0ac9087aad833e34fb51d408526712558ae4e553) | 686 | 90 | With a directory ending in `so`, the original loader missed `brokenSupport.so`. The forced-suffix diagnostics and native SoapySDR receiver contract passed. |
| [#280](https://github.com/EdmundLimBoEn/tdigi/pull/280) | [`5bb1578ee02a7287857c860335e95abb95f64c1a`](https://github.com/EdmundLimBoEn/tdigi/commit/5bb1578ee02a7287857c860335e95abb95f64c1a) | 686 | 90 | Both Linux launchers and their child processes passed. Rust configuration checks kept seven Linux tests and only portable playback for Windows. No Windows executable was run. |
| [#137](https://github.com/EdmundLimBoEn/tdigi/pull/137) | [`5776377063913e4ab92a3c412e498d1619af6c6d`](https://github.com/EdmundLimBoEn/tdigi/commit/5776377063913e4ab92a3c412e498d1619af6c6d) | 694 | 90 | With malformed IC-7760 dial replies, main sent a second request in 138 of 138 trials. The update sent none, and both clean retunes passed. |
| [#291](https://github.com/EdmundLimBoEn/tdigi/pull/291) | [`e558b53492ca23b75f0f5baacdcaa64dfb0c72e2`](https://github.com/EdmundLimBoEn/tdigi/commit/e558b53492ca23b75f0f5baacdcaa64dfb0c72e2) | 686 | 90 | Both serial and TCP tests passed four delayed buffer checks that failed on main and 60 additional runs. Production timeouts are unchanged. |
| [#146](https://github.com/EdmundLimBoEn/tdigi/pull/146) | [`b8c75dcd4506897b37b051b16f9c14e01767ae43`](https://github.com/EdmundLimBoEn/tdigi/commit/b8c75dcd4506897b37b051b16f9c14e01767ae43) | 688 | 90 | All 30,000 callback races respected the Stop result. They produced 19,465 silent buffers, 5,270 partial buffers and 5,265 complete buffers. |
| [#292](https://github.com/EdmundLimBoEn/tdigi/pull/292) | [`44e4f93cfe33f447af093fd8a2eee885c10049c6`](https://github.com/EdmundLimBoEn/tdigi/commit/44e4f93cfe33f447af093fd8a2eee885c10049c6) | 688¹ | 90 | All 45 flrig and eight rigctld startup interruptions exited cleanly. The 12 control cases kept their errors. Passed 29 USB and CAT tests plus the Hamlib dummy rig round trip. Four blocked ALSA shutdowns were verified on `18be6503aa28455ca6effb8c778a92aadc6890c8`. |
| [#293](https://github.com/EdmundLimBoEn/tdigi/pull/293) | [`579f02e1b8d1876266b77836bc9ede5be8a31f38`](https://github.com/EdmundLimBoEn/tdigi/commit/579f02e1b8d1876266b77836bc9ede5be8a31f38) | 687¹ | 90 | Sixty operator stops returned the receive summary and sent the right stop command. All 40 disconnect and malformed-frame controls retained their errors. Main failed all 12 stop trials. |
| [#142](https://github.com/EdmundLimBoEn/tdigi/pull/142) | [`9caba020b76beedcb0c6fef4bc217b97e860812e`](https://github.com/EdmundLimBoEn/tdigi/commit/9caba020b76beedcb0c6fef4bc217b97e860812e) | 690 | 90 | All 96 simulated drop and fallback cases, four failed idle probes and 56 split arrivals passed. On main four delayed OFF replies changed the outcome of the next mode command. |
| [#294](https://github.com/EdmundLimBoEn/tdigi/pull/294) | [`359e9fa23be7c09aa4355e101ebf26fe733a627c`](https://github.com/EdmundLimBoEn/tdigi/commit/359e9fa23be7c09aa4355e101ebf26fe733a627c) | 688¹ | 90 | Real `jt9` recovered the expected FT4 messages at all 12 read boundaries. Main lost a completed slot or admitted a partial one in five cases. |
| [#209](https://github.com/EdmundLimBoEn/tdigi/pull/209) | [`834d1b13c28dc67b859af71c4adea1a5012a42b1`](https://github.com/EdmundLimBoEn/tdigi/commit/834d1b13c28dc67b859af71c4adea1a5012a42b1) | 689¹ | 90 | All 132 simulated late-start checks passed, including 72 local rigctld trials. A missed keying deadline kept audio from starting. |
| [#282](https://github.com/EdmundLimBoEn/tdigi/pull/282) | [`d3aba73991d3690eeaf76dc5e9a6fc03bbe02a3b`](https://github.com/EdmundLimBoEn/tdigi/commit/d3aba73991d3690eeaf76dc5e9a6fc03bbe02a3b) | 690¹ | 90 | All 11 capture tests and 100 repeated CAT checks passed. The final reply may be interrupted by Stop. The test accepts EOF or reset and still rejects an extra command. |
| [#295](https://github.com/EdmundLimBoEn/tdigi/pull/295) | [`19b9f47fd90c4091d9ec4c33aaeb0f304681c132`](https://github.com/EdmundLimBoEn/tdigi/commit/19b9f47fd90c4091d9ec4c33aaeb0f304681c132) | 689¹ | 90 | The 17 CLI and YAML checks passed. Real `jt9` recovered both +22 kHz LSB signals at the expected RF. Fixed USB and mixed-sideband plans kept their limits. |
| [#220](https://github.com/EdmundLimBoEn/tdigi/pull/220) | [`0a068757aca754586cae216c886dd598f3568978`](https://github.com/EdmundLimBoEn/tdigi/commit/0a068757aca754586cae216c886dd598f3568978) | 687¹ | 90 | All 702 simulated XIT trials passed. Main requested PTT on 683 invalid reports. The updated code refused all 683 and allowed the 17 valid requests. |
| [#150](https://github.com/EdmundLimBoEn/tdigi/pull/150) | [`5e858fe16022f626cf710b7f9945aed5faabc835`](https://github.com/EdmundLimBoEn/tdigi/commit/5e858fe16022f626cf710b7f9945aed5faabc835) | 686¹ | 119 | The 119 Node tests covered failed, reordered and overlapping scans. USB retained its saved CAT controller and channel. A missing or ambiguous receiver required a fresh choice. |
| [#222](https://github.com/EdmundLimBoEn/tdigi/pull/222) | [`dc5ba6b8d1a9def98f3c2cd280680357e08f1b30`](https://github.com/EdmundLimBoEn/tdigi/commit/dc5ba6b8d1a9def98f3c2cd280680357e08f1b30) | 690¹ | 90 | All 264 IC-7760 simulations exercised key and release behavior through public APIs, with a serial pseudo-terminal and emulated RTS and DTR lines. |
| [#147](https://github.com/EdmundLimBoEn/tdigi/pull/147) | [`c61356353ab96c4b29b0a3d20ec2c6c30714c2de`](https://github.com/EdmundLimBoEn/tdigi/commit/c61356353ab96c4b29b0a3d20ec2c6c30714c2de) | 702¹ | 90 | All 16 new audio startup regressions passed, covering delayed device opens, stopped streams, retries, serial reservations and interrupted IC-7760 setup. |
| [#153](https://github.com/EdmundLimBoEn/tdigi/pull/153) | [`49bde75f596f9093ba0383593c2bae46e75d9dec`](https://github.com/EdmundLimBoEn/tdigi/commit/49bde75f596f9093ba0383593c2bae46e75d9dec) | 686¹ | 100 | All 100 Node tests passed, including both Arm and poll reply orders, recovery after a failed refresh and delayed Send replies after Stop. |
| [#154](https://github.com/EdmundLimBoEn/tdigi/pull/154) | [`83542ae5e17a50311bbdf7883b13453992ef5aa7`](https://github.com/EdmundLimBoEn/tdigi/commit/83542ae5e17a50311bbdf7883b13453992ef5aa7) | 687¹ | 95 | All 95 desktop tests passed. A failed Stop keeps Arm and both radio Send buttons disabled until release is confirmed. |
| [#177](https://github.com/EdmundLimBoEn/tdigi/pull/177) | [`f9bfcf37f460f7a12c9cf340f4b020f2639c951d`](https://github.com/EdmundLimBoEn/tdigi/commit/f9bfcf37f460f7a12c9cf340f4b020f2639c951d) | 694¹ | 90 | Eight additional Rust checks passed for live capture, mode, primary dial, sideband changes and one-use authorization. |
| [#264](https://github.com/EdmundLimBoEn/tdigi/pull/264) | [`875e1ad5c3b74e58a8a6bdf4584f94984d7c449c`](https://github.com/EdmundLimBoEn/tdigi/commit/875e1ad5c3b74e58a8a6bdf4584f94984d7c449c) | 689¹ | 90 | Three focused tests cover all six parameterless PTT variants in saved YAML and desktop JSON, plus legacy slice layout validation. |
| [#141](https://github.com/EdmundLimBoEn/tdigi/pull/141) | [`602d49f152909e41b81b760ee516fe8bd8dcb93f`](https://github.com/EdmundLimBoEn/tdigi/commit/602d49f152909e41b81b760ee516fe8bd8dcb93f) | 690¹ | 90 | All 65,536 CI-V address pairs were checked. The session accepted 62,750 valid pairs and blocked 2,786 invalid pairs before sending a command. |
| [#275](https://github.com/EdmundLimBoEn/tdigi/pull/275) | [`4a649073b650fdfe8625619af95c71d442cc925b`](https://github.com/EdmundLimBoEn/tdigi/commit/4a649073b650fdfe8625619af95c71d442cc925b) | 688¹ | 91 | Two Rust tests reproduced overlapping and stalled playback device scans. All 91 desktop tests passed, including preservation of the edited output choice. |
| [#190](https://github.com/EdmundLimBoEn/tdigi/pull/190) | [`11f9a576fe7edc6af74dd04b0f052421a116387c`](https://github.com/EdmundLimBoEn/tdigi/commit/11f9a576fe7edc6af74dd04b0f052421a116387c) | 689¹ | 90 | Three focused regressions checked private values, unknown keys, nearby YAML, field hints and legacy JSON migration. |
| [#83](https://github.com/EdmundLimBoEn/tdigi/pull/83) | [`246e7745c2dc6fa693aca9817c2024740f3f4977`](https://github.com/EdmundLimBoEn/tdigi/commit/246e7745c2dc6fa693aca9817c2024740f3f4977) | 693¹ | 90 | All 20 IC-7760 tests passed. Coverage includes mode confirmation on each selected receiver, slow reads, malformed replies and Stop during verification. |
| [#200](https://github.com/EdmundLimBoEn/tdigi/pull/200) | [`6c5666d8b999ae9f05dcfb6673ef0e72d1260614`](https://github.com/EdmundLimBoEn/tdigi/commit/6c5666d8b999ae9f05dcfb6673ef0e72d1260614) | 690¹ | 90 | Four desktop regressions passed for imported country data, preserving earlier decodes, rejecting incomplete data and retaining the previous file after failure. |
| [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180) | [`ce5b4d1d5e35ef3900c3fa832cd235e7d46b660f`](https://github.com/EdmundLimBoEn/tdigi/commit/ce5b4d1d5e35ef3900c3fa832cd235e7d46b660f) | 696² | 90 | All 75 virtual ALSA trials passed while the consumer was blocked. The 54 faults affecting captured audio revoked the queued request. The 21 controls retained it. |
| [#269](https://github.com/EdmundLimBoEn/tdigi/pull/269) | [`2e384c5ba2489cabc2e4640c3561cf6fc4b6c6aa`](https://github.com/EdmundLimBoEn/tdigi/commit/2e384c5ba2489cabc2e4640c3561cf6fc4b6c6aa) | 687¹ | 90 | Eight award-store tests passed, including an explicit DXCC zero, a missing entity field, conflicting updates, and agreement between indexed and scanned status. |
| [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101) | [`dce92b8f58b9043e5b4c279bc4bc8177fe3d563c`](https://github.com/EdmundLimBoEn/tdigi/commit/dce92b8f58b9043e5b4c279bc4bc8177fe3d563c) | 693¹ | 90 | Five targeted tests covered regular files, opening a FIFO without a writer, read limits and the desktop startup and sync paths. |
| [#64](https://github.com/EdmundLimBoEn/tdigi/pull/64) | [`6870ab4de1d1b9c06fbff0dcd363d2f31cfdbdbd`](https://github.com/EdmundLimBoEn/tdigi/commit/6870ab4de1d1b9c06fbff0dcd363d2f31cfdbdbd) | 691¹ | 90 | All five input discovery tests passed, including virtual ALSA input inspection, direction, malformed configuration and missing IDs. |
| [#296](https://github.com/EdmundLimBoEn/tdigi/pull/296) | [`0d4a3e9135eaffae298cc24ea929bdf8a996653c`](https://github.com/EdmundLimBoEn/tdigi/commit/0d4a3e9135eaffae298cc24ea929bdf8a996653c) | 688² | 90 | All 26 focused tests passed. Real jt9 recovered both FT4 messages in all six runs. Main lost the second message in each of four delayed runs. |
| [#119](https://github.com/EdmundLimBoEn/tdigi/pull/119) | [`629c238a58ca7add3f6bc81cb0df6fa311908f9b`](https://github.com/EdmundLimBoEn/tdigi/commit/629c238a58ca7add3f6bc81cb0df6fa311908f9b) | 705¹ | 90 | All 18 WAV tests passed, including signed sidebands, low-rate AM and NFM, the filter tail, clashing writers and cleanup after write or finalization errors. |
| [#281](https://github.com/EdmundLimBoEn/tdigi/pull/281) | [`4a009dbd259964b616b93213ff15a8ddbe767aa1`](https://github.com/EdmundLimBoEn/tdigi/commit/4a009dbd259964b616b93213ff15a8ddbe767aa1) | 686¹ | 90 | The feed retains the last observed dial when USB audio, USB IQ or TCI stops or fails. A newer plan still takes precedence. |
| [#202](https://github.com/EdmundLimBoEn/tdigi/pull/202) | [`bc25b91f7f83ae3d99444a19c176deffaf205913`](https://github.com/EdmundLimBoEn/tdigi/commit/bc25b91f7f83ae3d99444a19c176deffaf205913) | 689¹ | 90 | Two default CLI checks and three audio-output checks passed, including virtual ALSA listing, explicit inspection and missing device hints. |
| [#297](https://github.com/EdmundLimBoEn/tdigi/pull/297) | [`8f90fc26317c01c015d5947daa60a474e11f9c7f`](https://github.com/EdmundLimBoEn/tdigi/commit/8f90fc26317c01c015d5947daa60a474e11f9c7f) | 686² | 90 | Five Python tests and five local curl cases passed. Both recovered mirrors resumed and three invalid responses stayed out of the cache. The same trials passed with #290. |
| [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99) | [`fbcbe694443560d5b35b691baf30df686852e1d1`](https://github.com/EdmundLimBoEn/tdigi/commit/fbcbe694443560d5b35b691baf30df686852e1d1) | 700¹ | 90 | All 14 plan preview tests passed. rigctld, flrig, native CI-V and TCI report a dynamic dial without opening the radio or printing a placeholder frequency. |
| [#226](https://github.com/EdmundLimBoEn/tdigi/pull/226) | [`0e1b2bc53d8e9159f93abdd7e1506abc20804238`](https://github.com/EdmundLimBoEn/tdigi/commit/0e1b2bc53d8e9159f93abdd7e1506abc20804238) | 686¹ | 90 | Arch makepkg 7.1.0 recovered from a missing first Qt clone. Cold success fetched once, warm restore needed no network, a second outage failed, and digest or build failures stopped immediately. Verified the pinned source SHA-256 and invalid packs offline. |
| [#244](https://github.com/EdmundLimBoEn/tdigi/pull/244) | [`fa2fbc182789961af442439f5ab49afaf568705c`](https://github.com/EdmundLimBoEn/tdigi/commit/fa2fbc182789961af442439f5ab49afaf568705c) | 689¹ | 90 | Checked radio discovery with and without SoapySDR, including empty plugin directories, virtual device scan and explicit probing. |
| [#212](https://github.com/EdmundLimBoEn/tdigi/pull/212) | [`1cdd0fcb2c8a8e8dcef4970afd5d64479dadff07`](https://github.com/EdmundLimBoEn/tdigi/commit/1cdd0fcb2c8a8e8dcef4970afd5d64479dadff07) | 689¹ | 90 | Nine CLI unit checks and seven replay tests passed, including jt9 confidence, JS8 speed, assembly and rejection of invalid checksums. |
| [#298](https://github.com/EdmundLimBoEn/tdigi/pull/298) | [`7c9b884e357899a52f9cd1c980dffbd729ad9d4d`](https://github.com/EdmundLimBoEn/tdigi/commit/7c9b884e357899a52f9cd1c980dffbd729ad9d4d) | 686¹ | 90 | The PowerShell report check passed 11 scenarios plus real Linux desktop reports from a successful and a failed replay. The Windows root cause is still unconfirmed. |
| [#230](https://github.com/EdmundLimBoEn/tdigi/pull/230) | [`c0c9437427380de5d04a765fb4303d24afc01089`](https://github.com/EdmundLimBoEn/tdigi/commit/c0c9437427380de5d04a765fb4303d24afc01089) | 686² | 90 | All eight offline AppImage source tests passed, including transient 503s, API throttling, pinned metadata, incomplete inputs and stale output. |
| [#243](https://github.com/EdmundLimBoEn/tdigi/pull/243) | [`e4dfb11c1c17bba497189c66a1d5f62acb916bff`](https://github.com/EdmundLimBoEn/tdigi/commit/e4dfb11c1c17bba497189c66a1d5f62acb916bff) | 688¹ | 90 | Nine CLI checks and six replays passed, including two copies of one FT4 message on different slices and the signed RF offset cases. |
| [#55](https://github.com/EdmundLimBoEn/tdigi/pull/55) | [`15e6341ae5582e36b0e1f5d73a63b5ec23ff27e7`](https://github.com/EdmundLimBoEn/tdigi/commit/15e6341ae5582e36b0e1f5d73a63b5ec23ff27e7) | 690¹ | 90 | Verified the optional WSJT-X output with a loopback listener, including a combined FT4 and FT8 replay through jt9. |
| [#299](https://github.com/EdmundLimBoEn/tdigi/pull/299) | [`2498704e8b1fd128d701509e43ebce6e16975676`](https://github.com/EdmundLimBoEn/tdigi/commit/2498704e8b1fd128d701509e43ebce6e16975676) | 688¹ | 90 | Fifty repetitions of both startup regressions and 80 CLI trials passed. Stop prevented later tuning, released known streams and preserved errors on genuine rejections. |
| [#249](https://github.com/EdmundLimBoEn/tdigi/pull/249) | [`d303c175edf2b0d9c34b784a33432ebe87850ed5`](https://github.com/EdmundLimBoEn/tdigi/commit/d303c175edf2b0d9c34b784a33432ebe87850ed5) | 687¹ | 90 | Nine CLI and five replay tests passed. CQ matching follows JS8 classification and checks the leading token for FT8 and FT4. |
| [#160](https://github.com/EdmundLimBoEn/tdigi/pull/160) | [`04158d5002bdab4c938c410732144375d9222624`](https://github.com/EdmundLimBoEn/tdigi/commit/04158d5002bdab4c938c410732144375d9222624) | 691² | 90 | Live loopback and long CW replays stopped on closed pipes. All nine pause, drain, close and stop cases passed. One Ctrl+C freed full stdout and stderr without a reader drain. |
| [#251](https://github.com/EdmundLimBoEn/tdigi/pull/251) | [`cfd497293679a3e0e7cab6057e52d8dd607deb89`](https://github.com/EdmundLimBoEn/tdigi/commit/cfd497293679a3e0e7cab6057e52d8dd607deb89) | 690¹ | 90 | Eleven CLI checks and six replay tests passed, including first-heard state across slices, portable calls, complete JS8 senders and text that looks like a grid. |
| [#300](https://github.com/EdmundLimBoEn/tdigi/pull/300) | [`7ba585151ff2297e093faccdc67757ecfdcb1fc0`](https://github.com/EdmundLimBoEn/tdigi/commit/7ba585151ff2297e093faccdc67757ecfdcb1fc0) | 687¹ | 90 | 12 driver tests, 70 changed blocks rejected and 60 controls delivered. Live-rate loopback delivered 192,000 audio samples and 768,000 IQ samples. |
| [#191](https://github.com/EdmundLimBoEn/tdigi/pull/191) | [`7a3648b3b2fb6fa56711f6e2fbfaab290294df85`](https://github.com/EdmundLimBoEn/tdigi/commit/7a3648b3b2fb6fa56711f6e2fbfaab290294df85) | 701² | 90 | 22 CLI unit tests and a loopback receiver failure with the reporting terminal blocked. |
| [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81) | [`3ca69c737311e02ed7a532d7b732f7c78878831e`](https://github.com/EdmundLimBoEn/tdigi/commit/3ca69c737311e02ed7a532d7b732f7c78878831e) | 700¹ | 90 | Six CLI band tests including loopback RTL tuning, saved regional settings and rejection of unsupported direct radio presets. |
| [#187](https://github.com/EdmundLimBoEn/tdigi/pull/187) | [`ed0e00dda7c8213beb03d38b28d76fb979f59f23`](https://github.com/EdmundLimBoEn/tdigi/commit/ed0e00dda7c8213beb03d38b28d76fb979f59f23) | 694¹ | 90 | Nine CLI unit tests and six CTY tests including local files, prefix matches, identical coordinates and preflight failures. |
| [#167](https://github.com/EdmundLimBoEn/tdigi/pull/167) | [`7a614760516a6c42c165bfbf648c19480ae720c3`](https://github.com/EdmundLimBoEn/tdigi/commit/7a614760516a6c42c165bfbf648c19480ae720c3) | 691² | 90 | Five CLI and five core tests for JS8 exclusion, preserving the selected Kiwi receivers and filtering companions. |
| [#57](https://github.com/EdmundLimBoEn/tdigi/pull/57) | [`164286de341dcdcce738022be03289b77915b777`](https://github.com/EdmundLimBoEn/tdigi/commit/164286de341dcdcce738022be03289b77915b777) | 689¹ | 90 | Three audio lifetime tests for a stalled callback, a blocked stream destructor and release of the last input channel. |
| [#227](https://github.com/EdmundLimBoEn/tdigi/pull/227) | [`1880c5aa0ce0cdf4432fed4af55fe45816dfb96e`](https://github.com/EdmundLimBoEn/tdigi/commit/1880c5aa0ce0cdf4432fed4af55fe45816dfb96e) | 688¹ | 90 | Two CLI replay tests for a one-run offset on the first enabled slice and invalid settings before IQ or decoder startup. |
| [#179](https://github.com/EdmundLimBoEn/tdigi/pull/179) | [`ace4e946e3472a66bc8cfbf378a3cef41ea62120`](https://github.com/EdmundLimBoEn/tdigi/commit/ace4e946e3472a66bc8cfbf378a3cef41ea62120) | 693¹ | 90 | KiwiSDR preset tests covered the negotiated rate, explicit edits, disabled modes and independent receiver dials. |
| [#253](https://github.com/EdmundLimBoEn/tdigi/pull/253) | [`75dde0078490f742d16ff880f9af1e175bd89a05`](https://github.com/EdmundLimBoEn/tdigi/commit/75dde0078490f742d16ff880f9af1e175bd89a05) | 695² | 90 | 17 CLI tests and four core tests for one-run CW enablement, conflicts, mode profiles and hidden Kiwi modes. |
| [#171](https://github.com/EdmundLimBoEn/tdigi/pull/171) | [`3f20f396fb593ca8fbd856a51129ac8127cb987e`](https://github.com/EdmundLimBoEn/tdigi/commit/3f20f396fb593ca8fbd856a51129ac8127cb987e) | 689¹ | 90 | Nine CLI unit tests and two replay summaries covered both sides of the IQ center, rate changes and incomplete rows. |
| [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86) | [`1aa2e336225125f4651cf4436fd5e9e837eb58d9`](https://github.com/EdmundLimBoEn/tdigi/commit/1aa2e336225125f4651cf4436fd5e9e837eb58d9) | 691¹ | 90 | Five input timing tests including stalled delivery, cancellation during a read and swapped 24-bit IQ. |
| [#168](https://github.com/EdmundLimBoEn/tdigi/pull/168) | [`482e9e44ab49eb4c9f5a31fe996ccfe478593a8e`](https://github.com/EdmundLimBoEn/tdigi/commit/482e9e44ab49eb4c9f5a31fe996ccfe478593a8e) | 695¹ | 90 | Nine CLI and replay tests including CW line confidence, signed offsets and separation of independent slices. |
| [#70](https://github.com/EdmundLimBoEn/tdigi/pull/70) | [`b86e4aeafbf23e7d2ada4e4e82cdc1e87c521eb0`](https://github.com/EdmundLimBoEn/tdigi/commit/b86e4aeafbf23e7d2ada4e4e82cdc1e87c521eb0) | 688¹ | 90 | Eight CLI unit tests, one TCI case, 21 JS8 tests and 18 live interruptions during helper setup. |
| [#256](https://github.com/EdmundLimBoEn/tdigi/pull/256) | [`845ff801946d954df7bb72958615331c7d25a5ba`](https://github.com/EdmundLimBoEn/tdigi/commit/845ff801946d954df7bb72958615331c7d25a5ba) | 697² | 90 | 14 CLI unit tests and five JSONL integrations covered signed LSB frequencies, CW precision, escaped newlines and Kiwi receiver labels. |
| [#163](https://github.com/EdmundLimBoEn/tdigi/pull/163) | [`3b7d72beedd3bd6e130562a236989e560ca212a9`](https://github.com/EdmundLimBoEn/tdigi/commit/3b7d72beedd3bd6e130562a236989e560ca212a9) | 693¹ | 90 | Four CLI and four replay tests for slice status, including a combined FT4 and FT8 decode with exact messages. |
| [#72](https://github.com/EdmundLimBoEn/tdigi/pull/72) | [`0618877f072a2aab4fc8456e945714de15eee5da`](https://github.com/EdmundLimBoEn/tdigi/commit/0618877f072a2aab4fc8456e945714de15eee5da) | 688¹ | 90 | Two USB audio tests checked the full passband at startup and on dial changes. |
| [#252](https://github.com/EdmundLimBoEn/tdigi/pull/252) | [`d657938232a3c17b77c12bfd21c69f6f84ebf857`](https://github.com/EdmundLimBoEn/tdigi/commit/d657938232a3c17b77c12bfd21c69f6f84ebf857) | 693² | 90 | Ten CLI unit tests, four waterfall integrations and one core length check covered signed IQ, truncated captures, cancellation and image cleanup. |
| [#242](https://github.com/EdmundLimBoEn/tdigi/pull/242) | [`541f67161080b8ffd3d106ebc9ddf0aea02027bd`](https://github.com/EdmundLimBoEn/tdigi/commit/541f67161080b8ffd3d106ebc9ddf0aea02027bd) | 703¹ | 90 | 19 CLI unit tests and six integrations covered receiver readback, loss of a Kiwi session, private input and unchanged replay output. |
| [#301](https://github.com/EdmundLimBoEn/tdigi/pull/301) | [`74de524fb5bbcf5e46e692044c9dfc1e3e01a9ca`](https://github.com/EdmundLimBoEn/tdigi/commit/74de524fb5bbcf5e46e692044c9dfc1e3e01a9ca) | 688¹ | 90 | 14 TCI driver tests, one CLI test and 100 loopback checks covering active PTT, changes between writes and healthy controls. |
| [#302](https://github.com/EdmundLimBoEn/tdigi/pull/302) | [`b9ac3f09af078a93b5b5bcbe124d1711d355ee1b`](https://github.com/EdmundLimBoEn/tdigi/commit/b9ac3f09af078a93b5b5bcbe124d1711d355ee1b) | 687¹ | 91 | 37 picker tests and 15 focused UI checks covered TCI and SmartSDR audio, JS8 slice planning and unchanged IQ offset controls. |
| [#233](https://github.com/EdmundLimBoEn/tdigi/pull/233) | [`45817836dd0f364c9584b255eb8b6fc52bb37de1`](https://github.com/EdmundLimBoEn/tdigi/commit/45817836dd0f364c9584b255eb8b6fc52bb37de1) | 694² | 90 | Eight CLI unit tests and eight spectrum integrations checked zoom resolution, alias rejection, truncated input, interruption and closed output pipes. |
| [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304) | [`f2ea97814af7906f608d0807b2cc057c075924bb`](https://github.com/EdmundLimBoEn/tdigi/commit/f2ea97814af7906f608d0807b2cc057c075924bb) | 687¹ | 90 | 12 TCI driver tests, two CLI tests and 50 loopback checks. Invalid modulation made no connection and left the VFO alone. |
| [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80) | [`c9d8715f803534418b6e4f022c7c6af70bd50ae0`](https://github.com/EdmundLimBoEn/tdigi/commit/c9d8715f803534418b6e4f022c7c6af70bd50ae0) | 692¹ | 90 | The receiver now matches the timestamped continuous decoder. Six focused tests covered completed slots before a hard read failure, unverified tuning, RTTY tails, retaining both errors and retry behavior. |
| [#164](https://github.com/EdmundLimBoEn/tdigi/pull/164) | [`cee4f982a51b7f756310a56589e0c84eeb916423`](https://github.com/EdmundLimBoEn/tdigi/commit/cee4f982a51b7f756310a56589e0c84eeb916423) | 690¹ | 90 | Six focused tests checked Olivia submodes in ADIF and logged QSOs, confirmation across imported sources, invalid separators and mode mismatches, UTC handling and the award index. |
| [#272](https://github.com/EdmundLimBoEn/tdigi/pull/272) | [`f7d578810511974bbf17f9a74f2144da6d6db54c`](https://github.com/EdmundLimBoEn/tdigi/commit/f7d578810511974bbf17f9a74f2144da6d6db54c) | 695² | 90 | Eight CLI unit and nine lookup tests passed. The offline lookup uses the updated shared mode parser for JS8 speeds and Olivia16, respects exact and portable CTY matches, and leaves ADIF and QRZ records unchanged. |
| [#235](https://github.com/EdmundLimBoEn/tdigi/pull/235) | [`e7fddaf9e1aa11f7d32f3f305f5603076dd4b0b4`](https://github.com/EdmundLimBoEn/tdigi/commit/e7fddaf9e1aa11f7d32f3f305f5603076dd4b0b4) | 693² | 90 | Eight CLI unit tests and seven probe tests passed. Both default PATH lookup and an explicit executable launched the installed `/usr/bin/jt9` help successfully and left an empty temporary directory. |
| [#305](https://github.com/EdmundLimBoEn/tdigi/pull/305) | [`ebd7132431f8add23498b47872ae5a19b8e3ce72`](https://github.com/EdmundLimBoEn/tdigi/commit/ebd7132431f8add23498b47872ae5a19b8e3ce72) | 686¹ | 90 | On main, all 30 nonempty queue trials shortened the settling interval. Both protocols passed 120 retunes across six queue depths, with the correct first block, sample index and discard count. |
| [#236](https://github.com/EdmundLimBoEn/tdigi/pull/236) | [`65273d752e87b3d8ffc8358bb620f536e7ccc8c4`](https://github.com/EdmundLimBoEn/tdigi/commit/65273d752e87b3d8ffc8358bb620f536e7ccc8c4) | 694² | 90 | Eight CLI unit and eight helper tests passed. The real `/usr/bin/js8` decoded the Normal reference frame and the local text helper reported protocol 2 both with explicit paths and via PATH. Both temporary directories were empty at exit. |
| [#306](https://github.com/EdmundLimBoEn/tdigi/pull/306) | [`0fe3d42ad0099d8a02c7455b37b0696d140959f2`](https://github.com/EdmundLimBoEn/tdigi/commit/0fe3d42ad0099d8a02c7455b37b0696d140959f2) | 687¹ | 90 | Five pseudo-terminal radio models passed 195 interrupted starts with zero extra commands. The 31 controls retained real timeouts, rejected malformed replies and reached audio setup after good replies. Main had 26 timeout exits and 11 extra requests. |
| [#204](https://github.com/EdmundLimBoEn/tdigi/pull/204) | [`566d1070b59633a0c817bbac96e62368c9c45f7b`](https://github.com/EdmundLimBoEn/tdigi/commit/566d1070b59633a0c817bbac96e62368c9c45f7b) | 691² | 90 | Eight CLI unit, five command and four hidden-Kiwi tests passed. The compiled command returned 29 data rows for each version-1 TCI and OpenHPSDR example and rejected the six legacy examples without modifying any input. |
| [#307](https://github.com/EdmundLimBoEn/tdigi/pull/307) | [`14464e4f139085ea07bad513ce806ccec60ed093`](https://github.com/EdmundLimBoEn/tdigi/commit/14464e4f139085ea07bad513ce806ccec60ed093) | 687¹ | 90 | 140 CLI trials passed across both protocols. All 60 valid Protocol 1 cases reached the expected stop, 10 Protocol 2 cases saw the busy reply, and 70 invalid endpoints were rejected. Nine core and two CLI tests also passed. |
| [#247](https://github.com/EdmundLimBoEn/tdigi/pull/247) | [`450a6a8b5fe3f6d4028588c5157ed0316ec8ba7e`](https://github.com/EdmundLimBoEn/tdigi/commit/450a6a8b5fe3f6d4028588c5157ed0316ec8ba7e) | 691² | 90 | Ten CLI units, three awards integration checks and five desktop cases passed. Invalid ADIF stops before receiver setup. Entity labels remain opt-in and JS8 uses the complete frame sender. |
| [#254](https://github.com/EdmundLimBoEn/tdigi/pull/254) | [`2bff32a917401594d87f68243a911b12cce8893e`](https://github.com/EdmundLimBoEn/tdigi/commit/2bff32a917401594d87f68243a911b12cce8893e) | 701² | 90 | All 15 WAV checks passed, including streaming and cancellation, chunk padding, partial frames, unsupported formats, truncation and invalid samples during a skip. |
| [#165](https://github.com/EdmundLimBoEn/tdigi/pull/165) | [`38afb8ef95660c35fc0c017a274de21a17c5ec2b`](https://github.com/EdmundLimBoEn/tdigi/commit/38afb8ef95660c35fc0c017a274de21a17c5ec2b) | 692² | 90 | Nine core tests and the desktop picker check passed for saved Kiwi filter cuts, mode changes, constrained companion slices and changing receiver. |
| [#189](https://github.com/EdmundLimBoEn/tdigi/pull/189) | [`a36cd56785a3a7c8065b88ff95bea892758cad48`](https://github.com/EdmundLimBoEn/tdigi/commit/a36cd56785a3a7c8065b88ff95bea892758cad48) | 687² | 95 | The desktop connection test and 14 Kiwi UI tests passed. Only a new reading from the current primary receiver can change the displayed sample rate. |
| [#201](https://github.com/EdmundLimBoEn/tdigi/pull/201) | [`51516ef7ae7100de47add1812d13ab2dd804a4c3`](https://github.com/EdmundLimBoEn/tdigi/commit/51516ef7ae7100de47add1812d13ab2dd804a4c3) | 686² | 90 | The Cargo, Tauri, Arch package and desktop entry descriptions agree. Checked the command metadata, executable, PKGBUILD syntax and 11 local links and anchors. |
| [#181](https://github.com/EdmundLimBoEn/tdigi/pull/181) | [`52a07c15250aaeb626c24c26bd0d52efad3fdd8a`](https://github.com/EdmundLimBoEn/tdigi/commit/52a07c15250aaeb626c24c26bd0d52efad3fdd8a) | 689² | 90 | The real test writer passed 50 trials with a concurrent fork. All 50 old-writer controls hit ETXTBSY while the child held the open file and all 50 ran when it exited. Core, desktop and replay checks passed. |
| [#237](https://github.com/EdmundLimBoEn/tdigi/pull/237) | [`78b0121e8cc8210e30c56028185c6f82112e3e81`](https://github.com/EdmundLimBoEn/tdigi/commit/78b0121e8cc8210e30c56028185c6f82112e3e81) | 687² | 90 | The stalled daemon and immediate disconnect tests passed. Ten repetitions of each also passed in the combined radio build at `2bd9fe612b738116093ee362b4034816085b274b`. |
| [#219](https://github.com/EdmundLimBoEn/tdigi/pull/219) | [`09affef45b947d88651c92d99ae30ff2a9006c5b`](https://github.com/EdmundLimBoEn/tdigi/commit/09affef45b947d88651c92d99ae30ff2a9006c5b) | 687² | 90 | The two release deadline cases also passed ten times each with the four related Hamlib changes. |
| [#225](https://github.com/EdmundLimBoEn/tdigi/pull/225) | [`9ffac96d55a38233e62030346d477c67f728b78d`](https://github.com/EdmundLimBoEn/tdigi/commit/9ffac96d55a38233e62030346d477c67f728b78d) | 690¹ | 90 | Four readback tests passed ten times each, both alone and with #219, #220, #237 and #292. The mock now reads its own lines. |
| [#234](https://github.com/EdmundLimBoEn/tdigi/pull/234) | [`01ff4b6d2088058aadc56e51273c4315d15b8afc`](https://github.com/EdmundLimBoEn/tdigi/commit/01ff4b6d2088058aadc56e51273c4315d15b8afc) | 689² | 90 | Three core, four desktop and six UI checks covered SWL records, QRZ identifiers and award refresh. |
| [#308](https://github.com/EdmundLimBoEn/tdigi/pull/308) | [`a243abb551ed8a9c7e78b762150fa83f6c621ae6`](https://github.com/EdmundLimBoEn/tdigi/commit/a243abb551ed8a9c7e78b762150fa83f6c621ae6) | 687¹ | 90 | 144 startup and eight live mode checks passed on virtual ALSA devices. Changing the spelling alone produced no extra dial change. |
| [#206](https://github.com/EdmundLimBoEn/tdigi/pull/206) | [`2b99c10c9589cf793423481814651e97c1b15c95`](https://github.com/EdmundLimBoEn/tdigi/commit/2b99c10c9589cf793423481814651e97c1b15c95) | 690² | 91 | Three core, one desktop and ten UI checks covered fractional bands, bad imports and the received frequency including DF. |
| [#169](https://github.com/EdmundLimBoEn/tdigi/pull/169) | [`8c83dd9b68c8239fc307e16c769faa2a4fda7655`](https://github.com/EdmundLimBoEn/tdigi/commit/8c83dd9b68c8239fc307e16c769faa2a4fda7655) | 690² | 90 | Conflicting locations could not inherit a confirmation. Compatible grid details and legacy corrections still worked. |
| [#170](https://github.com/EdmundLimBoEn/tdigi/pull/170) | [`db888777411cc882c703ff5a1b8d9744ada15bb2`](https://github.com/EdmundLimBoEn/tdigi/commit/db888777411cc882c703ff5a1b8d9744ada15bb2) | 689² | 91 | An unusable timestamp path preserved contacts on sync and clear. Successful updates advanced the timestamp. |
| [#238](https://github.com/EdmundLimBoEn/tdigi/pull/238) | [`0a88fb4d316d9d607c2544fac1a6c8baca7c87d9`](https://github.com/EdmundLimBoEn/tdigi/commit/0a88fb4d316d9d607c2544fac1a6c8baca7c87d9) | 687² | 90 | Qt 6.4.2 generated 4,642 packets. All 3,714 supported packets decoded. All 928 unsupported modes and 241,408 truncated prefixes were rejected. |
| [#239](https://github.com/EdmundLimBoEn/tdigi/pull/239) | [`2695d24d456562adc95d8147189c34d16d73fbeb`](https://github.com/EdmundLimBoEn/tdigi/commit/2695d24d456562adc95d8147189c34d16d73fbeb) | 690² | 90 | Four JS8 failure and retry checks passed five times each. Replay marked incomplete headers on stderr and kept checksum failures out of decoded output. |
| [#309](https://github.com/EdmundLimBoEn/tdigi/pull/309) | [`ef88808d3f996ae647556d50fbc1ae352f63ea52`](https://github.com/EdmundLimBoEn/tdigi/commit/ef88808d3f996ae647556d50fbc1ae352f63ea52) | 686¹ | 90 | All 675 timing cases and the native Linux release smoke passed. The desktop measured 40 produced, 32 delivered and 32 drawn. |
| [#246](https://github.com/EdmundLimBoEn/tdigi/pull/246) | [`7cdf9e2d59215317178096011212c3f3f40e156f`](https://github.com/EdmundLimBoEn/tdigi/commit/7cdf9e2d59215317178096011212c3f3f40e156f) | 688² | 90 | Both depth tests passed twice. Invalid live and replay options failed before opening a source. Replay passed the requested depth without rewriting YAML. |
| [#310](https://github.com/EdmundLimBoEn/tdigi/pull/310) | [`75b0d9dcae4783c3c20be1de453412bc1cbdc7df`](https://github.com/EdmundLimBoEn/tdigi/commit/75b0d9dcae4783c3c20be1de453412bc1cbdc7df) | 687¹ | 90 | All 75 fitting presets kept their selected sample rate. The 25 too-wide plans left the saved profile and revision unchanged. |
| [#248](https://github.com/EdmundLimBoEn/tdigi/pull/248) | [`fb8e4be5f80c37ef7c1c450b4da3f3ada3eaad81`](https://github.com/EdmundLimBoEn/tdigi/commit/fb8e4be5f80c37ef7c1c450b4da3f3ada3eaad81) | 686² | 90 | The CW feed kept the lower confidence whether the uncertain character arrived first or last. The 0.5 boundary stayed unflagged. |
| [#250](https://github.com/EdmundLimBoEn/tdigi/pull/250) | [`60047a340c5444140b39f7e2a685c1e1c6e603b5`](https://github.com/EdmundLimBoEn/tdigi/commit/60047a340c5444140b39f7e2a685c1e1c6e603b5) | 686² | 90 | The focused feed test kept CW lines separate across reconnects, receiver changes and frequency changes. |
| [#257](https://github.com/EdmundLimBoEn/tdigi/pull/257) | [`9741c9d3e26d534cee6acbafe0361edd0f6a4f21`](https://github.com/EdmundLimBoEn/tdigi/commit/9741c9d3e26d534cee6acbafe0361edd0f6a4f21) | 689² | 90 | Repeated the three JS8 frame, byte and sender limits ten times each. All three opt-in JS8 IQ tests passed. |
| [#258](https://github.com/EdmundLimBoEn/tdigi/pull/258) | [`398346d2d907f6d52b13cd4c2007351f7f49693a`](https://github.com/EdmundLimBoEn/tdigi/commit/398346d2d907f6d52b13cd4c2007351f7f49693a) | 687² | 90 | Repeated the CW queue limit and lost-text tests five times each. The feed test also passed. |
| [#259](https://github.com/EdmundLimBoEn/tdigi/pull/259) | [`c6d694e125a5a827fdf081ea6592f28e005dac63`](https://github.com/EdmundLimBoEn/tdigi/commit/c6d694e125a5a827fdf081ea6592f28e005dac63) | 687² | 90 | Repeated the MM/AM lookup matrix five times, including mobile suffixes, operating prefixes and exact non-DXCC entries. |
| [#260](https://github.com/EdmundLimBoEn/tdigi/pull/260) | [`0cbd3364bb7c6a30bc430faa0346e5c4c43c014d`](https://github.com/EdmundLimBoEn/tdigi/commit/0cbd3364bb7c6a30bc430faa0346e5c4c43c014d) | 687² | 90 | Ten conflict, failed-save and retry cycles preserved the existing ADIF and QRZ data. |
| [#261](https://github.com/EdmundLimBoEn/tdigi/pull/261) | [`ca7e0048049382a8658c1b7f0503245d171b915e`](https://github.com/EdmundLimBoEn/tdigi/commit/ca7e0048049382a8658c1b7f0503245d171b915e) | 686² | 93 | All three frequency editor tests passed separately, including region changes and preserved imported rows. |
| [#263](https://github.com/EdmundLimBoEn/tdigi/pull/263) | [`ed30e5665e08ab7a974e8eafa29041625b6a9641`](https://github.com/EdmundLimBoEn/tdigi/commit/ed30e5665e08ab7a974e8eafa29041625b6a9641) | 687² | 90 | Repeated the area-digit checks five times and decoded all four FT8/FT4 loopbacks with bundled jt9. |
| [#265](https://github.com/EdmundLimBoEn/tdigi/pull/265) | [`b514eec2b78953942e2ea57eaa350daaa9082199`](https://github.com/EdmundLimBoEn/tdigi/commit/b514eec2b78953942e2ea57eaa350daaa9082199) | 689² | 91 | TCI refused 12 mismatches before encoder lookup and passed 12 matches to a dummy encoder. All 11 transmit UI tests and the bundled jt9 loopback passed. |
| [#311](https://github.com/EdmundLimBoEn/tdigi/pull/311) | [`6a93114980b41d844edbcdad7800666ae549cb6f`](https://github.com/EdmundLimBoEn/tdigi/commit/6a93114980b41d844edbcdad7800666ae549cb6f) | 688² | 90 | SmartSDR passed 270 loopback checks for busy, missing and changing interlock status, receive mode and matching slices. |
| [#267](https://github.com/EdmundLimBoEn/tdigi/pull/267) | [`09390414534b13e8834cec79a4168d1145a18398`](https://github.com/EdmundLimBoEn/tdigi/commit/09390414534b13e8834cec79a4168d1145a18398) | 688² | 90 | Both short free-text regressions passed five times each. A callsign-shaped word alone supplied neither a sender nor a live spot. |
| [#268](https://github.com/EdmundLimBoEn/tdigi/pull/268) | [`7197a4e2f83fffe646cf535ba2914e11595dabd9`](https://github.com/EdmundLimBoEn/tdigi/commit/7197a4e2f83fffe646cf535ba2914e11595dabd9) | 689² | 90 | All three bundled waveform tests passed, including 128 seeded messages. The Rust FT8 and FT4 loopback passed alongside 15 checks for portable calls, CQ and signed zero. |
| [#270](https://github.com/EdmundLimBoEn/tdigi/pull/270) | [`c8674d39045a0fe33d8d83f091173a692866d4d7`](https://github.com/EdmundLimBoEn/tdigi/commit/c8674d39045a0fe33d8d83f091173a692866d4d7) | 688² | 90 | Repeated both dual-watch import and reload tests five times each. The active plan and stored files survived rejection, and single-receiver retry succeeded. |
| [#271](https://github.com/EdmundLimBoEn/tdigi/pull/271) | [`fcef9389dbfb7fe71857f24f392cebefb8bbf3f7`](https://github.com/EdmundLimBoEn/tdigi/commit/fcef9389dbfb7fe71857f24f392cebefb8bbf3f7) | 688² | 90 | Repeated both silent-PCM cases five times each. Silence left simulated PTT untouched and preserved consent. The bundled FT8 and FT4 loopback passed. |
| [#312](https://github.com/EdmundLimBoEn/tdigi/pull/312) | [`e92441853c39d02d1c5838835fa771bf21ee2537`](https://github.com/EdmundLimBoEn/tdigi/commit/e92441853c39d02d1c5838835fa771bf21ee2537) | 686² | 91 | All 648 simulated selections kept the intended driver, settings, rate and center frequency. The combined picker also passed 129 UI tests. |
| [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69) | [`78d2b01c26b3fea95fb9cf8d129defb94ec49b48`](https://github.com/EdmundLimBoEn/tdigi/commit/78d2b01c26b3fea95fb9cf8d129defb94ec49b48) | 701² | 90 | The 32 WSJT-X cases passed three times each. They cover changing listeners under load, queued contacts, retuning and Close delivery. |
| [#276](https://github.com/EdmundLimBoEn/tdigi/pull/276) | [`6abdfaa8842aa376b445a2653e97efd737067ad4`](https://github.com/EdmundLimBoEn/tdigi/commit/6abdfaa8842aa376b445a2653e97efd737067ad4) | 690² | 94 | Twenty repeated contention, shutdown and error checks plus 13 focused UI tests passed. Accepted work survived caller disconnects. |
| [#87](https://github.com/EdmundLimBoEn/tdigi/pull/87) | [`6cf24e69e284ebc15973ec89b0bfeb99b71a934a`](https://github.com/EdmundLimBoEn/tdigi/commit/6cf24e69e284ebc15973ec89b0bfeb99b71a934a) | 686² | 90 | Three SoapySDR CLI tests and seven core cases passed with the feature enabled. The combined #245 fixture also passed all three CLI tests. |
| [#278](https://github.com/EdmundLimBoEn/tdigi/pull/278) | [`a3d76308ed070a9fdbcaaa817bc2801d5256b414`](https://github.com/EdmundLimBoEn/tdigi/commit/a3d76308ed070a9fdbcaaa817bc2801d5256b414) | 689² | 90 | A 10,000-contact ADIF import preserved every DXCC and QRZ log ID. The parser rejected 7,500 individually damaged multiline records. All three boundary tests passed five times each. |
| [#93](https://github.com/EdmundLimBoEn/tdigi/pull/93) | [`6bf1738d4233f213e2518e75cf7c00bd09446785`](https://github.com/EdmundLimBoEn/tdigi/commit/6bf1738d4233f213e2518e75cf7c00bd09446785) | 690² | 90 | Repeated four sender regressions five times each. Three opt-in JS8 tests covered IQ replay at all four speeds and checked frame assembly, CQ, directed text and checksum handling. |
| [#313](https://github.com/EdmundLimBoEn/tdigi/pull/313) | [`cbf28cf7468bd3d2de319b5193b5d4ca1e1cfd8e`](https://github.com/EdmundLimBoEn/tdigi/commit/cbf28cf7468bd3d2de319b5193b5d4ca1e1cfd8e) | 686² | 91 | Across 12 presets, five channels and four rates, the validator rejected 47 of 240 choices on main and accepted all 193 offered by the corrected form. |
| [#314](https://github.com/EdmundLimBoEn/tdigi/pull/314) | [`0855e8d2d5e6cceb5b2cf3981dfbdb68f675c041`](https://github.com/EdmundLimBoEn/tdigi/commit/0855e8d2d5e6cceb5b2cf3981dfbdb68f675c041) | 686² | 90 | In WebKitGTK, all 24 uncertain rows had a visible warning, tooltip and accessible label. No normal row was marked. All 48 message texts stayed intact. |
| [#105](https://github.com/EdmundLimBoEn/tdigi/pull/105) | [`44e5d4165c6164921e46866f84ca8f3b6973f2a9`](https://github.com/EdmundLimBoEn/tdigi/commit/44e5d4165c6164921e46866f84ca8f3b6973f2a9) | 687² | 90 | Eight CLI replay failures named the right JS8 helper. The lookup test passed five times and three opt-in JS8 tests passed with the installed decoder. |
| [#65](https://github.com/EdmundLimBoEn/tdigi/pull/65) | [`511e13adf3fef6b5b1d84ceca53d17bc09d6d569`](https://github.com/EdmundLimBoEn/tdigi/commit/511e13adf3fef6b5b1d84ceca53d17bc09d6d569) | 694² | 90 | Eight clock tests passed three times. Three IQ replays across New Year preserved all 24 FT8 and FT4 messages and their times. |
| [#126](https://github.com/EdmundLimBoEn/tdigi/pull/126) | [`61f70015030c4c290d11c0f875e9b8fda6cdfa7c`](https://github.com/EdmundLimBoEn/tdigi/commit/61f70015030c4c290d11c0f875e9b8fda6cdfa7c) | 691² | 90 | All 22 WSJT-X cases passed three times, including retry after a failed retune or short write, packet size boundaries and slice ID reuse. |
| [#73](https://github.com/EdmundLimBoEn/tdigi/pull/73) | [`38aaba60915eac775a0700212208f4d8e493881d`](https://github.com/EdmundLimBoEn/tdigi/commit/38aaba60915eac775a0700212208f4d8e493881d) | 690² | 90 | Repeated five tail, cancellation and device-loss cases three times. Combined IQ replay also passed with normal and stalled listening. |
| [#127](https://github.com/EdmundLimBoEn/tdigi/pull/127) | [`2dc69ed7f249a9af4088a7e8a526589a69893a2d`](https://github.com/EdmundLimBoEn/tdigi/commit/2dc69ed7f249a9af4088a7e8a526589a69893a2d) | 687² | 90 | Ten mid-session enable runs announced quiet WSJT-X slices in session order. |
| [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98) | [`293f84b221c896cd9c3ba6181c5a13f4c75e7e59`](https://github.com/EdmundLimBoEn/tdigi/commit/293f84b221c896cd9c3ba6181c5a13f4c75e7e59) | 699² | 90 | All 23 monitor tests passed three times. Five callback mute checks and combined replay with a stalled monitor passed. |
| [#131](https://github.com/EdmundLimBoEn/tdigi/pull/131) | [`fa0af10d6d8125a4069df69aee99edf426f276d9`](https://github.com/EdmundLimBoEn/tdigi/commit/fa0af10d6d8125a4069df69aee99edf426f276d9) | 687² | 90 | Ten loopback runs cancelled the old request after Stop and re-enable, then accepted a new request. |
| [#138](https://github.com/EdmundLimBoEn/tdigi/pull/138) | [`e9d9855cbc7fd873fb5904a2ae32fa1816405546`](https://github.com/EdmundLimBoEn/tdigi/commit/e9d9855cbc7fd873fb5904a2ae32fa1816405546) | 688² | 90 | Two watchdog and release tests passed 20 times each, including output that could not be confirmed stopped. |
| [#125](https://github.com/EdmundLimBoEn/tdigi/pull/125) | [`59d5435c2dd53588b13dd074ae82bc0a1c9b61fb`](https://github.com/EdmundLimBoEn/tdigi/commit/59d5435c2dd53588b13dd074ae82bc0a1c9b61fb) | 688² | 91 | Thirty device and end-of-replay checks, 39 Listen UI tests and combined replay with a stalled monitor passed. |
| [#139](https://github.com/EdmundLimBoEn/tdigi/pull/139) | [`90f61ce4837bc89da5265e1eaf03abc32986e121`](https://github.com/EdmundLimBoEn/tdigi/commit/90f61ce4837bc89da5265e1eaf03abc32986e121) | 687² | 90 | Ten save and restore runs covered five IC-7760 subreceiver dials each, including hidden modes and edited working frequencies. |
| [#129](https://github.com/EdmundLimBoEn/tdigi/pull/129) | [`99c6e22140644e083f66ca21b0f4e160c35413de`](https://github.com/EdmundLimBoEn/tdigi/commit/99c6e22140644e083f66ca21b0f4e160c35413de) | 688² | 90 | At 1/48 level, jt9 recovered both FT4 messages in six mono sessions. The same quiet IQ control remained unchanged. Replay LSB labels need #295. |
| [#158](https://github.com/EdmundLimBoEn/tdigi/pull/158) | [`b0b74113d4cd31de92e32f977b712fa1563c9287`](https://github.com/EdmundLimBoEn/tdigi/commit/b0b74113d4cd31de92e32f977b712fa1563c9287) | 691² | 90 | Five local PSK Reporter timing cases passed five times each, covering expiry, retry, deduplication and future observations. |
| [#130](https://github.com/EdmundLimBoEn/tdigi/pull/130) | [`cb3f2783a33a8e74e2756783297a7c2bce6ccd21`](https://github.com/EdmundLimBoEn/tdigi/commit/cb3f2783a33a8e74e2756783297a7c2bce6ccd21) | 688² | 90 | Ten repeats of both reset and odd-close cases passed. A real TCP timeout preserved 4,091 pairs once. Finishing the last FT4 slot on an error also needs #80. |
| [#162](https://github.com/EdmundLimBoEn/tdigi/pull/162) | [`4c76a37542b9514f16c9c11fd9165f28122b0aee`](https://github.com/EdmundLimBoEn/tdigi/commit/4c76a37542b9514f16c9c11fd9165f28122b0aee) | 688² | 90 | Forty WSJT-X planner checks covered changing a client ID and multicast TTL together, plus changing the TTL alone. |
| [#135](https://github.com/EdmundLimBoEn/tdigi/pull/135) | [`18e77ac2b2cee008752d13bc2c5bacd805c67d93`](https://github.com/EdmundLimBoEn/tdigi/commit/18e77ac2b2cee008752d13bc2c5bacd805c67d93) | 687² | 90 | 54 save and reload cycles across 18 KiwiSDR profiles preserved every explicit plan and upgraded only the legacy default. |
| [#174](https://github.com/EdmundLimBoEn/tdigi/pull/174) | [`3a9baaa0bd8038217d6a09932b7e2806eb0c4572`](https://github.com/EdmundLimBoEn/tdigi/commit/3a9baaa0bd8038217d6a09932b7e2806eb0c4572) | 691² | 90 | Eight runs of five WSJT-X tests checked disconnects, a full queue, sibling IDs and heartbeat retries on ID reuse. |
| [#143](https://github.com/EdmundLimBoEn/tdigi/pull/143) | [`978a317fb6770a08c0eb3389de251252c7ba3909`](https://github.com/EdmundLimBoEn/tdigi/commit/978a317fb6770a08c0eb3389de251252c7ba3909) | 687² | 90 | All 62,400 stereo frames matched in 26 virtual ALSA captures. Ten test runs also covered each padding byte. |
| [#184](https://github.com/EdmundLimBoEn/tdigi/pull/184) | [`f36f1eb4236a10e0769033469e0b894e77cfd05e`](https://github.com/EdmundLimBoEn/tdigi/commit/f36f1eb4236a10e0769033469e0b894e77cfd05e) | 688² | 90 | All 29,564 DXCC queries matched. Bundled load used 31,682 allocations versus 149,930 with unchanged parsing on #151. |
| [#151](https://github.com/EdmundLimBoEn/tdigi/pull/151) | [`f9c2e72de033452e17d9a790980b41312f22e01e`](https://github.com/EdmundLimBoEn/tdigi/commit/f9c2e72de033452e17d9a790980b41312f22e01e) | 690² | 90 | 32 UTC boundary checks passed. The same recording replayed at UTC, +08 and −08 produced all 24 expected FT4 and FT8 messages across New Year. |
| [#186](https://github.com/EdmundLimBoEn/tdigi/pull/186) | [`7718a6f1c135f93ed38b6e3007589daaae0827c8`](https://github.com/EdmundLimBoEn/tdigi/commit/7718a6f1c135f93ed38b6e3007589daaae0827c8) | 687² | 90 | Eight failed retunes left the saved receiver intact through a station edit, reporter revocation and reload. |
| [#152](https://github.com/EdmundLimBoEn/tdigi/pull/152) | [`6a22441d47cc88e16213f74b32d333c5298bca69`](https://github.com/EdmundLimBoEn/tdigi/commit/6a22441d47cc88e16213f74b32d333c5298bca69) | 687² | 90 | Both loopback receivers connected at 12, 20.25 and 24 kHz primary rates. All three invalid secondary slices failed before either connection. |
| [#193](https://github.com/EdmundLimBoEn/tdigi/pull/193) | [`2d48e77441537880433b3b50393a341b53ea8fa8`](https://github.com/EdmundLimBoEn/tdigi/commit/2d48e77441537880433b3b50393a341b53ea8fa8) | 690² | 90 | 2,000 valid contacts retained their fields. All 3,000 damaged ADIF inputs were rejected, preventing 1,000 transfers of a confirmation to another call. |
| [#196](https://github.com/EdmundLimBoEn/tdigi/pull/196) | [`f2d7aec62d646c133321c5cf24893677a810c010`](https://github.com/EdmundLimBoEn/tdigi/commit/f2d7aec62d646c133321c5cf24893677a810c010) | 690² | 90 | 15 loopback and formatting checks passed. Numbered diagnostics stayed stable across reconnects and kept private URLs out of the terminal. |
| [#175](https://github.com/EdmundLimBoEn/tdigi/pull/175) | [`ae4f216d0714165993137682a0f301125a102088`](https://github.com/EdmundLimBoEn/tdigi/commit/ae4f216d0714165993137682a0f301125a102088) | 687² | 90 | 36 reconnect and rate-change checks cleared only the affected KiwiSDR waterfall. The slow consumer test passed five runs. |
| [#198](https://github.com/EdmundLimBoEn/tdigi/pull/198) | [`ff106bba0cf78abe2968a81869946960901f6d96`](https://github.com/EdmundLimBoEn/tdigi/commit/ff106bba0cf78abe2968a81869946960901f6d96) | 689² | 90 | All 1,024 Unicode and timing variants matched Qt byte for byte over loopback UDP. All 195 control-character cases stopped at the encoder. |
| [#183](https://github.com/EdmundLimBoEn/tdigi/pull/183) | [`82e18325fbea1a565a242715c82ff1b448d3b56c`](https://github.com/EdmundLimBoEn/tdigi/commit/82e18325fbea1a565a242715c82ff1b448d3b56c) | 691² | 90 | Five local retune cases passed five times each. Old IQ could not verify a tune, and queued refusals prevented a new request. |
| [#221](https://github.com/EdmundLimBoEn/tdigi/pull/221) | [`f88f8164249b2606b4d157cd6787a878f5c37b62`](https://github.com/EdmundLimBoEn/tdigi/commit/f88f8164249b2606b4d157cd6787a878f5c37b62) | 689² | 90 | 1,440 planning results matched across ten bands and three regions. The planner rejected all 360 invalid configurations, up from six. |
| [#211](https://github.com/EdmundLimBoEn/tdigi/pull/211) | [`3ab36750293fda1a4ede5afcde76ff0f6a28c951`](https://github.com/EdmundLimBoEn/tdigi/commit/3ab36750293fda1a4ede5afcde76ff0f6a28c951) | 693² | 90 | Five complete FT4 slots survived ten Listen retunes and decoded exactly once with jt9. Short and unverified intervals produced no messages. |
| [#231](https://github.com/EdmundLimBoEn/tdigi/pull/231) | [`c2a8ef2ef8d2f8a955dfb2518fca6517ca8bb63e`](https://github.com/EdmundLimBoEn/tdigi/commit/c2a8ef2ef8d2f8a955dfb2518fca6517ca8bb63e) | 686² | 90 | The real JS8 pair passed all three IQ tests. The CLI rejected five faulty text helpers that had passed on main. |
| [#110](https://github.com/EdmundLimBoEn/tdigi/pull/110) | [`349d0c7c23fe4ca1727f952e9300e4ecb75e9b31`](https://github.com/EdmundLimBoEn/tdigi/commit/349d0c7c23fe4ca1727f952e9300e4ecb75e9b31) | 686² | 90 | 18 AppImage and Windows cache cases passed. The Linux null audio test timed out once, then passed five repeats and the full rerun. |
| [#232](https://github.com/EdmundLimBoEn/tdigi/pull/232) | [`61eb95eac1d057890a5d2155dc97d9cfc57d9caa`](https://github.com/EdmundLimBoEn/tdigi/commit/61eb95eac1d057890a5d2155dc97d9cfc57d9caa) | 698² | 90 | On main, three of four loopback runs duplicated CQ TEST on another dial. All four kept only the real 700 Hz call here. Six timing cases agreed with exact counts. |
| [#315](https://github.com/EdmundLimBoEn/tdigi/pull/315) | [`67f8056c27f1a9cafd94040370574d2a50f16064`](https://github.com/EdmundLimBoEn/tdigi/commit/67f8056c27f1a9cafd94040370574d2a50f16064) | 686² | 92 | 39 WebKit checks followed the displayed dial, cleared off-band and restored the saved band after Stop. A custom 7.225 MHz Region 2 dial retained its 40 m label. |
| [#316](https://github.com/EdmundLimBoEn/tdigi/pull/316) | [`357e1cf433a22d8ba7c32c31ccd2f8cabf2a8e99`](https://github.com/EdmundLimBoEn/tdigi/commit/357e1cf433a22d8ba7c32c31ccd2f8cabf2a8e99) | 686² | 90 | Seven WebKit cases blocked six unsupported band changes and kept all 12 valid requests. File replay stayed disabled. |
| [#108](https://github.com/EdmundLimBoEn/tdigi/pull/108) | [`16031ef5d88524e920a15bab67e8462226b6515f`](https://github.com/EdmundLimBoEn/tdigi/commit/16031ef5d88524e920a15bab67e8462226b6515f) | 686² | 90 | Both native Stop tests passed six times each with SoapySDR. They covered decoder discovery at startup and while already receiving. |
| [#157](https://github.com/EdmundLimBoEn/tdigi/pull/157) | [`7858a418471a5f003f80b24fd5166e3dcd046b64`](https://github.com/EdmundLimBoEn/tdigi/commit/7858a418471a5f003f80b24fd5166e3dcd046b64) | 687² | 90 | Four RTL-TCP trials and the native SoapySDR contract passed. The tests distinguish a requested center from a verified retune. |
| [#240](https://github.com/EdmundLimBoEn/tdigi/pull/240) | [`bb594d75b7e075f7800f757ed1b72d41e436b666`](https://github.com/EdmundLimBoEn/tdigi/commit/bb594d75b7e075f7800f757ed1b72d41e436b666) | 688² | 90 | Three retune runs with real JS8 helpers handled all four speeds without jt9. Plans with FT8 or FT4 still rejected a failed jt9 probe. |
| [#255](https://github.com/EdmundLimBoEn/tdigi/pull/255) | [`cf187a8eff1e9177e0134a6e3eb6e9c8f1a18697`](https://github.com/EdmundLimBoEn/tdigi/commit/cf187a8eff1e9177e0134a6e3eb6e9c8f1a18697) | 687² | 90 | The real jt9 decoded six exact-length FT4 slots that main missed, from 12,050 to 240,000 samples/s. All six one-sample-short recordings stayed excluded. |
| [#262](https://github.com/EdmundLimBoEn/tdigi/pull/262) | [`75656b300ccc83e40b92ab09a703d9ef8da55e56`](https://github.com/EdmundLimBoEn/tdigi/commit/75656b300ccc83e40b92ab09a703d9ef8da55e56) | 687² | 90 | Two loopback receivers showed a false CQ on main. The fix kept C, X and QR separate. With a 100 Hz offset both copies of X survived. |
| [#217](https://github.com/EdmundLimBoEn/tdigi/pull/217) | [`00c0657b0b080040b74a367c56b38355299f1979`](https://github.com/EdmundLimBoEn/tdigi/commit/00c0657b0b080040b74a367c56b38355299f1979) | 688² | 90 | Three loopback sessions separated a 3,000-sample gap from a reconnect. All kept the delayed FT4 call local and admitted only the two current calls. |
| [#132](https://github.com/EdmundLimBoEn/tdigi/pull/132) | [`075fe1a9401160f74ed82280fd58ff032d4f4eb3`](https://github.com/EdmundLimBoEn/tdigi/commit/075fe1a9401160f74ed82280fd58ff032d4f4eb3) | 686² | 90 | 11 artifact selection checks and the release desktop smoke run passed. Cargo built outside the checkout and the script found the new executable without --app. |
| [#317](https://github.com/EdmundLimBoEn/tdigi/pull/317) | [`ddc7282cb7d88e5f310fb76de39a172922e4bbb8`](https://github.com/EdmundLimBoEn/tdigi/commit/ddc7282cb7d88e5f310fb76de39a172922e4bbb8) | 686² | 90 | With a 180 ms watchdog startup delay, main and #306 each lost the audio-start channel in all 12 trials. The updated fixture passed all 12 at 180 ms and all four at 240 ms. A late start at 380 ms failed with the worker error. The 25 desktop session tests and 138 release desktop tests passed. |
| [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318) | [`945805ed4e9256f652ec8cf238d8ea2033ecbdeb`](https://github.com/EdmundLimBoEn/tdigi/commit/945805ed4e9256f652ec8cf238d8ea2033ecbdeb) | 687² | 90 | After a frequency-only move, 48,000 CW output samples matched the no-retune control byte for byte. The desktop controller retained the +4 kHz decoder offset and the Listen filter in 27 live TCI changes. Virtual ALSA passed 16 rigctld and flrig changes in mono and stereo IQ. Five real `jt9` FT4 decodes kept the expected dial, sideband and timestamp. |
| [#319](https://github.com/EdmundLimBoEn/tdigi/pull/319) | [`21a0aa02e71c9e6662e4d9bc5f5835692b6dbe95`](https://github.com/EdmundLimBoEn/tdigi/commit/21a0aa02e71c9e6662e4d9bc5f5835692b6dbe95) | 687² | 90 | On main, TCI audio accepted both commands and stuck in tuning at startup and after three dial moves. The fix rejected both while tracking all four dials. Local DAX audio and IQ streams, CW playback and 6 kHz zoom on TCI IQ, 16 virtual USB mono and IQ retunes with rigctld and flrig, and 22 desktop control snapshots passed. No hardware. |
| [#320](https://github.com/EdmundLimBoEn/tdigi/pull/320) | [`3e9642588a7f1ab63c2901c7821906b33c435bbc`](https://github.com/EdmundLimBoEn/tdigi/commit/3e9642588a7f1ab63c2901c7821906b33c435bbc) | 686² | 90 | A skipped SmartSDR sequence number cost an extra intact packet on every one of 34 audio and IQ loss trials on main. All 200 loopback checks passed on this commit, including wrap at 15, changing payload sizes, consecutive gaps, repeats, cancellation before delivery and stream removal. The four-bit counter still gives no sample-loss estimate. |
| [#321](https://github.com/EdmundLimBoEn/tdigi/pull/321) | [`595ecd2965560979760656ab2c1954fc747458d4`](https://github.com/EdmundLimBoEn/tdigi/commit/595ecd2965560979760656ab2c1954fc747458d4) | 686² | 90 | Main joined four lines in one row despite correct decoder output. Synthetic IQ replays for RTTY, PSK31, Olivia 8/500 and 16/500 and two opposite-sideband controls passed 190 incremental feed checks on both filters, up from 62. Both interleaved slices and split or embedded CR, LF and CRLF retain their own text without changing the raw records. |
| [#322](https://github.com/EdmundLimBoEn/tdigi/pull/322) | [`8eec03b499958dc2070297740321312c1fb242df`](https://github.com/EdmundLimBoEn/tdigi/commit/8eec03b499958dc2070297740321312c1fb242df) | 686² | 90 | Arch ended the #127 and #198 smoke jobs with “Directory not empty” after the replay check. A late file recreated that error on 30/30 runs on main. On Linux 100/100 real directory races, 80 EXIT trap controls and the idle and FT8 portion of the native desktop smoke test passed. Two FT8 rows, 96 spectrum rows and no leftovers. The exact AppImage mutation was not run locally. |
| [#323](https://github.com/EdmundLimBoEn/tdigi/pull/323) | [`e742ec25df0e045e51724738037cae729ce77cc2`](https://github.com/EdmundLimBoEn/tdigi/commit/e742ec25df0e045e51724738037cae729ce77cc2) | 687² | 90 | The Apple Silicon job on #108 stopped at the SmartSDR write. A 45 ms scheduling pause after packet one reproduced the same failure 8/8 times on main. In a local build with the pause hook the revised loopback test passed 20/20 with the pause and 20/20 without. The production clock rejected all 12 late writes and accepted all 12 controls. The PR checks 26 ms lateness explicitly. All traffic stayed on loopback. |

¹ The workspace test command also used `--config 'profile.test.package.tdigi-core.opt-level=1'` to speed up signal processing while keeping debug assertions enabled.

² The workspace test command used the same tdigi-core option plus `--config 'profile.test.package.rustfft.opt-level=3'` for FFTs. Debug assertions remained enabled.

## Review guide

Main now includes [#52, native IC-705 control](https://github.com/EdmundLimBoEn/tdigi/pull/52)
at `442c5b37` and [#54, the stalled-worker regression](https://github.com/EdmundLimBoEn/tdigi/pull/54)
at `285f6097`. The IC-705 tests used simulated CI-V traffic. Physical USB,
firmware, audio and transmission remain unverified.

Start with [current checks](#current-checks) and the three transmit checks
#209, #220 and #222. The [verification table](#review-queue)
lists local results by PR number. Pick an area below, then check the
[combination notes](#when-combining-changes) for interactions that can
survive a clean Git diff. See [next](#next) for remaining verification.

If review time is short, these groups have the clearest interactions.

- **Audio and decoded text.** [#319](https://github.com/EdmundLimBoEn/tdigi/pull/319) disables Listen and Scope when
  the source has no spectrum. [#320](https://github.com/EdmundLimBoEn/tdigi/pull/320) keeps the first intact SmartSDR
  packet after a gap. [#321](https://github.com/EdmundLimBoEn/tdigi/pull/321) respects line endings in RTTY, PSK31
  and Olivia. See the [combined check](#when-combining-changes) for the
  overlap with #180, #248, #250 and #300.
- **Reproducible tests.** [#322](https://github.com/EdmundLimBoEn/tdigi/pull/322) retries cleanup when a desktop
  service creates a late file. [#323](https://github.com/EdmundLimBoEn/tdigi/pull/323) gives the SmartSDR packet
  test a controlled clock and checks the production lateness limit.
- **Stopping receive.** [#293](https://github.com/EdmundLimBoEn/tdigi/pull/293)
  ends a running TCI read on operator cancellation. [#292](https://github.com/EdmundLimBoEn/tdigi/pull/292)
  interrupts rigctld and flrig startup and stops background polling before closing
  USB capture. [#306](https://github.com/EdmundLimBoEn/tdigi/pull/306)
  stops the initial serial exchange without interrupting later PTT release.
  Keep both the stop signal and #282’s latest dial handling
  when combining the USB changes.
- **Radio audio and tuning.** [#302](https://github.com/EdmundLimBoEn/tdigi/pull/302)
  keeps the desktop planner on the dial for TCI and SmartSDR audio.
  [#308](https://github.com/EdmundLimBoEn/tdigi/pull/308) accepts both spellings of reverse CW and reverse RTTY
  without stopping USB audio or reporting a second dial change.
  [#310](https://github.com/EdmundLimBoEn/tdigi/pull/310) keeps the selected IQ sample rate on an idle band change,
  including both OpenHPSDR protocols, TCI, SmartSDR and stereo USB.
  [#312](https://github.com/EdmundLimBoEn/tdigi/pull/312) keeps unsaved driver settings separate.
  [#313](https://github.com/EdmundLimBoEn/tdigi/pull/313) matches IQ choices to the native radio preset.
  [#315](https://github.com/EdmundLimBoEn/tdigi/pull/315) follows the live dial in the band indicator.
  [#316](https://github.com/EdmundLimBoEn/tdigi/pull/316) skips unsupported band changes during reception.
  [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318) keeps the Listen mode and filter when the radio changes
  frequency. An actual sideband change still selects the new USB or LSB filter.
  [#301](https://github.com/EdmundLimBoEn/tdigi/pull/301) checks TCI transmit state before
  each receiver change. [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304)
  rejects an invalid TCI mode before moving the dial. [#299](https://github.com/EdmundLimBoEn/tdigi/pull/299) handles a stop
  during SmartSDR setup and [#300](https://github.com/EdmundLimBoEn/tdigi/pull/300) checks
  selected receiver status before accepting queued samples.
  [#311](https://github.com/EdmundLimBoEn/tdigi/pull/311) checks the interlock
  before changing an audio slice.
  [#305](https://github.com/EdmundLimBoEn/tdigi/pull/305) drains old OpenHPSDR samples
  before starting the retune settling period. [#307](https://github.com/EdmundLimBoEn/tdigi/pull/307)
  keeps the 11-port offset requirement specific to Protocol 2.
- **Captured time and frequency.** [#296](https://github.com/EdmundLimBoEn/tdigi/pull/296)
  anchors the clock at the first packet. [#294](https://github.com/EdmundLimBoEn/tdigi/pull/294)
  keeps audio that arrived during a CAT query and [#295](https://github.com/EdmundLimBoEn/tdigi/pull/295)
  checks both sidebands at the edge of a stereo IQ passband.
- **CI-V replies.** #137 checks the contents of a matched reply. #142
  consumes a fallback OFF response or invalidates the session.
  [#291](https://github.com/EdmundLimBoEn/tdigi/pull/291) makes the
  serial and TCP reply ordering tests independent of scheduling delays.
- **Repeatable tests.** Main now limits both ALSA launchers to Linux.
  #280 keeps the entire ALSA family together, including the last ignored
  Linux child. #245 keeps directory names ending in `so` from being
  mistaken for plugin files. [#297](https://github.com/EdmundLimBoEn/tdigi/pull/297) resumes partial
  WS transfers and [#298](https://github.com/EdmundLimBoEn/tdigi/pull/298) records the failing
  step during installed Windows replay. [#317](https://github.com/EdmundLimBoEn/tdigi/pull/317) uses the normal FT8
  schedule in the desktop receiver loss test. See [hosted checks](#hosted-checks).
- **Transmit checks.** #177 checks the operator’s selection, #180
  cancels a queued request on capture loss and #209 checks the start
  window. #220 and #222 verify the transmit dial immediately before
  keying on different transports. These were tested without RF.
- **CLI integration.** #160 handles blocked output. Send #55’s WSJT-X
  events before filtering. Only offer a decode to #191’s public reporter
  after writing it successfully to stdout. The
  [integration notes](#integration-details-by-area) cover the shared
  dispatch, error and consent paths.

Use the [current conflict table](#conflicts-on-the-radio-backend-base)
to check the PRs in a proposed combination. The earlier
[file list](#file-conflicts-in-the-published-branches) describes 27 December.
The combined checks below used disposable copies and identify the exact
revisions tested.

| Area | Pull requests |
| --- | --- |
| Radio control and hardware checks | [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52), [#53](https://github.com/EdmundLimBoEn/tdigi/pull/53), [#83](https://github.com/EdmundLimBoEn/tdigi/pull/83), [#87](https://github.com/EdmundLimBoEn/tdigi/pull/87), [#90](https://github.com/EdmundLimBoEn/tdigi/pull/90), [#92](https://github.com/EdmundLimBoEn/tdigi/pull/92), [#106](https://github.com/EdmundLimBoEn/tdigi/pull/106), [#122](https://github.com/EdmundLimBoEn/tdigi/pull/122), [#131](https://github.com/EdmundLimBoEn/tdigi/pull/131), [#133](https://github.com/EdmundLimBoEn/tdigi/pull/133), [#137](https://github.com/EdmundLimBoEn/tdigi/pull/137), [#138](https://github.com/EdmundLimBoEn/tdigi/pull/138), [#139](https://github.com/EdmundLimBoEn/tdigi/pull/139), [#140](https://github.com/EdmundLimBoEn/tdigi/pull/140), [#141](https://github.com/EdmundLimBoEn/tdigi/pull/141), [#142](https://github.com/EdmundLimBoEn/tdigi/pull/142), [#143](https://github.com/EdmundLimBoEn/tdigi/pull/143), [#144](https://github.com/EdmundLimBoEn/tdigi/pull/144), [#145](https://github.com/EdmundLimBoEn/tdigi/pull/145), [#146](https://github.com/EdmundLimBoEn/tdigi/pull/146), [#147](https://github.com/EdmundLimBoEn/tdigi/pull/147), [#153](https://github.com/EdmundLimBoEn/tdigi/pull/153), [#154](https://github.com/EdmundLimBoEn/tdigi/pull/154), [#177](https://github.com/EdmundLimBoEn/tdigi/pull/177), [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180), [#194](https://github.com/EdmundLimBoEn/tdigi/pull/194), [#209](https://github.com/EdmundLimBoEn/tdigi/pull/209), [#220](https://github.com/EdmundLimBoEn/tdigi/pull/220), [#222](https://github.com/EdmundLimBoEn/tdigi/pull/222), [#225](https://github.com/EdmundLimBoEn/tdigi/pull/225), [#263](https://github.com/EdmundLimBoEn/tdigi/pull/263), [#265](https://github.com/EdmundLimBoEn/tdigi/pull/265), [#268](https://github.com/EdmundLimBoEn/tdigi/pull/268), [#270](https://github.com/EdmundLimBoEn/tdigi/pull/270), [#271](https://github.com/EdmundLimBoEn/tdigi/pull/271), [#282](https://github.com/EdmundLimBoEn/tdigi/pull/282), [#291](https://github.com/EdmundLimBoEn/tdigi/pull/291), [#292](https://github.com/EdmundLimBoEn/tdigi/pull/292), [#293](https://github.com/EdmundLimBoEn/tdigi/pull/293), [#299](https://github.com/EdmundLimBoEn/tdigi/pull/299), [#300](https://github.com/EdmundLimBoEn/tdigi/pull/300), [#301](https://github.com/EdmundLimBoEn/tdigi/pull/301), [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304), [#305](https://github.com/EdmundLimBoEn/tdigi/pull/305), [#306](https://github.com/EdmundLimBoEn/tdigi/pull/306), [#307](https://github.com/EdmundLimBoEn/tdigi/pull/307), [#308](https://github.com/EdmundLimBoEn/tdigi/pull/308), [#310](https://github.com/EdmundLimBoEn/tdigi/pull/310) |
| Test stability and packaging | [#54](https://github.com/EdmundLimBoEn/tdigi/pull/54), [#56](https://github.com/EdmundLimBoEn/tdigi/pull/56), [#61](https://github.com/EdmundLimBoEn/tdigi/pull/61), [#75](https://github.com/EdmundLimBoEn/tdigi/pull/75), [#110](https://github.com/EdmundLimBoEn/tdigi/pull/110), [#111](https://github.com/EdmundLimBoEn/tdigi/pull/111), [#118](https://github.com/EdmundLimBoEn/tdigi/pull/118), [#124](https://github.com/EdmundLimBoEn/tdigi/pull/124), [#132](https://github.com/EdmundLimBoEn/tdigi/pull/132), [#159](https://github.com/EdmundLimBoEn/tdigi/pull/159), [#166](https://github.com/EdmundLimBoEn/tdigi/pull/166), [#181](https://github.com/EdmundLimBoEn/tdigi/pull/181), [#185](https://github.com/EdmundLimBoEn/tdigi/pull/185), [#205](https://github.com/EdmundLimBoEn/tdigi/pull/205), [#218](https://github.com/EdmundLimBoEn/tdigi/pull/218), [#219](https://github.com/EdmundLimBoEn/tdigi/pull/219), [#226](https://github.com/EdmundLimBoEn/tdigi/pull/226), [#230](https://github.com/EdmundLimBoEn/tdigi/pull/230), [#237](https://github.com/EdmundLimBoEn/tdigi/pull/237), [#245](https://github.com/EdmundLimBoEn/tdigi/pull/245), [#264](https://github.com/EdmundLimBoEn/tdigi/pull/264), [#266](https://github.com/EdmundLimBoEn/tdigi/pull/266), [#280](https://github.com/EdmundLimBoEn/tdigi/pull/280), [#297](https://github.com/EdmundLimBoEn/tdigi/pull/297), [#298](https://github.com/EdmundLimBoEn/tdigi/pull/298), [#309](https://github.com/EdmundLimBoEn/tdigi/pull/309), [#317](https://github.com/EdmundLimBoEn/tdigi/pull/317), [#322](https://github.com/EdmundLimBoEn/tdigi/pull/322), [#323](https://github.com/EdmundLimBoEn/tdigi/pull/323) |
| Capture, decoding and playback | [#57](https://github.com/EdmundLimBoEn/tdigi/pull/57), [#59](https://github.com/EdmundLimBoEn/tdigi/pull/59), [#60](https://github.com/EdmundLimBoEn/tdigi/pull/60), [#63](https://github.com/EdmundLimBoEn/tdigi/pull/63), [#65](https://github.com/EdmundLimBoEn/tdigi/pull/65), [#67](https://github.com/EdmundLimBoEn/tdigi/pull/67), [#68](https://github.com/EdmundLimBoEn/tdigi/pull/68), [#70](https://github.com/EdmundLimBoEn/tdigi/pull/70), [#72](https://github.com/EdmundLimBoEn/tdigi/pull/72), [#73](https://github.com/EdmundLimBoEn/tdigi/pull/73), [#74](https://github.com/EdmundLimBoEn/tdigi/pull/74), [#77](https://github.com/EdmundLimBoEn/tdigi/pull/77), [#79](https://github.com/EdmundLimBoEn/tdigi/pull/79), [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80), [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86), [#91](https://github.com/EdmundLimBoEn/tdigi/pull/91), [#95](https://github.com/EdmundLimBoEn/tdigi/pull/95), [#96](https://github.com/EdmundLimBoEn/tdigi/pull/96), [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98), [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101), [#102](https://github.com/EdmundLimBoEn/tdigi/pull/102), [#103](https://github.com/EdmundLimBoEn/tdigi/pull/103), [#105](https://github.com/EdmundLimBoEn/tdigi/pull/105), [#108](https://github.com/EdmundLimBoEn/tdigi/pull/108), [#112](https://github.com/EdmundLimBoEn/tdigi/pull/112), [#116](https://github.com/EdmundLimBoEn/tdigi/pull/116), [#121](https://github.com/EdmundLimBoEn/tdigi/pull/121), [#125](https://github.com/EdmundLimBoEn/tdigi/pull/125), [#128](https://github.com/EdmundLimBoEn/tdigi/pull/128), [#129](https://github.com/EdmundLimBoEn/tdigi/pull/129), [#130](https://github.com/EdmundLimBoEn/tdigi/pull/130), [#134](https://github.com/EdmundLimBoEn/tdigi/pull/134), [#148](https://github.com/EdmundLimBoEn/tdigi/pull/148), [#149](https://github.com/EdmundLimBoEn/tdigi/pull/149), [#151](https://github.com/EdmundLimBoEn/tdigi/pull/151), [#152](https://github.com/EdmundLimBoEn/tdigi/pull/152), [#155](https://github.com/EdmundLimBoEn/tdigi/pull/155), [#156](https://github.com/EdmundLimBoEn/tdigi/pull/156), [#157](https://github.com/EdmundLimBoEn/tdigi/pull/157), [#161](https://github.com/EdmundLimBoEn/tdigi/pull/161), [#165](https://github.com/EdmundLimBoEn/tdigi/pull/165), [#172](https://github.com/EdmundLimBoEn/tdigi/pull/172), [#173](https://github.com/EdmundLimBoEn/tdigi/pull/173), [#175](https://github.com/EdmundLimBoEn/tdigi/pull/175), [#176](https://github.com/EdmundLimBoEn/tdigi/pull/176), [#178](https://github.com/EdmundLimBoEn/tdigi/pull/178), [#179](https://github.com/EdmundLimBoEn/tdigi/pull/179), [#183](https://github.com/EdmundLimBoEn/tdigi/pull/183), [#197](https://github.com/EdmundLimBoEn/tdigi/pull/197), [#199](https://github.com/EdmundLimBoEn/tdigi/pull/199), [#203](https://github.com/EdmundLimBoEn/tdigi/pull/203), [#211](https://github.com/EdmundLimBoEn/tdigi/pull/211), [#213](https://github.com/EdmundLimBoEn/tdigi/pull/213), [#214](https://github.com/EdmundLimBoEn/tdigi/pull/214), [#221](https://github.com/EdmundLimBoEn/tdigi/pull/221), [#224](https://github.com/EdmundLimBoEn/tdigi/pull/224), [#228](https://github.com/EdmundLimBoEn/tdigi/pull/228), [#229](https://github.com/EdmundLimBoEn/tdigi/pull/229), [#231](https://github.com/EdmundLimBoEn/tdigi/pull/231), [#232](https://github.com/EdmundLimBoEn/tdigi/pull/232), [#238](https://github.com/EdmundLimBoEn/tdigi/pull/238), [#239](https://github.com/EdmundLimBoEn/tdigi/pull/239), [#240](https://github.com/EdmundLimBoEn/tdigi/pull/240), [#241](https://github.com/EdmundLimBoEn/tdigi/pull/241), [#248](https://github.com/EdmundLimBoEn/tdigi/pull/248), [#250](https://github.com/EdmundLimBoEn/tdigi/pull/250), [#255](https://github.com/EdmundLimBoEn/tdigi/pull/255), [#257](https://github.com/EdmundLimBoEn/tdigi/pull/257), [#258](https://github.com/EdmundLimBoEn/tdigi/pull/258), [#262](https://github.com/EdmundLimBoEn/tdigi/pull/262), [#274](https://github.com/EdmundLimBoEn/tdigi/pull/274), [#294](https://github.com/EdmundLimBoEn/tdigi/pull/294), [#295](https://github.com/EdmundLimBoEn/tdigi/pull/295), [#296](https://github.com/EdmundLimBoEn/tdigi/pull/296), [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318), [#319](https://github.com/EdmundLimBoEn/tdigi/pull/319), [#320](https://github.com/EdmundLimBoEn/tdigi/pull/320), [#321](https://github.com/EdmundLimBoEn/tdigi/pull/321) |
| CLI features | [#55](https://github.com/EdmundLimBoEn/tdigi/pull/55), [#64](https://github.com/EdmundLimBoEn/tdigi/pull/64), [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81), [#85](https://github.com/EdmundLimBoEn/tdigi/pull/85), [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99), [#113](https://github.com/EdmundLimBoEn/tdigi/pull/113), [#119](https://github.com/EdmundLimBoEn/tdigi/pull/119), [#160](https://github.com/EdmundLimBoEn/tdigi/pull/160), [#163](https://github.com/EdmundLimBoEn/tdigi/pull/163), [#167](https://github.com/EdmundLimBoEn/tdigi/pull/167), [#168](https://github.com/EdmundLimBoEn/tdigi/pull/168), [#171](https://github.com/EdmundLimBoEn/tdigi/pull/171), [#187](https://github.com/EdmundLimBoEn/tdigi/pull/187), [#191](https://github.com/EdmundLimBoEn/tdigi/pull/191), [#196](https://github.com/EdmundLimBoEn/tdigi/pull/196), [#202](https://github.com/EdmundLimBoEn/tdigi/pull/202), [#204](https://github.com/EdmundLimBoEn/tdigi/pull/204), [#207](https://github.com/EdmundLimBoEn/tdigi/pull/207), [#212](https://github.com/EdmundLimBoEn/tdigi/pull/212), [#227](https://github.com/EdmundLimBoEn/tdigi/pull/227), [#233](https://github.com/EdmundLimBoEn/tdigi/pull/233), [#235](https://github.com/EdmundLimBoEn/tdigi/pull/235), [#236](https://github.com/EdmundLimBoEn/tdigi/pull/236), [#242](https://github.com/EdmundLimBoEn/tdigi/pull/242), [#243](https://github.com/EdmundLimBoEn/tdigi/pull/243), [#244](https://github.com/EdmundLimBoEn/tdigi/pull/244), [#246](https://github.com/EdmundLimBoEn/tdigi/pull/246), [#247](https://github.com/EdmundLimBoEn/tdigi/pull/247), [#249](https://github.com/EdmundLimBoEn/tdigi/pull/249), [#251](https://github.com/EdmundLimBoEn/tdigi/pull/251), [#252](https://github.com/EdmundLimBoEn/tdigi/pull/252), [#253](https://github.com/EdmundLimBoEn/tdigi/pull/253), [#254](https://github.com/EdmundLimBoEn/tdigi/pull/254), [#256](https://github.com/EdmundLimBoEn/tdigi/pull/256), [#272](https://github.com/EdmundLimBoEn/tdigi/pull/272) |
| Desktop settings and privacy | [#66](https://github.com/EdmundLimBoEn/tdigi/pull/66), [#71](https://github.com/EdmundLimBoEn/tdigi/pull/71), [#76](https://github.com/EdmundLimBoEn/tdigi/pull/76), [#78](https://github.com/EdmundLimBoEn/tdigi/pull/78), [#88](https://github.com/EdmundLimBoEn/tdigi/pull/88), [#94](https://github.com/EdmundLimBoEn/tdigi/pull/94), [#97](https://github.com/EdmundLimBoEn/tdigi/pull/97), [#100](https://github.com/EdmundLimBoEn/tdigi/pull/100), [#135](https://github.com/EdmundLimBoEn/tdigi/pull/135), [#150](https://github.com/EdmundLimBoEn/tdigi/pull/150), [#182](https://github.com/EdmundLimBoEn/tdigi/pull/182), [#186](https://github.com/EdmundLimBoEn/tdigi/pull/186), [#189](https://github.com/EdmundLimBoEn/tdigi/pull/189), [#190](https://github.com/EdmundLimBoEn/tdigi/pull/190), [#201](https://github.com/EdmundLimBoEn/tdigi/pull/201), [#208](https://github.com/EdmundLimBoEn/tdigi/pull/208), [#216](https://github.com/EdmundLimBoEn/tdigi/pull/216), [#223](https://github.com/EdmundLimBoEn/tdigi/pull/223), [#261](https://github.com/EdmundLimBoEn/tdigi/pull/261), [#275](https://github.com/EdmundLimBoEn/tdigi/pull/275), [#281](https://github.com/EdmundLimBoEn/tdigi/pull/281), [#302](https://github.com/EdmundLimBoEn/tdigi/pull/302), [#315](https://github.com/EdmundLimBoEn/tdigi/pull/315), [#316](https://github.com/EdmundLimBoEn/tdigi/pull/316) |
| Logs, awards and reporting | [#58](https://github.com/EdmundLimBoEn/tdigi/pull/58), [#62](https://github.com/EdmundLimBoEn/tdigi/pull/62), [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69), [#82](https://github.com/EdmundLimBoEn/tdigi/pull/82), [#84](https://github.com/EdmundLimBoEn/tdigi/pull/84), [#89](https://github.com/EdmundLimBoEn/tdigi/pull/89), [#93](https://github.com/EdmundLimBoEn/tdigi/pull/93), [#104](https://github.com/EdmundLimBoEn/tdigi/pull/104), [#107](https://github.com/EdmundLimBoEn/tdigi/pull/107), [#109](https://github.com/EdmundLimBoEn/tdigi/pull/109), [#114](https://github.com/EdmundLimBoEn/tdigi/pull/114), [#115](https://github.com/EdmundLimBoEn/tdigi/pull/115), [#117](https://github.com/EdmundLimBoEn/tdigi/pull/117), [#120](https://github.com/EdmundLimBoEn/tdigi/pull/120), [#123](https://github.com/EdmundLimBoEn/tdigi/pull/123), [#126](https://github.com/EdmundLimBoEn/tdigi/pull/126), [#127](https://github.com/EdmundLimBoEn/tdigi/pull/127), [#136](https://github.com/EdmundLimBoEn/tdigi/pull/136), [#158](https://github.com/EdmundLimBoEn/tdigi/pull/158), [#162](https://github.com/EdmundLimBoEn/tdigi/pull/162), [#164](https://github.com/EdmundLimBoEn/tdigi/pull/164), [#169](https://github.com/EdmundLimBoEn/tdigi/pull/169), [#170](https://github.com/EdmundLimBoEn/tdigi/pull/170), [#174](https://github.com/EdmundLimBoEn/tdigi/pull/174), [#184](https://github.com/EdmundLimBoEn/tdigi/pull/184), [#188](https://github.com/EdmundLimBoEn/tdigi/pull/188), [#192](https://github.com/EdmundLimBoEn/tdigi/pull/192), [#193](https://github.com/EdmundLimBoEn/tdigi/pull/193), [#195](https://github.com/EdmundLimBoEn/tdigi/pull/195), [#198](https://github.com/EdmundLimBoEn/tdigi/pull/198), [#200](https://github.com/EdmundLimBoEn/tdigi/pull/200), [#206](https://github.com/EdmundLimBoEn/tdigi/pull/206), [#215](https://github.com/EdmundLimBoEn/tdigi/pull/215), [#217](https://github.com/EdmundLimBoEn/tdigi/pull/217), [#234](https://github.com/EdmundLimBoEn/tdigi/pull/234), [#259](https://github.com/EdmundLimBoEn/tdigi/pull/259), [#260](https://github.com/EdmundLimBoEn/tdigi/pull/260), [#267](https://github.com/EdmundLimBoEn/tdigi/pull/267), [#269](https://github.com/EdmundLimBoEn/tdigi/pull/269), [#273](https://github.com/EdmundLimBoEn/tdigi/pull/273), [#276](https://github.com/EdmundLimBoEn/tdigi/pull/276), [#278](https://github.com/EdmundLimBoEn/tdigi/pull/278), [#279](https://github.com/EdmundLimBoEn/tdigi/pull/279) |

### Conflicts on the radio backend base

The [tested revisions](#current-checks) have 13,530 possible pairs.
I checked all 165 code PRs in both orders with Git 2.43.0
(`git merge-tree --stdin --write-tree --name-only --no-messages`).
Both orders reported the same 584 conflicting pairs and paths. Of those,
562 touched code, tests or configuration and 22 touched only documentation.
Git wrote temporary objects. No branch moved during this check.

The CLI entry point accounts for 402 pairs and the core session for 33.
A pair can touch several files. In particular, #55 moves the broadcast
code into the core, so a change to the old location on #69 conflicts
at the new path. A clean text result still needs testing. For example,
#80 and #130 applied cleanly but both were needed to return a complete
slot before an incomplete last IQ pair.

<details>
<summary>Find conflicts by PR number</summary>

Each row lists every conflicting partner, including earlier PR numbers.
The 38 PRs without a pairwise text conflict were #87, #110, #127, #130, #135, #146, #198, #219, #225, #230, #232, #237, #238, #257, #261, #264, #267, #275, #280, #281, #291, #293, #297, #298, #301, #302, #305, #306, #307, #308, #309, #310, #314, #315, #317, #318, #322, #323.

| PR | Code, tests or configuration | Documentation only |
| --- | --- | --- |
| [#55](https://github.com/EdmundLimBoEn/tdigi/pull/55) | #69, #70, #99, #119, #160, #163, #167, #168, #171, #174, #179, #187, #191, #196, #204, #212, #233, #235, #236, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#57](https://github.com/EdmundLimBoEn/tdigi/pull/57) | #86, #143, #147, #180 | None |
| [#64](https://github.com/EdmundLimBoEn/tdigi/pull/64) | #119, #147, #160, #179, #191, #202, #204, #235, #236, #244, #252, #254, #256 | #168, #171, #243 |
| [#65](https://github.com/EdmundLimBoEn/tdigi/pull/65) | #72, #129 | None |
| [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69) | #55, #126, #162, #174 | None |
| [#70](https://github.com/EdmundLimBoEn/tdigi/pull/70) | #55, #72, #81, #99, #105, #119, #129, #157, #160, #163, #167, #168, #171, #179, #180, #181, #187, #191, #204, #212, #217, #221, #227, #236, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272, #294, #295 | None |
| [#72](https://github.com/EdmundLimBoEn/tdigi/pull/72) | #65, #70, #129, #157, #255, #294, #295 | None |
| [#73](https://github.com/EdmundLimBoEn/tdigi/pull/73) | #98, #125, #202 | None |
| [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80) | #83, #98, #129, #180, #181, #191, #294 | None |
| [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81) | #70, #93, #99, #119, #163, #167, #171, #179, #191, #202, #233, #247, #251, #252, #253, #254, #256, #272 | None |
| [#83](https://github.com/EdmundLimBoEn/tdigi/pull/83) | #80, #137, #147, #222 | None |
| [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86) | #57, #143, #147, #180 | None |
| [#93](https://github.com/EdmundLimBoEn/tdigi/pull/93) | #81, #160, #163, #168, #179, #187, #191, #200, #204, #206, #212, #243, #247, #251, #254, #256 | None |
| [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98) | #73, #80, #125, #191, #240 | None |
| [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99) | #55, #70, #81, #119, #163, #167, #168, #171, #187, #191, #204, #212, #227, #233, #235, #236, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | #244 |
| [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101) | #164, #271 | None |
| [#105](https://github.com/EdmundLimBoEn/tdigi/pull/105) | #70 | #151, #236 |
| [#108](https://github.com/EdmundLimBoEn/tdigi/pull/108) | #186, #240 | None |
| [#119](https://github.com/EdmundLimBoEn/tdigi/pull/119) | #55, #64, #70, #81, #99, #163, #167, #168, #171, #187, #191, #202, #204, #212, #227, #233, #235, #236, #242, #243, #246, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#125](https://github.com/EdmundLimBoEn/tdigi/pull/125) | #73, #98 | #132, #202 |
| [#126](https://github.com/EdmundLimBoEn/tdigi/pull/126) | #69, #162 | None |
| [#129](https://github.com/EdmundLimBoEn/tdigi/pull/129) | #65, #70, #72, #80, #157, #181, #255, #294, #295 | None |
| [#131](https://github.com/EdmundLimBoEn/tdigi/pull/131) | #180 | None |
| [#132](https://github.com/EdmundLimBoEn/tdigi/pull/132) | None | #125 |
| [#137](https://github.com/EdmundLimBoEn/tdigi/pull/137) | #83, #147, #222 | None |
| [#138](https://github.com/EdmundLimBoEn/tdigi/pull/138) | #209 | None |
| [#139](https://github.com/EdmundLimBoEn/tdigi/pull/139) | None | #186 |
| [#141](https://github.com/EdmundLimBoEn/tdigi/pull/141) | #142, #147, #222, #295 | None |
| [#142](https://github.com/EdmundLimBoEn/tdigi/pull/142) | #141, #147, #222 | None |
| [#143](https://github.com/EdmundLimBoEn/tdigi/pull/143) | #57, #86, #147, #180 | None |
| [#147](https://github.com/EdmundLimBoEn/tdigi/pull/147) | #57, #64, #83, #86, #137, #141, #142, #143, #180, #222, #270 | None |
| [#150](https://github.com/EdmundLimBoEn/tdigi/pull/150) | #189, #312, #313 | None |
| [#151](https://github.com/EdmundLimBoEn/tdigi/pull/151) | None | #105 |
| [#152](https://github.com/EdmundLimBoEn/tdigi/pull/152) | #175, #179 | #189 |
| [#153](https://github.com/EdmundLimBoEn/tdigi/pull/153) | #154, #177, #265 | None |
| [#154](https://github.com/EdmundLimBoEn/tdigi/pull/154) | #153 | None |
| [#157](https://github.com/EdmundLimBoEn/tdigi/pull/157) | #70, #72, #129, #295 | None |
| [#158](https://github.com/EdmundLimBoEn/tdigi/pull/158) | #217 | None |
| [#160](https://github.com/EdmundLimBoEn/tdigi/pull/160) | #55, #64, #70, #93, #163, #168, #171, #179, #187, #191, #196, #202, #204, #212, #233, #235, #236, #242, #243, #247, #249, #251, #252, #253, #254, #256 | #239 |
| [#162](https://github.com/EdmundLimBoEn/tdigi/pull/162) | #69, #126 | #174 |
| [#163](https://github.com/EdmundLimBoEn/tdigi/pull/163) | #55, #70, #81, #93, #99, #119, #160, #167, #168, #171, #179, #187, #191, #196, #202, #204, #212, #233, #235, #236, #239, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#164](https://github.com/EdmundLimBoEn/tdigi/pull/164) | #101, #269, #272, #278 | None |
| [#165](https://github.com/EdmundLimBoEn/tdigi/pull/165) | #167, #221 | #179 |
| [#167](https://github.com/EdmundLimBoEn/tdigi/pull/167) | #55, #70, #81, #99, #119, #163, #165, #168, #171, #179, #187, #190, #191, #204, #212, #221, #227, #233, #235, #236, #242, #243, #246, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#168](https://github.com/EdmundLimBoEn/tdigi/pull/168) | #55, #70, #93, #99, #119, #160, #163, #167, #171, #179, #187, #191, #196, #204, #212, #233, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | #64, #236 |
| [#169](https://github.com/EdmundLimBoEn/tdigi/pull/169) | #170, #234, #272, #276, #316 | None |
| [#170](https://github.com/EdmundLimBoEn/tdigi/pull/170) | #169 | None |
| [#171](https://github.com/EdmundLimBoEn/tdigi/pull/171) | #55, #70, #81, #99, #119, #160, #163, #167, #168, #179, #187, #191, #196, #204, #212, #233, #235, #236, #242, #243, #247, #249, #251, #252, #254, #256, #272 | #64 |
| [#174](https://github.com/EdmundLimBoEn/tdigi/pull/174) | #55, #69, #189, #217, #262 | #162 |
| [#175](https://github.com/EdmundLimBoEn/tdigi/pull/175) | #152, #217 | None |
| [#177](https://github.com/EdmundLimBoEn/tdigi/pull/177) | #153, #180, #265 | None |
| [#179](https://github.com/EdmundLimBoEn/tdigi/pull/179) | #55, #64, #70, #81, #93, #152, #160, #163, #167, #168, #171, #180, #191, #204, #221, #233, #235, #236, #242, #251, #252, #253, #254, #256 | #165, #196 |
| [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180) | #57, #70, #80, #86, #131, #143, #147, #177, #179, #189, #191, #209, #211, #220, #282, #292, #294, #319 | #268 |
| [#181](https://github.com/EdmundLimBoEn/tdigi/pull/181) | #70, #80, #129, #212, #231, #236, #239, #251 | None |
| [#183](https://github.com/EdmundLimBoEn/tdigi/pull/183) | None | #196 |
| [#184](https://github.com/EdmundLimBoEn/tdigi/pull/184) | #259 | None |
| [#186](https://github.com/EdmundLimBoEn/tdigi/pull/186) | #108 | #139 |
| [#187](https://github.com/EdmundLimBoEn/tdigi/pull/187) | #55, #70, #93, #99, #119, #160, #163, #167, #168, #171, #191, #200, #204, #212, #227, #233, #235, #236, #242, #243, #247, #249, #251, #252, #254, #256, #272, #276 | None |
| [#189](https://github.com/EdmundLimBoEn/tdigi/pull/189) | #150, #174, #180 | #152 |
| [#190](https://github.com/EdmundLimBoEn/tdigi/pull/190) | #167, #191, #204 | None |
| [#191](https://github.com/EdmundLimBoEn/tdigi/pull/191) | #55, #64, #70, #80, #81, #93, #98, #99, #119, #160, #163, #167, #168, #171, #179, #180, #187, #190, #202, #204, #212, #217, #227, #233, #235, #236, #239, #242, #243, #247, #249, #251, #252, #253, #254, #256, #294, #295 | None |
| [#193](https://github.com/EdmundLimBoEn/tdigi/pull/193) | #234, #247 | None |
| [#196](https://github.com/EdmundLimBoEn/tdigi/pull/196) | #55, #160, #163, #168, #171, #242, #243, #246, #254, #256 | #179, #183 |
| [#200](https://github.com/EdmundLimBoEn/tdigi/pull/200) | #93, #187, #276 | None |
| [#201](https://github.com/EdmundLimBoEn/tdigi/pull/201) | None | #240 |
| [#202](https://github.com/EdmundLimBoEn/tdigi/pull/202) | #64, #73, #81, #119, #160, #163, #191, #242, #252, #256 | #125, #272 |
| [#204](https://github.com/EdmundLimBoEn/tdigi/pull/204) | #55, #64, #70, #93, #99, #119, #160, #163, #167, #168, #171, #179, #187, #190, #191, #212, #227, #233, #235, #236, #242, #243, #246, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#206](https://github.com/EdmundLimBoEn/tdigi/pull/206) | #93, #260 | None |
| [#209](https://github.com/EdmundLimBoEn/tdigi/pull/209) | #138, #180 | None |
| [#211](https://github.com/EdmundLimBoEn/tdigi/pull/211) | #180 | None |
| [#212](https://github.com/EdmundLimBoEn/tdigi/pull/212) | #55, #70, #93, #99, #119, #160, #163, #167, #168, #171, #181, #187, #191, #204, #231, #233, #235, #236, #239, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#217](https://github.com/EdmundLimBoEn/tdigi/pull/217) | #70, #158, #174, #175, #191, #262 | None |
| [#220](https://github.com/EdmundLimBoEn/tdigi/pull/220) | #180 | None |
| [#221](https://github.com/EdmundLimBoEn/tdigi/pull/221) | #70, #165, #167, #179 | None |
| [#222](https://github.com/EdmundLimBoEn/tdigi/pull/222) | #83, #137, #141, #142, #147 | None |
| [#226](https://github.com/EdmundLimBoEn/tdigi/pull/226) | None | #235 |
| [#227](https://github.com/EdmundLimBoEn/tdigi/pull/227) | #70, #99, #119, #167, #187, #191, #204, #246, #247, #249, #251, #252, #253, #254 | None |
| [#231](https://github.com/EdmundLimBoEn/tdigi/pull/231) | #181, #212, #251 | None |
| [#233](https://github.com/EdmundLimBoEn/tdigi/pull/233) | #55, #81, #99, #119, #160, #163, #167, #168, #171, #179, #187, #191, #204, #212, #235, #236, #242, #243, #247, #249, #251, #252, #253, #254, #256, #272 | #244 |
| [#234](https://github.com/EdmundLimBoEn/tdigi/pull/234) | #169, #193, #272, #276, #278 | None |
| [#235](https://github.com/EdmundLimBoEn/tdigi/pull/235) | #55, #64, #99, #119, #160, #163, #167, #171, #179, #187, #191, #204, #212, #233, #236, #242, #243, #247, #249, #251, #252, #254, #256 | #226, #244 |
| [#236](https://github.com/EdmundLimBoEn/tdigi/pull/236) | #55, #64, #70, #99, #119, #160, #163, #167, #171, #179, #181, #187, #191, #204, #212, #233, #235, #242, #243, #247, #249, #251, #252, #254, #256 | #105, #168 |
| [#239](https://github.com/EdmundLimBoEn/tdigi/pull/239) | #163, #181, #191, #212, #243, #247, #251, #254, #256 | #160 |
| [#240](https://github.com/EdmundLimBoEn/tdigi/pull/240) | #98, #108 | #201 |
| [#242](https://github.com/EdmundLimBoEn/tdigi/pull/242) | #55, #70, #99, #119, #160, #163, #167, #168, #171, #179, #187, #191, #196, #202, #204, #212, #233, #235, #236, #243, #247, #249, #251, #252, #253, #254, #256, #272 | None |
| [#243](https://github.com/EdmundLimBoEn/tdigi/pull/243) | #55, #70, #93, #99, #119, #160, #163, #167, #168, #171, #187, #191, #196, #204, #212, #233, #235, #236, #239, #242, #247, #249, #251, #252, #253, #254, #256, #272 | #64 |
| [#244](https://github.com/EdmundLimBoEn/tdigi/pull/244) | #64, #245 | #99, #233, #235 |
| [#245](https://github.com/EdmundLimBoEn/tdigi/pull/245) | #244 | None |
| [#246](https://github.com/EdmundLimBoEn/tdigi/pull/246) | #119, #167, #196, #204, #227, #252, #254 | None |
| [#247](https://github.com/EdmundLimBoEn/tdigi/pull/247) | #55, #70, #81, #93, #99, #119, #160, #163, #167, #168, #171, #187, #191, #193, #204, #212, #227, #233, #235, #236, #239, #242, #243, #249, #251, #252, #254, #256, #272 | None |
| [#248](https://github.com/EdmundLimBoEn/tdigi/pull/248) | #258, #321 | None |
| [#249](https://github.com/EdmundLimBoEn/tdigi/pull/249) | #55, #70, #99, #119, #160, #163, #167, #168, #171, #187, #191, #204, #212, #227, #233, #235, #236, #242, #243, #247, #251, #252, #254, #256, #272 | None |
| [#250](https://github.com/EdmundLimBoEn/tdigi/pull/250) | #321 | None |
| [#251](https://github.com/EdmundLimBoEn/tdigi/pull/251) | #55, #70, #81, #93, #99, #119, #160, #163, #167, #168, #171, #179, #181, #187, #191, #204, #212, #227, #231, #233, #235, #236, #239, #242, #243, #247, #249, #252, #253, #254, #256, #272 | None |
| [#252](https://github.com/EdmundLimBoEn/tdigi/pull/252) | #55, #64, #70, #81, #99, #119, #160, #163, #167, #168, #171, #179, #187, #191, #202, #204, #212, #227, #233, #235, #236, #242, #243, #246, #247, #249, #251, #253, #254, #256, #272 | None |
| [#253](https://github.com/EdmundLimBoEn/tdigi/pull/253) | #55, #70, #81, #99, #119, #160, #163, #167, #168, #179, #191, #204, #212, #227, #233, #242, #243, #251, #252, #254, #256 | None |
| [#254](https://github.com/EdmundLimBoEn/tdigi/pull/254) | #55, #64, #70, #81, #93, #99, #119, #160, #163, #167, #168, #171, #179, #187, #191, #196, #204, #212, #227, #233, #235, #236, #239, #242, #243, #246, #247, #249, #251, #252, #253, #256, #272 | None |
| [#255](https://github.com/EdmundLimBoEn/tdigi/pull/255) | #72, #129, #295 | None |
| [#256](https://github.com/EdmundLimBoEn/tdigi/pull/256) | #55, #64, #70, #81, #93, #99, #119, #160, #163, #167, #168, #171, #179, #187, #191, #196, #202, #204, #212, #233, #235, #236, #239, #242, #243, #247, #249, #251, #252, #253, #254, #272 | None |
| [#258](https://github.com/EdmundLimBoEn/tdigi/pull/258) | #248 | None |
| [#259](https://github.com/EdmundLimBoEn/tdigi/pull/259) | #184 | None |
| [#260](https://github.com/EdmundLimBoEn/tdigi/pull/260) | #206 | None |
| [#262](https://github.com/EdmundLimBoEn/tdigi/pull/262) | #174, #217 | None |
| [#263](https://github.com/EdmundLimBoEn/tdigi/pull/263) | #268, #271 | None |
| [#265](https://github.com/EdmundLimBoEn/tdigi/pull/265) | #153, #177, #304 | None |
| [#268](https://github.com/EdmundLimBoEn/tdigi/pull/268) | #263 | #180 |
| [#269](https://github.com/EdmundLimBoEn/tdigi/pull/269) | #164, #272 | None |
| [#270](https://github.com/EdmundLimBoEn/tdigi/pull/270) | #147 | None |
| [#271](https://github.com/EdmundLimBoEn/tdigi/pull/271) | #101, #263 | None |
| [#272](https://github.com/EdmundLimBoEn/tdigi/pull/272) | #55, #70, #81, #99, #119, #163, #164, #167, #168, #169, #171, #187, #204, #212, #233, #234, #242, #243, #247, #249, #251, #252, #254, #256, #269 | #202 |
| [#276](https://github.com/EdmundLimBoEn/tdigi/pull/276) | #169, #187, #200, #234 | None |
| [#278](https://github.com/EdmundLimBoEn/tdigi/pull/278) | #164, #234 | None |
| [#282](https://github.com/EdmundLimBoEn/tdigi/pull/282) | #180, #292 | None |
| [#292](https://github.com/EdmundLimBoEn/tdigi/pull/292) | #180, #282 | None |
| [#294](https://github.com/EdmundLimBoEn/tdigi/pull/294) | #70, #72, #80, #129, #180, #191, #295, #296 | None |
| [#295](https://github.com/EdmundLimBoEn/tdigi/pull/295) | #70, #72, #129, #141, #157, #191, #255, #294 | None |
| [#296](https://github.com/EdmundLimBoEn/tdigi/pull/296) | #294 | None |
| [#299](https://github.com/EdmundLimBoEn/tdigi/pull/299) | #311 | None |
| [#300](https://github.com/EdmundLimBoEn/tdigi/pull/300) | #311, #320 | None |
| [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304) | #265 | None |
| [#311](https://github.com/EdmundLimBoEn/tdigi/pull/311) | #299, #300 | None |
| [#312](https://github.com/EdmundLimBoEn/tdigi/pull/312) | #150 | None |
| [#313](https://github.com/EdmundLimBoEn/tdigi/pull/313) | #150 | None |
| [#316](https://github.com/EdmundLimBoEn/tdigi/pull/316) | #169 | None |
| [#319](https://github.com/EdmundLimBoEn/tdigi/pull/319) | #180 | None |
| [#320](https://github.com/EdmundLimBoEn/tdigi/pull/320) | #300 | None |
| [#321](https://github.com/EdmundLimBoEn/tdigi/pull/321) | #248, #250 | None |

</details>

### Hosted checks

At 12:45 UTC on 28 December, 133 of 165 code PRs passed hosted checks, 2
had checks pending without a reported failure and 30 had download failures.
I excluded #51 and used the individual jobs for #238, which passed all ten
checks. #319 passed all ten checks. #321 and #322 had checks in progress
without a reported failure. #320 and #323 had failed packaging downloads.

The [KDE source on Arch](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52295808938/job/161730200825) returned HTTP 403 on 20 branches. The
[AppImage runtime package source](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52292294626/job/161718555896) returned HTTP 503 on 11. #306 had both failures.
The fixes in [#226](https://github.com/EdmundLimBoEn/tdigi/pull/226) and [#230](https://github.com/EdmundLimBoEn/tdigi/pull/230) remain separate. Both passed their hosted
checks.

The Arch smoke jobs on [#127](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52258810846/job/161656849005) and [#198](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52268613274/job/161698922626) reported a nonempty runtime
directory after the replay checks. The retries on [#127](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52258810846/job/161724437800) and [#198](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52268613274/job/161724463556) passed.
The Tauri download retry on [#135](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52263981006/job/161720653878) also passed. The
[SmartSDR write on #108](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52272853662/job/161653868450) failed in the Apple Silicon job. The [Apple Silicon rerun](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52272853662/job/161724482750) also
passed. These reruns used the same commits. The independent fixes are #322
and #323.

I requested one rerun of the failed AppImage job on #320 without changing
its commit.

At 11:39 UTC on 28 December, GitHub reported eight checks pending and
no failed checks on [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318)
at `945805ed4e9256f652ec8cf238d8ea2033ecbdeb`.

At 10:52 UTC on 28 December, before #318, **87 of 159 code PRs were passing,
43 were pending without a reported failure and 29 had failed checks**.
I counted branches once, excluded #51 and used the per-job results for
#238, which passed all ten checks despite a stale failure in the list.

All 29 had a download failure. Arch hit the KDE 403 on 19 branches.
AppImage hit a runtime package 503 on ten. #306 had both and also
lost the simulator worker on Apple Silicon. The other download failure
was the Tauri CLI on #135. The separate packaging PRs #226, #230,
#297 and #298 each passed all ten checks. These changes remain on
their own branches. The details and reruns below cover this snapshot
and earlier failures.

The first pass through the 63 failing code PRs on 28 December found
48 with WS source download errors, including seven that also saw a
KDE download return HTTP 403 on Arch. These are counts of branches,
so a second failing job on the same PR does not increase the total.

Seven older Apple Silicon runs failed in the [busy KiwiSDR slot
fixture](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52049491796/job/160936902313).
Two others failed in the IC-7760 simulator during
[coordinated release](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50516294591/job/155871446116)
or [watchdog expiry](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50667742387/job/156344580297).
Main already includes the fixture changes from #61 and #56. Those tests
passed in the Linux workspace on the current base. The historical macOS
results alone cannot establish whether these failures have the same cause.

On 28 December, the previous [Windows](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52078656215/job/161029902647)
and [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52078656208/job/161029902163)
failures on #137 both reached `alsa_null_output_contracts`. Main already
gated that launcher in `1b4768fb`. The [AppImage job on #245](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948430189/job/160614607127)
failed downloading WS source after HTTP 503 responses. Reproducing the
actual SoapySDR defect separately on this base required only naming the
fixture directory with a trailing `so`.

The refreshed [Arch job for #146](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52208709220/job/161447218970)
failed as KDE returned HTTP 403 for the Qt WebSockets repository. The
independent packaging change in #226 covers that source path. The
[Arch job for #264](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52214071686/job/161464472574)
[#190](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52215157097/job/161467952300)
[#119](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52218379922/job/161478257116)
[#99](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52219486723/job/161481785804)
[#55](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52221172370/job/161487200505)
[#57](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52223904280/job/161495967907)
[#163](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52226699116/job/161504864532)
[#72](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52226758803/job/161505056844)
[#306](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52235151656/job/161531667748)
[#307](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52235882064/job/161533961476)
[#201](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52238862839/job/161543469020)
[#310](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52246308144/job/161567062083)
[#248](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52246561871/job/161567862250)
[#261](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52250334935/job/161579897582)
[#311](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52252255366/job/161586051325)
[#65](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52258259294/job/161605533190)
[#186](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52266294445/job/161632049141)
and [#211](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52270152679/job/161644849092)
also hit the KDE 403. The verified cache restore in #226 at
`5c7f6f580df1207fac1a5959a53671c2632c190a` covered repeat builds.
At `0e1b2bc53d8e9159f93abdd7e1506abc20804238` the first build retries
a missing checkout once. Offline tests used Arch makepkg 7.1.0 with
the actual pinned source objects and archive digest. An initial clone
failure recovered. A damaged checksum or failed build stopped immediately.
A persistent outage still prevents a cold build. The hosted run at
`0e1b2bc53d8e9159f93abdd7e1506abc20804238` passed all ten checks.

The AppImage jobs for [#154](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52213883625/job/161463864758),
[#101](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52217642214/job/161475889368)
[#251](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52222109951/job/161490228724)
[#302](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52228050215/job/161509194935)
[#165](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52237473579/job/161539019416)
[#309](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52245709012/job/161565170898)
[#308](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52241916661/job/161553121394)
[#258](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52248243713/job/161573226648)
[#175](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52268319570/job/161638716579)
and [#306](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52235151656/job/161531667989)
hit HTTP 503 in the runtime package downloader. #230 covers that step.

I checked the packaging changes #110, #226, #230, #297 and #298 together
at `0bdeb88472edf397fc0788b41b711eccf870419e`. Both workflow cache pairs
and all 18 save decisions passed. The offline Qt source test, eight
AppImage source tests and five WS download tests passed. The Windows
installer check matched the file previously tested in #298.

The [native Linux job for #135](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52263981006/job/161624456618)
stopped before Debian packaging when the Tauri CLI 2.13.0 download
returned HTTP 403. The missing smoke artifact was a consequence.
GitHub declined the retry while other jobs in the workflow were
running. The Ubuntu AppImage smoke job was still pending at 10:52 UTC.

The [Arch job for #187](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52223242800/job/161493848429)
timed out connecting to the Rust distribution server for the 1.100.1
channel manifest. The rerun brought all ten checks to passing on
`ed0e00dda7c8213beb03d38b28d76fb979f59f23` without changing the branch.

On [#253](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52224941390/job/161499271516)
Arch reported a failure in `private_writable_workdir_and_cleanup`.
The available log tail names the test but omits the assertion. #181
changes how that test creates its decoder executable. The earlier
executable fixture race is a hypothesis for this run. In a controlled
Linux reproduction using the script from
`75dde0078490f742d16ff880f9af1e175bd89a05`, all 50 launches failed with
`ETXTBSY` while a fork held the writable file descriptor. All 50 succeeded
after the fork exited. The writer from
`52a07c15250aaeb626c24c26bd0d52efad3fdd8a` succeeded 50 times with a
competing fork. This does not identify the omitted assertion.
All ten checks passed on the unchanged #253 revision after a retry.

The [Windows test on #168](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52225913812/job/161502358957)
timed out waiting for the first OpenHPSDR discovery packet. On Linux,
main refused every Protocol 1 request above port 65524 in 15 trials.
The same test reached the corrupt IQ packet and stopped correctly
in three trials at 65524. The hosted log omits the port and the
child's stderr, so the cause on Windows is still unknown. #307 at
`14464e4f139085ea07bad513ce806ccec60ed093` passed 140 endpoint checks.
The CLI test now reports both missing details if discovery fails.
After a Windows retry, all ten checks passed on #168 at
`482e9e44ab49eb4c9f5a31fe996ccfe478593a8e`.

The [Windows job on #143](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52264873467/job/161627357359)
also timed out at the first discovery read on line 38. At
`978a317fb6770a08c0eb3389de251252c7ba3909`, #143 only changes
PCM audio input. The log did not include the UDP port or CLI error.
The [Windows retry](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52264873467/job/161662372752)
on the same commit was pending at 10:52 UTC.

The [Apple Silicon job on #306](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52235151684/job/161531668272)
at `0fe3d42ad0099d8a02c7455b37b0696d140959f2` lost the audio-start channel in the desktop
IC-7760 receiver loss test. #56 covers the core simulator tests.
The desktop test scheduled audio only 20 ms ahead.
A slow watchdog launch can use up that interval and the 100 ms grace
period. The worker then exits without calling the audio sink. I requested
a retry of that Apple Silicon job. The log omitted the worker result,
so the reason for that particular disconnect remains unconfirmed.

I inserted a pause immediately before watchdog creation in local
simulation builds only. With a 180 ms pause, main at test revision
`d209dec7a5633d89d8c0c5940a5dd6a9933b7d18` and #306 at test revision
`cd2a3a10f3153a85fa603f443e223f038ead2208` each reproduced the same
disconnect in 12 of 12 trials. [#317](https://github.com/EdmundLimBoEn/tdigi/pull/317) at `ddc7282cb7d88e5f310fb76de39a172922e4bbb8` uses the
regular FT8 slot schedule and reports the worker result on disconnect.
The delayed build `9e80916b011aa9807e6efe7115b8b77a898672c4` passed
12 times at 180 ms and four times at 240 ms. At 380 ms both trials
correctly failed with the missed-start error. The production controller
and timing limits are unchanged.

The [Apple Silicon job for #247](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52236537732/job/161536032351)
failed opening the Protocol 1 loopback receiver in
`hl2_requires_permit_and_encodes_stereo_tx_after_silent_audio`. The driver
rejected the settings before discovery. The port was the only variable
in that profile. This matches the limit fixed in #307. The job did not
record the assigned port.

I varied only the socket port in that test. With #247 at
`450a6a8b5fe3f6d4028588c5157ed0316ec8ba7e`, local fixture
`5c4cef2c42463820c9483070dc43c67ba1457e76` passed at 65524 and reproduced the error
on all eleven ports from 65525 to 65535. With #307 added in
`0112bba7cba8279fc061005d9f0d3ed27ffd573f`, the equivalent fixture
`caa110825a757d13e2a252dff26803c64f94eb08` passed on all twelve ports. This used
loopback UDP and simulated audio.
The Apple Silicon retry on #247 passed on the same commit, bringing
all ten hosted checks to passing at `450a6a8b5fe3f6d4028588c5157ed0316ec8ba7e`.

The [native Linux job on #301](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52227993370/job/161509007580)
counted 39 spectrum frames produced but 40 delivered and drawn.
All ten checks passed on the retry at
`74de524fb5bbcf5e46e692044c9dfc1e3e01a9ca`. I
reproduced that result by delaying the last status update by one frame.
The status and spectrum events arrive independently. In 675 simulated
timing cases on main, 540 reported the wrong count and 153 reported
negative skipped frames. [#309](https://github.com/EdmundLimBoEn/tdigi/pull/309) at `ef88808d3f996ae647556d50fbc1ae352f63ea52`
carries the production count on the frame being drawn. All 675 cases
passed with unchanged smoke thresholds. The local release desktop also
passed the complete Linux smoke script under Xvfb with WSJT-X and JS8.
Over 5.111 seconds it counted 40 produced, 32 delivered, 32 drawn and
eight skipped deliveries. This exercised the built executable directly.

The [Windows job for #220](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52211580828/job/161456517398)
passed the standalone decoder checks. The installed desktop smoke then
reported a missing effective decoder path. The check inspected the path
before reading the replay status. A failed replay clears the effective
settings, so this message cannot identify the original error. I reproduced
the masking with PowerShell 7.5.5 on Linux using both launch and read
errors. [#298](https://github.com/EdmundLimBoEn/tdigi/pull/298) at `7c9b884e357899a52f9cd1c980dffbd729ad9d4d`
passed 11 synthetic cases and two reports from the Linux desktop under
Xvfb. The valid replay showed two expected messages. The invalid profile
preserved the actual configuration error. The Windows check passed on the unchanged #220
revision `0a068757aca754586cae216c886dd598f3568978` after a rerun. The
original replay failure remains unexplained.

At 07:47 UTC on 27 December, 72 of the 133 open code PRs from this run
through #282 had passed their hosted checks. The other 61 showed at
least one failure. #280 passed after the macOS download rerun.

- The Linux-only ALSA child was missing on [#209 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52062869536/job/160979738281),
  [#220 on Windows](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52063387216/job/160981357698),
  [#222 on Windows](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52069093302/job/160999549709)
  and [#282 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52062344040/job/160978043341).
  The fix stays separate in #280.
- [Arch on #220](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52063387216/job/160981357601)
  passed the directory `.tmpR16wso` to the dynamic loader. This matches
  #245's reproduction. [macOS on #222](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52069093363/job/160999549314)
  ran out of time fetching WS source before reaching the radio tests.

At 05:21 UTC on 27 December, 74 of the 132 open code PRs from this run
through #281 had passed their hosted checks and 58 had at least one
failure. Jobs can still be in progress on the latter group. This excludes
PRs already incorporated into main.

- The [Windows](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52060524022/job/160972249268)
  and [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52060524064/job/160972249281)
  builds for #281 both ran the ALSA launcher without its Linux-only
  child. #280 corrects that independently. Windows reproduced the same
  problem on the log branch. I kept the new desktop and log PRs separate.
- The [macOS build for #280](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52060362654/job/160971740802)
  timed out while downloading the source before testing. I requested
  one rerun. On the [log branch](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52060559626/job/160972457105)
  four HTTP 503 replies preceded a download of 55,190,150 of 80,018,734
  bytes. The next transfer received only about one second. I am testing
  whether the verified downloader can retain those bytes on recovery.

At 02:58 UTC on 27 December, 168 of 225 code PRs through #278
had passed all hosted checks, 55 had at least one failure and two
were still running.
The comparisons below use the indicated commits and include earlier
attempts.

- All ten checks passed on #191 at `05ab8b3d` and #276 at `7524b5f6`.
  The [IC-705 AppImage build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52044217791/job/160919871143) and the new ADIF branch #278 were
  still running.
- All ten checks passed on #144 at `a8d3da81`, #253 at `221c22a3`,
  #273 at `d1749741` and #274 at `a274b913`, including the
  [macOS test without SoapySDR](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52037144995/job/160897154130).
  The [#275 AppImage build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52038558497/job/160901663571) received HTTP 503 while
  downloading an Alpine recipe file. The [log Arch build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52038770821/job/160902450441) at
  `fafc71bd` received HTTP 403 while fetching Qt WebSockets from KDE.
  See #230 for Alpine fetches and #226 for reuse of verified Qt sources.
- All ten checks passed on #83 at `2c9a5f53`. The
  [log AppImage build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52037299883/job/160897735084)
  at `ca1a0d56` hit HTTP 503 while fetching an Alpine recipe. This
  is the same download path exercised separately in #230.
- All ten checks passed on #101 at `e1df9b97` and #241 at `8ed73a0b`.
  The [#271 Linux job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52008718427/job/160805788327), [#272 Linux job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52008826240/job/160806132362)
  and [macOS log build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52012690953/job/160818523778) at `a7482b6a` timed out
  fetching the verified WS source. Local packaging tests do not cover
  upstream availability.
- At `d4e8e3af`, #180 encountered HTTP 403 on
  [Arch's Qt download](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52006778436/job/160799491010) and HTTP 503 on
  [AppImage's Alpine recipe download](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52006778436/job/160799491226).
  See #226 and #230 for the independent recovery changes.
- Both [#270 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52006518629/job/160798662064) and
  [#270 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52006518743/job/160798662515) reached the WS download limit twice.
  The second macOS transfer delivered 42,702,758 of 51,476,408 bytes.
  See #118 for the separate verified download changes.
- Earlier builds of #52 at `1b20021c`, #231 at `10c587c3` and #118 at
  `ec2f91e2` each passed all ten jobs.

- #118 at `865d7176` passed all ten checks, including [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51993222825/job/160756062715)
  and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51993222889/job/160756063214). The other branches still use the original
  download code. The [#52 AppImage job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51999501461/job/160776136395) at `089c39a5` and
  [#268 macOS job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51997364280/job/160769259460) both timed out fetching WS twice.
- On #269 the [Arch build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52000245516/job/160778545119) received HTTP 403 on the KDE
  Qt WebSockets fetch. Both [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52000245572/job/160778545019) and
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52000245516/job/160778544619) timed out during the WS download.
  The log-only build at `484645c8` also had WS timeouts on
  [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52000034549/job/160777994773) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/52000034425/job/160777963290).
- #266 passed all ten checks. The [#150 macOS job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51995376808/job/160762902213)
  and [#267 AppImage job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51993892194/job/160758182702) each timed out while fetching
  the WS source archive, including the resumed transfer.
- On #180 the [AppImage retry](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51922744123/job/160541194619)
  ran out of time after the earlier Alpine HTTP 503.
- The [first #230 rebuild](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51911102440/job/160496344123)
  produced an identical binary but different source archive digests.
  The follow-up at `2da058a2` passed local archive checks.
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51927162690/job/160547677129)
  and [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51927162712/job/160547676552)
  stopped before verifying the rebuild on GitHub.
- The [#232 macOS job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51927588566/job/160549037926)
  stopped after the first transfer and its resume both hit 90 seconds.
  #118 handles these slow transfers separately.
- The same download stopped [#233 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51929831285/job/160556089390),
  [#233 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51929831303/job/160556089593)
  and [#234 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51930449509/job/160558013956).
- [#235 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51933067358/job/160566281792) and
  [#237 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51933527278/job/160567742390) ran out
  of time downloading WS in the AppImage job. The updated #135 hit the
  same problem on [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51934091955/job/160569530266)
  and [Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51934091899/job/160569529982).
  Linux also saw two HTTP 503 replies. Both the
  [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51934786164/job/160571867413)
  and [Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51934786213/job/160571863539)
  builds of the log at `7bae95fd` stopped fetching WS.
- On [#236’s Arch job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51933147102/job/160566546102)
  and [an earlier log run](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51933283593/job/160567071923),
  KDE returned HTTP 403 during Qt WebSockets retrieval. #226 addresses
  repeat fetches of that source.
- On #238 both [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51938590623/job/160583716414)
  and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51938590698/job/160583716690)
  timed out downloading WS. [#239’s Arch job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51940102599/job/160588481502)
  hit HTTP 403 retrieving Qt WebSockets. The Qt 5.15.19 tag predates
  the exact Arch pin by two [KDE patches](https://community.kde.org/Qt5PatchCollection).
  Neither official Qt remote advertised the two commits, and the tag’s
  archive failed the recipe checksum. A cold build still needs KDE.
- The WS download failed on both platforms on #240
  ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51940567287/job/160589925446) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51940567173/job/160589925855)),
  #241 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941569999/job/160593096012) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941570005/job/160593096335)) and
  #242 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941691273/job/160593466888) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941691277/job/160593467186)).
  Each reported a partial timeout. #241 also hit HTTP 504 on Linux and
  #242’s first Linux connection closed with 69,758,104 bytes outstanding.
  The [updated #118 macOS job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941921622/job/160594177135) passed.
- The log branch at `05610017` also failed to retrieve WS on
  [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51944539713/job/160602461844) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51944539782/job/160602462194). The latter included HTTP 503.
- The updated [#118 AppImage build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51941921794/job/160594177929) passed too.
  Other branches still use the original downloader. WS returned HTTP 503 on
  #243 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51947761447/job/160612478523), [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51947761469/job/160612478953)), #244 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948116496/job/160613612686), [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948116487/job/160613612695)),
  [#245 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948430189/job/160614607127), [#246 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948638444/job/160615261932)
  and [#69 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51951079024/job/160622921907). The [#246 Linux transfer](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51948638464/job/160615263499)
  and [#247 macOS transfer](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51949802684/job/160618941551) timed out on the initial
  download and resume. #247 then received HTTP 504.
- The [#247 AppImage job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51949802547/job/160618941440) reached HTTP 503 on WS
  after two timeouts, and [#69 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51951079003/job/160622922097) received HTTP 503.
  On #52 at `a8e94d77`, [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51954993005/job/160635189800) hit HTTP 503
  and [Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51954993115/job/160635191366) timed out twice downloading WS.
  [#249 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51957050964/job/160641635557) received HTTP 503
  while downloading an Alpine recipe file, the specific failure
  exercised by #230. [Arch on the log branch](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51957475562/job/160643071070) at `58b95581`
  stopped at the KDE Qt WebSockets download with HTTP 403.
- Both WS attempts timed out on #83 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51957219696/job/160642168853)
  and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51957219656/job/160642168348)) and #248
  ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51956768759/job/160640762595) and
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51956768796/job/160640763174)).
  [#250 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51962354816/job/160658266764) received 21,428,920 bytes
  of 80,018,734 before the first timeout and 24,367,080 more before
  the second. #118 addresses this interrupted transfer pattern.
- Both transfers of the WS source archive timed out in each of the
  [#119 macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51964869463/job/160666208614),
  [#119 AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51964869299/job/160666209598),
  [#147 macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51963648145/job/160662365273),
  [#147 AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51963648169/job/160662365765) and
  [#202 macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51963089875/job/160660603422) jobs.
  The log at `8fab6944` hit the same limit on
  [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51965469071/job/160668222948) and
  [Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51965469078/job/160668219872).
- [#64 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51967013634/job/160673008001) hit a timeout and HTTP 503.
  [#251 on macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51967806249/job/160675535910) saw a short transfer and
  HTTP 503. Its [AppImage build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51967806120/job/160675534512)
  also ran out of transfer time. [#252 on Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51970263409/job/160683305615)
  stopped fetching an Alpine recipe with HTTP 503, the case covered by #230.
- The WS source mirrors returned HTTP 503 for #253
  ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51970979083/job/160685598729) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51970978901/job/160685597984)),
  #254 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51971110184/job/160686010297) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51971110214/job/160686010424))
  and the log at `a5adc5bd` ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51971253436/job/160686454785) and
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51971253502/job/160686455560)). A local cold fetch with #118
  also exhausted its time budget after resuming to 52,707,802 of
  80,018,734 bytes. I kept the checksum requirement and am testing
  how to give progressing transfers more of the same budget.
- On #255 the [Arch build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51974259129/job/160695919646) and on #257 the
  [Arch build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51975427008/job/160699601201) received HTTP 403 for Qt WebSockets.
  The WS source downloads also timed out for #255 on [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51974259191/job/160695919440)
  and [Linux](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51974259129/job/160695919631), and for #256 on [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51974918308/job/160697982392).
  #256 [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51974918281/job/160697982867) and #257 [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51975427007/job/160699601235)
  received HTTP 503 for the same WS source. The separate
  [log build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51975565233/job/160700155550) at `2884df5e` got HTTP 503 in
  `runtime-package-sources.py`. These jobs do not include the independent
  packaging fixes. I kept the existing checks and recorded each first
  failure once in the totals.
- On #258, [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51977340766/job/160705630715) got HTTP 503 fetching the WS source.
  The #259 [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51978378851/job/160708907454) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51978378812/job/160708907596) jobs ran out of time while
  downloading it. The separate log at `e37ec538` saw another
  [timeout](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51978499937/job/160709422449) and [HTTP 503](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51978499950/job/160709392494).
- On #260 both [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51980841879/job/160716693375) and [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51980841859/job/160716693616) timed out downloading the WS source.
  The same download timed out in the #261 [macOS build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51982963571/job/160723453766) and the
  [log build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51983182071/job/160724152568) at `c199c8fb`. On #262 the [Arch build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51983609545/job/160725515765) got HTTP 403
  fetching Qt WebSockets.
- WS fetches also stopped after HTTP 503 on #263 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51984784168/job/160729241117),
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51984784218/job/160729242148)), #264 ([macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51985781705/job/160732405112),
  [AppImage](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51985781678/job/160732405093)) and the [log build](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51986543728/job/160734800318) at
  `801d7750`.
- During #265, the [macOS transfer](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51990441456/job/160747182253) ended
  18,463,858 bytes short and hit HTTP 504 then 503. The
  [AppImage job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51990441469/job/160747183016) also stopped fetching
  the same verified WS input with HTTP 503.

On the log branch at `1354ed77`, [Arch](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51923774108/job/160537048007)
stopped at KDE’s HTTP 403 and [macOS](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51923774088/job/160536956545)
timed out on three partial WS downloads. #210 is a separate series.
[Local results](#review-queue) cover each branch independently.
The remaining entries document simulator failures and earlier packaging incidents.

- The Apple Silicon mock received an empty message while waiting for
  the next KiwiSDR setup command on [#87 at bb56068](https://github.com/EdmundLimBoEn/tdigi/actions/runs/49896582196/job/153791534707),
  [#138 at 063c7b6](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50559785546/job/156007464261),
  [#147 at dcfe7be](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50658947429/job/156317183466),
  [#151 at 86ba63d](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50579891675/job/156070470792),
  [#158 at f246c4d](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50653912660/job/156301396573),
  and [#184 at 4c3c490](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50626295829/job/156214876040).
  Closing the fifth connection during setup reproduced that symptom on
  Linux. The hosted output did not identify the frame type. See
  [#61’s shutdown handling](https://github.com/EdmundLimBoEn/tdigi/pull/61).
  An [earlier log-only job](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51881229862/job/160400787834)
  had the same assertion after 298 other tests passed.
- On [#108 at b77b45a](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50516294591/job/155871446116)
  the IC-7760 simulator disconnected during startup. A controlled delay
  reproduced this in 12 of 12 trials. The same 12 passed with
  [#56’s simulator startup fix](https://github.com/EdmundLimBoEn/tdigi/pull/56)
  in a disposable source copy.
- On [#204 at `66665aa`](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50667742387/job/156344580297)
  the IC-7760 watchdog test reported an audio fault. Delaying thread
  creation by 180 ms reproduced the assertion in all 12 Linux runs.
  Repeating that trial with #56 passed 12 times. The original branch
  remains independent. The exact macOS scheduling delays are unknown.
- The [Arch build on #98](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51888749836/job/160424961287)
  stopped at HTTP 403 while fetching Qt WebSockets from KDE. After
  the other jobs finished, I retried Arch on the same commit. The same
  source succeeded on the unchanged #167 retry.
- The [AppImage job on the log at c75c1a1f](https://github.com/EdmundLimBoEn/tdigi/actions/runs/51889658333/job/160427957998)
  stopped on HTTP 503 fetching a raw Alpine source recipe. A local
  regression reproduced this failure before any runtime source pack
  was created.

### Reproducing the 225 code PRs through #278

The first 14 sets cover #52 through #242 once, excluding the separate
series in #210. Sets `15` to `18` add #243 through #250 and include
newer revisions of #52, #69, #83, #147 and #202. Sets `19` to `24`
add #251 through #260 and newer revisions of #64 and #119. Set `25`
adds #261 through #264. Set `26` adds #265 through #267 and updates
#118 and #150. Set `27` adds #268 and #269 with #52 at `089c39a5`.
Set `28` checks #270 with the revised #180 and #241.
Set `29` checks #271 with #272.
Set `30` checks #273 and #274 with the revised #83, #101, #144 and #253.
Set `31` checks #275 and #276 with the revised #191.
Set `32` checks #278 with #52 at `d468c7c9`. The independent USB audio
PR #277 is included in the overlap table only.
These sets pin the exact revisions used in each trial. Set `02b` adds #56
for the simulator. Set `05b` adds #205 to pace the CW fixture, and `05c`
also includes #54 to measure progress during stalled-consumer tests.

I used [the checker from #218](https://github.com/EdmundLimBoEn/tdigi/pull/218)
to apply each set in both orders to separate copies of `7a47238`.
For this comparison I replaced Cargo with a file comparator. All 70 trees
matched the expected contents and executable bits, covering 25,128 file
comparisons. The comparison excluded Git metadata and generated Tauri
schemas in two previously built copies. Building and running the sets is
a separate check.

The published function also passed an all-target Cargo check for all 35
groups through #278 (`01` to `32`, including `02b`, `05b` and `05c`),
using Rust 1.100.1 with `custom-protocol,soapy`. The runtime checks below
are separate.

| Set | Local results |
| --- | --- |
| 02 | 401 non-desktop and 96 desktop release tests passed. With SoapySDR the simulated audio stop test disconnected. Delaying thread creation reproduced it. |
| 02b | Adding #56 kept the test connected. 499 debug, 507 release with SoapySDR and 33 JavaScript tests passed, along with the five Clippy checks. |
| 03 | 441 debug, 358 non-desktop release, 79 desktop release, 451 release with SoapySDR and 30 JavaScript tests passed. All five Clippy checks passed. |
| 04 | 390 debug, 325 non-desktop release, 64 desktop release, 398 release with SoapySDR and 33 JavaScript tests passed. All five Clippy checks passed. |
| 05 | 315 non-desktop and 67 desktop release tests passed. With SoapySDR the CW backpressure test accounted for 250 of 260 expected characters. |
| 05b | With #205, all 315 non-desktop, 67 desktop and 391 full SoapySDR release tests passed. Debug timed out on scope delivery with Listen off. |

<details>
<summary>Compile a set in the listed order using its pinned commits</summary>

Use a full-history TDIGI checkout with the listed commits. In a
single-branch clone, fetch the Astra refs with
`git fetch --no-tags origin 'refs/heads/astra/*:refs/remotes/origin/astra/*'`.
For a shallow clone, fetch the full history first. If a pinned commit
is unavailable, a newer tip will give a different result.

Install the [Linux build dependencies and Rust toolchain](https://github.com/EdmundLimBoEn/tdigi/blob/7a47238ee7840cc4eb44dcab39782ccbdf88ac8d/.github/workflows/desktop.yml#L20-L35)
and set `export RUSTUP_TOOLCHAIN=1.100.1` for the temporary build.
The function runs one Cargo check in the order shown. The tests and
reverse-order file comparisons were separate runs.
Use only revisions you trust. The checker compiles all targets, including
build scripts, with the desktop and SoapySDR features enabled. It keeps
the combined source outside the checkout and leaves branch tips unchanged.
For example, `tdigi_check_set 13` checks #233 with #238. A nonzero exit
can also indicate a missing commit or missing native dependency.

```bash
tdigi_check_set() {
  local checker=6b1c8c5d8bae521b2f9889f5b81563b0d2552dd9
  local base=7a47238ee7840cc4eb44dcab39782ccbdf88ac8d
  local -a tips
  case "${1-}" in
    01) tips=(
      52=1b20021cc034 53=baf19e1e827c 54=1b96299ffa5e 56=beb990b2243c 58=eb3c7b1835b4
      59=30dde2d99989 60=b825cef3429b 61=0fd964f89353 62=05f0da3d38d9 63=026fec0b2fb5
      64=0176ff077ef6 66=5f821cbb50fc 67=8e4f405ac0fa 68=903c711ad910 71=711a877f5dd2
      72=248e5821dd2b 75=f6d044128e1b 76=4be22b40ce5b 77=976d7b70a203 79=c0e12f9679fc
      82=1fdb23f4a34b 84=e1b60d9aa1c7 85=177b9f80c5b0 86=755de7fbe697 87=bb5606800df1
      88=ffe0420ec87b 90=e3909bfdde93 91=6612ecd2c4ae 92=d7635dbbf0ce 93=4d25fe8a97ae
      94=efdb64d691c2 95=7c0bbdeee7ae 96=969a96b54c71 97=dc086130ae8e 99=7f157768b586
      102=40f709ad1e90 103=6cd989993169 104=a93816e4bc07 106=299e4458c5ab
      107=82f5aefe5e22 109=2a74cb31417d 110=f47cf8f53c13 111=81dc8bbeb2a7
      113=6981769e6350 114=7f0894f23f49 115=00b30c009394 116=c49927685068
      117=55f5a796394a 118=ec2f91e210fe 120=40be4f9ba4bd 121=2fe7e639a405
      122=074a2bbeaaee 123=10ad3be8b355 124=af0a106f1f79 126=806a9388a393
      128=0f57e3b57933 133=afc6771256af 134=2e7ba4bd2576 135=c2501136c86e
      136=c0bfdd7a5f70 138=063c7b6d9724 139=5134bfa9a875 140=8ba516886117
      144=f55a7b2dac54 148=122d0b19f745 150=eb53d51c3866 151=86ba63d2e903
      152=36012aee0d4f 156=4bfa006f0c3f 157=454a289f0f17 158=f246c4d21dcc
      159=11f4078809c1 161=08f30476f082 165=63bca9710c56 166=e226d5a79d79
      172=083b252fb4fe 173=73538b42d3f1 176=5848df351ab5 178=7501ef319f66
      181=4de9b630f7de 182=9bf853dbc69e 184=4c3c490452e6 185=9d4c0e61a7cf
      188=b94e489fb306 190=ed59a1869d09 192=eba8a40b0138 195=368a2ee2ace7
      196=53d3abd08387 197=f0ff052aab46 199=7391c8dc01b9 201=ecc5dc2f0c99
      203=dcdd7053925b 205=d0849c6804f5 208=ba0935e95e08 223=2257123f4f03
      224=ec37f86e1c35 226=6f8c9c152b5c 230=2da058a26dbe
    ) ;;
    02|02b) tips=(
      65=56efb3847070 73=c8b4566185ff 78=ec43255a690e 80=e0cb3848900a 89=6e019a2bf6ac
      100=f96afa8f1fca 101=d68257318fe7 112=f450800c3916 119=d8352bff5e46
      127=e933f4fcb08b 130=fb7ddc58dce5 132=bf4a2b79a9db 137=b88934453a7f
      142=d3ccf79462e6 143=f95bfdf0141d 145=fe7c3e0011f8 146=c0ab751fc2bc
      155=5341aaf911a6 160=4e85d3272fad 169=0053609f815f 175=b608ea6e06f8
      183=a53c44a1379f 186=4cf63d937291 189=b60aa8821fcd 193=ada311fea147
      198=f7465f819e98 200=76fc7f5105b7 206=c4dbf1ee0352 211=af3547ce8d40
      213=7d49cd312f20 215=770e6a039c5f 218=6b1c8c5d8bae 228=42864826bc09
      229=1112d40ecdac
    ) ;;
    03) tips=(
      57=ba875b3aa790 74=d635b1934193 81=b6a5ed7c9578 83=da6c64155b49 98=7d5b1fba8af4
      105=b13054f1c3f3 108=b77b45a58ae9 129=ea55b381993b 141=16808db8bc16
      149=2c2c650f9142 162=4c44bb425b12 164=10373ed34058 170=eb160368cfc2
      177=c10dbcd20291 187=272d4c971ddf 194=cf408bf02417 202=4316989f7863
      207=1280352d5857 214=3dba1528f5fc
    ) ;;
    04) tips=(
      154=fc43a5ac42f5 204=66665aa48bf1 209=8eef4fa55ab0 219=29f0e844f7e2
      220=981b01eecbb1 222=61c3668bac6c 225=9964d1c1956b
    ) ;;
    05|05b|05c) tips=(
      174=0a0d5f73bd5c 179=8ca4ec79c142 212=054634426425 216=73c4ca441ee2
    ) ;;
    06) tips=(
      55=fc1574674451 131=04ce0a84cbc5 147=dcfe7be764db 153=c1c13cd8dac6
    ) ;;
    07) tips=(
      70=956444b09915 125=e3d13ae55cd8 163=4878d865ffb9
    ) ;;
    08) tips=(
      171=e0c95e11d33e 180=dbeab85fb018 227=aba365251087 231=10c587c33fc8
    ) ;;
    09) tips=(
      167=700ebbe4ee82 217=81cbc5edc57b 232=1ad42de8fd8b
    ) ;;
    10) tips=(
      69=3f3c39bba8d6 168=10753c6b2c71 235=4ebf74eeb5a9
    ) ;;
    11) tips=(
      191=0146583713cc 221=d4823d631f78 237=eb59b2b38dd2
    ) ;;
    12) tips=(
      234=37692ea2d390 236=bc6af20176f8
    ) ;;
    13) tips=(
      233=cb94dffdc9ac 238=659a4664553c
    ) ;;
    14) tips=(
      239=7abfdfc9a170 240=afefba567b1a 241=80a26a6dcff6 242=686d48bb0dc4
    ) ;;
    15) tips=(
      243=a0bd894ce265 245=f880dd5247d7 246=689745912a87
    ) ;;
    16) tips=(
      52=a8e94d77e595 69=00fc85c7539b 244=df91d0d1aaef 248=c31e3d56d92c
    ) ;;
    17) tips=(
      83=543b1cf31794 202=f624d67987f8 247=32a6800fbc4b 250=351f6684f716
    ) ;;
    18) tips=(
      147=3ac0966ec342 249=16f64aa5577a
    ) ;;
    19) tips=(
      119=39e0f8b258f7 258=24d7b5f128f2
    ) ;;
    20) tips=(
      251=60ef0bf7c22a 259=260cbd7e3f88
    ) ;;
    21) tips=(
      252=5b07dc7c8e55 260=987f93e54364
    ) ;;
    22) tips=(
      64=c75c3ec09997 253=fdd297b325d5
    ) ;;
    23) tips=(
      254=ae46ae0408af 255=6f337b8aef47
    ) ;;
    24) tips=(
      256=8c18849d58d7 257=e802e42fc8dc
    ) ;;
    25) tips=(
      261=df51fdb42214 262=9135fbbeef11 263=4a3b63ac1dec 264=683d52d05509
    ) ;;
    26) tips=(
      118=865d71768a86 150=db5f72024635 265=d034fb7838e7 266=3c440f47545c
      267=48bac33c91be
    ) ;;
    27) tips=(
      52=089c39a54b55 268=de8b251eae69 269=4a71c47082db
    ) ;;
    28) tips=(
      180=d4e8e3af60f7 241=8ed73a0b649a 270=0e31eca5ee1d
    ) ;;
    29) tips=(
      271=6eb16a5fa8e8 272=742c2f26d27a
    ) ;;
    30) tips=(
      83=2c9a5f53ce8a 101=e1df9b97e4e6 144=a8d3da815423 253=221c22a3fd24
      273=d174974154d1 274=a274b913bc59
    ) ;;
    31) tips=(
      191=05ab8b3d000d 275=0ff2073e5f2d 276=7524b5f6cd1c
    ) ;;
    32) tips=(
      52=d468c7c91c5c 278=30a49f2afb3c
    ) ;;
    *) return 2 ;;
  esac
  if [[ $1 == 02b ]]; then
    tips=(56=beb990b2243c "${tips[@]}")
  elif [[ $1 == 05b || $1 == 05c ]]; then
    tips=("${tips[@]:0:2}" 205=d0849c6804f5 "${tips[@]:2}")
    if [[ $1 == 05c ]]; then tips=(54=1b96299ffa5e "${tips[@]}"); fi
  fi
  (set -o pipefail
    git show "$checker:scripts/check-branches.sh" |
      bash -s -- "$base" "${tips[@]#*=}")
}
```

</details>

### 95 changes checked together

This earlier trial used different revisions of #52 and #86 from set
`01`. I applied the 95 revisions below to two disposable copies of `7a47238`
in opposite orders. All 378 paths had identical contents and permissions.
No hand edits or branch merges were needed. The set includes #52 at
`e838d4b2d` and the three fixes for recurring test failures in #54, #56
and #61.

The Linux workspace build, 581 debug tests, 95 JavaScript tests,
formatting and five strict Clippy checks passed. Release checks passed
467 tests outside the desktop, 111 desktop tests with the custom protocol
and 591 workspace tests with SoapySDR and the custom protocol. All 24 IC-705
pseudo-terminal trials passed. The stalled decoder, watchdog and busy
KiwiSDR tests each passed three more times sharing one CPU with a
busy process. The per-PR table below records separate verification.

<details>
<summary>Tested PR numbers and commit prefixes for this set</summary>

```text
#52  e838d4b2d   #53  baf19e1e8   #54  1b96299ff   #56  beb990b22
#58  eb3c7b183   #59  30dde2d99   #60  b825cef34   #61  0fd964f89
#62  05f0da3d3   #63  026fec0b2   #64  0176ff077   #66  5f821cbb5
#67  8e4f405ac   #68  903c711ad   #71  711a877f5   #72  248e5821d
#75  f6d044128   #76  4be22b40c   #77  976d7b70a   #79  c0e12f967
#82  1fdb23f4a   #84  e1b60d9aa   #85  177b9f80c   #86  744c4bb43
#87  bb5606800   #88  ffe0420ec   #90  e3909bfdd   #91  6612ecd2c
#92  d7635dbbf   #93  4d25fe8a9   #94  efdb64d69   #95  7c0bbdeee
#96  969a96b54   #97  dc086130a   #99  7f157768b   #102 40f709ad1
#103 6cd989993   #104 a93816e4b   #106 299e4458c   #107 82f5aefe5
#108 b77b45a58   #109 2a74cb314   #110 f47cf8f53   #111 81dc8bbeb
#113 6981769e6   #114 7f0894f23   #115 00b30c009   #116 c49927685
#117 55f5a7963   #118 6076bba66   #120 40be4f9ba   #121 2fe7e639a
#122 074a2bbea   #123 10ad3be8b   #124 af0a106f1   #126 806a9388a
#128 0f57e3b57   #133 24e2f0021   #134 2e7ba4bd2   #135 db0bafea4
#136 c0bfdd7a5   #138 063c7b6d9   #139 5134bfa9a   #140 8ba516886
#144 f55a7b2da   #148 122d0b19f   #150 eb53d51c3   #151 86ba63d2e
#152 36012aee0   #156 4bfa006f0   #157 454a289f0   #158 f246c4d21
#159 11f407880   #161 08f30476f   #165 63bca9710   #166 e226d5a79
#172 083b252fb   #173 73538b42d   #176 5848df351   #178 7501ef319
#181 4de9b630f   #182 9bf853dbc   #184 4c3c49045   #185 9d4c0e61a
#188 b94e489fb   #190 ed59a1869   #192 eba8a40b0   #195 368a2ee2a
#196 53d3abd08   #197 f0ff052aa   #199 7391c8dc0   #201 ecc5dc2f0
#203 dcdd70539   #205 d0849c680   #208 ba0935e95
```

</details>

The first 99-patch copy passed the text comparison but failed to
compile its tests. The older #98 constructed fields changed by #68.
The older #133 removed a method called by #145 and #194, and #194
constructed a test fixture changed by #145. A second build also
exposed an obsolete input fixture in #57 after applying #86. I left
#57, #98, #145 and #194 out of this particular run. A separate copy
with revised tests in #194 and the updated #133 passed 26 Rust tests,
eight JavaScript tests and strict desktop Clippy with #145.

### 33 more changes checked together

I kept #54, #56 and #61 from the 95-change run and selected 30 other
changes. The original combination exposed a failure in #119 with #160.
Interrupting WAV export discarded the file but reported success. The
smaller two-PR reproduction failed the same way. With the updated #119
at `d8352bff`, all 12 interrupted exports across both builds returned a
failure status and left no file. All 12 uninterrupted exports matched
byte for byte, and all 12 Ctrl-C stops during live reception exited
successfully.

The revised set applied to `7a47238` in both orders with identical
contents and permissions across 362 files. I checked those files against
the tested copy, excluding only Tauri's four generated schema files.
The Linux build, formatting, five strict Clippy checks, 493 debug tests
and 33 JavaScript tests passed. Release tests passed for 396 tests
outside the desktop, 95 desktop tests with the custom protocol and
501 workspace tests with SoapySDR and the custom protocol.

<details>
<summary>Tested PR numbers and commit prefixes for this set</summary>

```text
#54  1b96299ff   #56  beb990b22   #61  0fd964f89   #65  56efb3847
#73  c8b456618   #78  ec43255a6   #80  863309305   #89  6e019a2bf
#100 f96afa8f1   #101 d68257318   #112 f450800c3   #119 d8352bff5
#127 e933f4fcb   #130 fb7ddc58d   #132 bf4a2b79a   #137 b88934453
#142 d3ccf7946   #143 f95bfdf01   #145 fe7c3e001   #146 c0ab751fc
#155 5341aaf91   #160 4e85d3272   #169 0053609f8   #175 b608ea6e0
#183 a53c44a13   #186 4cf63d937   #189 b60aa8821   #193 ada311fea
#198 f7465f819   #200 76fc7f510   #206 c4dbf1ee0   #211 af3547ce8
#213 7d49cd312
```

</details>

### 23 changes checked together

This set includes the latest Listen and audio input fixes, the revised
mode filter in #207 and #81 at `b6a5ed7c`. I applied the
revisions to `7a47238` in both orders. All 362 paths matched, but the
monitor test from #98 still used the old decoder gate from before #54.

I changed just two lines of the test in a disposable copy. For the
decoder gate, use `CaptureGate::new(Duration::from_secs(30))` and send
`GateEvent::Release`. The independent audio gate stays as it was. The
rest matched the original set apart from four generated Tauri schemas.

The Linux workspace build, formatting, five strict Clippy checks, 451
debug tests and 30 JavaScript tests passed. Release checks passed 367
tests outside the desktop, 80 desktop tests with the custom protocol
and 461 workspace tests with SoapySDR and the custom protocol.

<details>
<summary>Tested PR numbers and commit prefixes for this set</summary>

```text
#54  1b96299ff   #56  beb990b22   #61  0fd964f89   #57  ba875b3aa
#74  d635b1934   #81  b6a5ed7c9   #83  da6c64155   #98  7d5b1fba8
#105 b13054f1c   #129 ea55b3819   #141 16808db8b   #149 2c2c650f9
#162 4c44bb425   #164 10373ed34   #170 eb160368c   #177 c10dbcd20
#187 272d4c971   #202 4316989f7   #207 1280352d5   #214 3dba1528f
#194 cf408bf02   #78  ec43255a6   #108 b77b45a58
```

</details>

### 48 changes checked together

I tested #52, #54 and #56 with 45 other changes that had no textual
conflicts in the comparison through #200. These 48 patches produced
identical files in forward and reverse order in disposable copies of
`7a47238`. Neither order needed a manual edit. This is a Linux check
of the specific revisions below, including the new IC-705 example.
The combined check used #52 at `3e0aaa3`. The later mode command change
at `e838d4b` passed the same 24 example trials on its own branch.

The workspace build, 466 debug tests, 80 JavaScript tests, formatting,
five strict Clippy checks, notices and packaging fetch tests passed.
All 24 IC-705 pseudo-terminal cases passed. The #54 test passed three
more times sharing one CPU with a busy peer. No physical radio was
connected. The release results in the table are for each PR individually.

<details>
<summary>Tested PR numbers and commit prefixes</summary>

```text
#52  3e0aaa36d   #53  baf19e1e8   #54  1b96299ff   #56  beb990b22
#60  b825cef34   #61  0fd964f89   #75  f6d044128   #76  4be22b40c
#79  c0e12f967   #82  1fdb23f4a   #87  bb5606800   #90  e3909bfdd
#91  6612ecd2c   #94  efdb64d69   #95  7c0bbdeee   #96  969a96b54
#102 40f709ad1   #103 6cd989993   #104 a93816e4b   #106 299e4458c
#107 82f5aefe5   #109 2a74cb314   #110 f47cf8f53   #111 81dc8bbeb
#114 7f0894f23   #116 c49927685   #117 55f5a7963   #118 6076bba66
#120 40be4f9ba   #121 2fe7e639a   #122 074a2bbea   #124 af0a106f1
#134 2e7ba4bd2   #135 db0bafea4   #156 4bfa006f0   #158 f246c4d21
#159 11f407880   #161 08f30476f   #166 e226d5a79   #172 083b252fb
#176 5848df351   #182 9bf853dbc   #184 4c3c49045   #185 9d4c0e61a
#192 eba8a40b0   #195 368a2ee2a   #197 f0ff052aa   #199 7391c8dc0
```

</details>

### When combining changes

**Desktop and SmartSDR across 56 changes.** The local build at
`7ad4dfd78bf2b73246ffb48ecb726d513f55e64a` added #299, #300 and #311 from
`ea2c97e42d1a3cf8918b95026bd4ec62925d02b5` and the five independent
revisions #319 through #323 to the 48-change desktop check at
`f15585db5baa0f942e3aa8e3635ee63d13d9e73a`. It passed 818 Rust
tests (19 ignored), 137 Node tests, both strict Clippy runs and the
workspace build. All 47 desktop picker tests passed with the custom
protocol and SoapySDR. The separate native receiver test used simulated
SoapySDR hardware.

Four new pairs have text conflicts. In the controller, keep
#180’s primary capture watch beside #319’s capability check. In the
SmartSDR fixture, retain #300’s stream-start flag and #320’s distinct
packet values. In the feed, apply #250’s receiver and frequency checks
to each line from #321. Keep #248’s minimum CW confidence within that
line. These resolutions were local. The PRs remain independent.

The 16 virtual USB retunes passed using #318’s expected CW and LSB
filters. A first run with the older test expected a USB reset on the
move to 7.074 MHz. The combined receiver correctly kept CW at ±125 Hz.
Nine additional TCI retunes passed. Across 25 TCI and USB snapshots
the desktop showed the correct mode, dial, filters and audio settings
without sending another tuning command. I also checked which controls
were available across 22 status updates and verified DAX audio and IQ
with the controller. All 80 packet trials, 26 queued status cases and
36 interlock scenarios passed. The text replays passed all 190
incremental display checks.

On Linux, the full `scripts/smoke-ui.sh` run used Xvfb, WebKitGTK,
WSJT-X, JS8 and the simulated receiver. It produced 53 reports and
38 screenshots. The desktop delivered and drew all 40 spectrum frames. The cleanup checks also passed 20 late-file races
and 80 exit and portal cases. In six extra desktop replays the RTTY and
both Olivia panels displayed the four expected lines. PSK31 retained
the four-line recording and hid its inactive panel on completion.
Both opposite-sideband replays stayed empty.

On the radio backend base, three separate decisions affect audio captured during tuning. [#282](https://github.com/EdmundLimBoEn/tdigi/pull/282) keeps a radio update available while the audio consumer is busy. [#294](https://github.com/EdmundLimBoEn/tdigi/pull/294) checks for that update when a read finishes and counts the uncertain period once. [#295](https://github.com/EdmundLimBoEn/tdigi/pull/295) checks that all slices fit on the observed sideband. The [current table](#current-checks) records each independent run.

A local combined build at `61146b7cf30c119e43c0a18cbbc6568e3066e051`
used #282 at `982ec8a0e6a523f69dce47a3300b460533a9d572`, the listed
#294, #295 and #180 revisions and #292 at
`18be6503aa28455ca6effb8c778a92aadc6890c8` and the first-packet
change in #296 at `0d4a3e9135eaffae298cc24ea929bdf8a996653c`.
It passed formatting, the non-desktop workspace build, strict workspace
Clippy and the focused receiver and CLI tests. The fixture runs covered
eight interruptions during startup, four stops with blocked audio, 12
FT4 dial or sideband changes near the slot boundary, 17 CLI and YAML
cases, two LSB frequencies decoded by `jt9` and all 75 ALSA loss trials.

- Keep the pending dial and its loss counter under the same lock. Report
  any loss on the previous segment before replacing it or returning an
  error. Stop the CAT worker before shutting down audio. The shutdown
  fixture in #292 also needs to initialize the loss counter from #180.
- With #294 and #295 together, retain the observed sideband when rebuilding
  the slices after a read crosses a retune. Check for the absence of a
  segment when dating the first USB packet after the #180 change.

I extended the combined receiver check with the input lifetime and clock
changes from [#57](https://github.com/EdmundLimBoEn/tdigi/pull/57) at `164286de341dcdcce738022be03289b77915b777`
and [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86) at `1aa2e336225125f4651cf4436fd5e9e837eb58d9`,
24-bit input from [#143](https://github.com/EdmundLimBoEn/tdigi/pull/143) at `978a317fb6770a08c0eb3389de251252c7ba3909`
and cancellable opening from [#147](https://github.com/EdmundLimBoEn/tdigi/pull/147) at `c61356353ab96c4b29b0a3d20ec2c6c30714c2de`.
Local build `253bbcdc137050ecac33f38f7ea4a418d40059ee` passed formatting,
the non-desktop build, strict all-target workspace Clippy, 69 focused
tests and the FT4 CLI boundary test. All 75 virtual ALSA loss checks
passed, including 21 unaffected inputs. The CAT interruption, timing
and two real LSB decodes also passed.

- Pass the signed and unsigned 24-bit conversion bounds through the callback
  as well as the dispatch function. Keep the specific clock-gap error
  while notifying the capture-loss handles for the affected channels.
- Use the bounded close acknowledgement in the simulated shutdown as
  well as real device shutdown. Keep the startup reservation until the
  live stream has been accepted or the cancelled stream has been dropped.

The 11-change check added #306, used the flrig revision of #292 and
retested #57, #86, #143, #147, #180, #282, #294, #295 and #296 together.
At `5b0d6c5256a88a9051d820a2dcf8d9cdfbe4a5da`, four #282 tests got a
connection reset on the simulated radio after Stop interrupted the final
reply. That socket can close with EOF or reset. The updated assertion
in #282 accepts either closure and still rejects another query. It
passed 100 repeated dial tests on its own.

Local build `2f962c8c714910032ef7820b6a4b99a1e38c442a` passed strict
workspace Clippy, formatting, 100 focused Rust tests and the FT4 CLI
case. The working combination keeps polling independent of the startup
token. The serial startup signal must expire before shared control
becomes available. The flrig, rigctld, ASCII and CI-V fixtures passed
45, 8, 42 and 36 interruptions respectively. No extra query reached
the radio in four blocked audio shutdowns. The replay and virtual-device
checks passed the FT4 boundaries, stereo LSB decodes and 75 capture-loss
cases (54 affected and 21 unaffected).

Combining #187 and #247 requires a change to the country file test.
Build `c02ea60fa3bfc94512e62a1c784478283333ba32` passed 96 UI checks but failed
to compile the CLI tests. Pass `Some("CQ K1ABC FN42")` to
`dx_suffix` in `cty_fields_cannot_split_or_control_a_decode_line`
to keep #187’s assertion with #247’s optional message.

With that correction, `9b40afbbb237b3680cf91ae451cc193137f102fe` passed strict workspace
Clippy, 96 UI checks, 54 focused core tests, 25 desktop tests and the
CLI country, import and lookup suites. All 176 CLI lookups agreed with
the saved store and the desktop index. Ten mode checks and three grid
checks also passed. The fixture mixed FT4, FT8, JS8, Olivia, SWL reports,
DXCC zero and a simulated QRZ update. No remote service was contacted.

The 16 local input revisions for this check were

```
#164 cee4f982a51b7f756310a56589e0c84eeb916423
#169 8c83dd9b68c8239fc307e16c769faa2a4fda7655
#170 db888777411cc882c703ff5a1b8d9744ada15bb2
#184 f36f1eb4236a10e0769033469e0b894e77cfd05e
#187 ed0e00dda7c8213beb03d38b28d76fb979f59f23
#193 2d48e77441537880433b3b50393a341b53ea8fa8
#200 6c5666d8b999ae9f05dcfb6673ef0e72d1260614
#206 2b99c10c9589cf793423481814651e97c1b15c95
#234 01ff4b6d2088058aadc56e51273c4315d15b8afc
#247 450a6a8b5fe3f6d4028588c5157ed0316ec8ba7e
#259 c6d694e125a5a827fdf081ea6592f28e005dac63
#260 0cbd3364bb7c6a30bc430faa0346e5c4c43c014d
#269 2e384c5ba2489cabc2e4640c3561cf6fc4b6c6aa
#272 f7d578810511974bbf17f9a74f2144da6d6db54c
#276 6abdfaa8842aa376b445a2653e97efd737067ad4
#278 a3d76308ed070a9fdbcaaa817bc2801d5256b414
```

The five Hamlib changes (#219, #220, #225, #237 and #292) applied
cleanly together, but the initial build at
`b95fb6aaf2272fb5817e65c8a79c90741ca68375` failed to compile a test.
The #225 mock at `dad573da2365203ec6b4f2566b9e69923af6abc9` passed an
`Instant` to the production reader. #292 changed it to a deadline with
a cancellation token. The mock now reads lines through its own buffered
reader and keeps its socket timeout.

With the listed revisions, local build
`2bd9fe612b738116093ee362b4034816085b274b` passed formatting, strict
workspace Clippy and 42 focused tests. Both extra tests with the
installed Hamlib dummy rig passed on loopback. Ten repetitions of eight
tests each checked mode readback, stale replies, a stalled connection,
an immediate disconnect and release deadlines. No physical radio was
connected.

Adding #308 at `a243abb551ed8a9c7e78b762150fa83f6c621ae6` to these five branches
produced `aad51b74051a87b67d0ba43d59fb476caa32e4b5`. Both builds of #308 passed the
same 144 virtual ALSA startup checks, including 24 expected rejections of
AM or FM. Eight live changes per build covered mono and IQ with direct
CLI options and YAML. The combined build also passed strict workspace
Clippy and a frequency and mode round trip with the Hamlib dummy rig.

Local decoder check `75ae22beed931ec8e0b6cd752d6a5fc5149fb3a8` combined #70, #167,
#181, #235 and #236 with #105 at `44e5d4165c6164921e46866f84ca8f3b6973f2a9`
and #231 at `c2a8ef2ef8d2f8a955dfb2518fca6517ca8bb63e`. The installed JS8 decoder
and text helper passed all three opt-in reference checks. I interrupted
the text check ten times during startup. Each run exited with code 130,
reaped its subprocess and left no working files. The CLI also passed
`m1 check-jt9` and `m1 check-js8`.

The OpenHPSDR retune and port changes (#305 and #307) applied cleanly
together at `6c495d3128b89f05fb34e9c8daee633353ca65f8` in a local checkout.
All nine driver tests, formatting and strict core Clippy passed. A repeat
of the UDP matrix passed 60 more retunes, with five repetitions per protocol
and queue depth. Protocol 1 keeps its discovery port. Protocol 2 listens
on the base plus 11 for DDC0 samples.

The SmartSDR changes in #299 and #300 at `2498704e8b1fd128d701509e43ebce6e16975676`
and `7ba585151ff2297e093faccdc67757ecfdcb1fc0` applied cleanly together.
The local combined build at `c3417bdc57a2dbff8fba6d032900d4cdd3b92e68`
passed all 14 SmartSDR tests, 50 pairs of startup cancellation checks,
60 queued tuning checks, 80 CLI stop and error cases, 130 packet timing
cases and the same 7,500 packets of uninterrupted audio and IQ as the
standalone status change. The simulator supplied both control and data.

The TCI Stop and clock changes (#293 and #296) applied with
#301 at `74de524fb5bbcf5e46e692044c9dfc1e3e01a9ca`
and [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304) mode validation at `f2ea97814af7906f608d0807b2cc057c075924bb`.
The local combined build at `78ab9399305888da6d224cbff6f713d2d8ac3827`
passed 17 driver and slot tests, two CLI tests, formatting and strict
Clippy for core and CLI. The loopback peer observed all 100 CAT checks,
50 modulation cases, 60 clean stops and 40 expected failures. Keep the
mode validation before opening the socket and the receive check before
each write. State can still change between a reply and a command.

**Replay and speaker shutdown.** I combined #65, #73, #80, #98, #125,
#129, #151, #211, #240, #255 and #296 on the radio backend base. Keep
one copy of the replay sink helper, #125's device check and #129's
audio flag when building or reanchoring the IQ test slices. The first
runnable combination at `2942f0aaa2a282de9b51c52827f703b77332ea90`
reported an old playback error after a newer tuning request. The
speaker shutdown in #98 had already taken that request out of the queue.

Local revision `8b0d874bc7580f60be69af403078985277c70440` passed 20 desktop
audio tests, 73 core tests, the CLI listen and retune exercise and ten
more runs of each of the two end-of-input tests. Four optional desktop
cases stayed skipped. An actual failure still reaches the listener once
and the final decode still arrives.

**WSJT-X shutdown.** I tested #55, #69, #126, #127, #162, #174 and #238
together. At `9a84a30bc8c4acd7fe85e427460e16b70a9a1f61`, the final status
still listed clients after the worker exited. The listener
check from #69 prevented the final empty list from replacing the
previous one. At `4998feb9eca2ec0007f035035f7a84d834eaa40b`, once the sender
had drained, the final status had no active listener or clients and
still reported the send counts. All 93 core cases, three CLI cases
and the desktop case passed. Both combined builds passed formatting
and strict workspace Clippy across all targets.

**Station identification and reports.** At `1afc7192fc285a9cc8764441bd61ff56e44b8abd`
I combined #93, #158, #191 and #267. Use the parsed sender for DX columns
and spot reports, and pass the existing decode reference to `dx_suffix`
when reporting has borrowed the record. A free-text message must not
identify a station. The tests also checked spot age and stopping the CLI
when its terminal stops reading. There were 46 passing core tests, 24 CLI
unit tests, a CLI shutdown test, two desktop tests and one feed test.
Formatting and strict workspace Clippy passed. No live spots were sent.

**SoapySDR readback.** #87 passed all seven targeted core tests and three
CLI tests with SoapySDR enabled. With #245 added, local build
`0922e8126ccc1594be885f7fb36c14bb0eec3aa0` passed the three CLI tests,
formatting and strict CLI Clippy with that feature. Keep the file check
when looking for test plugins. Check the actual rate and center after
activating the stream, including on a retune. TDIGI
rejected a mismatched simulated stream before decoding any samples.

**Decoder replay.** I added #239, #246 and #257 to the seven helper
changes above. With #231, the reference input starts at 12:00:15 UTC.
The partial-message check at `cfb748bcfc8b7ff89efcaa8fec7b9241f826e1b9` still
expected 12:00:00. Use the input's first slot for #239's warning and
keep the escaped slice name on one line. The corrected combination
`f5861e7c8cdfab981bab07eff23fe5113b83e2d5` passed the warning and checksum
tests, 55 core tests, three additional JS8 IQ tests with the installed
helpers, and 90 UI tests. In ten further interruptions of the reference
text check, the CLI exited with 130, removed its temporary files and
reaped the helper. The slowest exit took 12 ms here.

**CW and reconnects.** With #248, #250, #258 and #262 together at
`7a15370d3d35efa9fc89e8b8b91d797bdebfe248`, 27 core tests and 90 UI tests
passed. Preserve the affected slice when reporting lost characters.
A reconnect must not join text across the missing part of a line.

**Band selection.** Local revision `ce414c55676587aa3239386119c3091926e93b60`
combined #108, #130, #139, #157, #186, #270, #302 and #310. In #186's
failed-retune fixture use the shared `OnceLock` from #108 for the pending
decoder path. The previous direct path no longer compiles. The updated
build passed 42 desktop tests, 53 core tests with audio and SoapySDR
enabled, and 91 UI tests. All three combinations passed formatting
and strict workspace Clippy for all targets.

**Station callsign.** On main, `tci-send` passed all 12 mismatched
messages to a dummy encoder. #265 at `b514eec2b78953942e2ea57eaa350daaa9082199`
rejected all 12 before encoder lookup and passed the 12 matching ones.
The helper recorded the normalized text and exited without creating
audio. The tests varied FT8 and FT4, sender and recipient, CQ modifiers,
letter case and portable suffixes. The separate bundled `jt9` test decoded
synthetic waveforms offline.

Before the UI fix the TCI and OpenHPSDR controls displayed a generic
failure for this rejection. Retain the specific feedback only for
the known mismatch, after refreshing the arm state. With #153 and
#154, keep their request ordering and release warning. A delayed
failure must never overwrite a newer Stop.

**SmartSDR slice changes.** Main sent mode, dial and DAX changes
even when a simulated peer reported `TRANSMITTING`. With the fixture
sending interlock events through FlexRadio’s documented
[radio subscription](https://github.com/flexradio/smartsdr-api-docs/wiki/TCPIP-sub#sub-radio),
three tests failed on `aa2c8c4f9878f1d8a20164629321fecd07d138bb`.
[#311](https://github.com/EdmundLimBoEn/tdigi/pull/311) at
`6a93114980b41d844edbcdad7800666ae549cb6f` skips matching fields and
checks the [interlock](https://github.com/flexradio/smartsdr-api-docs/wiki/TCPIP-xmit)
before each remaining change. A missing or busy state stops that write.
An operator can still key after the check, and earlier writes remain.

The standalone fix and its combination with #299 and #300 at
`ea2c97e42d1a3cf8918b95026bd4ec62925d02b5` each passed 270 CLI runs.
The simulator refused or interrupted 210 setup sequences, allowed
45 and needed no slice writes in 15. The combined build also passed
16 core tests, the CLI test and 40 Stop and cleanup cases. Keep the
Stop check on the control stream while waiting for interlock status.

**FT8 and FT4 messages.** #268 at `7197a4e2f83fffe646cf535ba2914e11595dabd9`
passed the three packaging waveform tests, including the seeded set
of 128 messages, with the locally built `jt9`. The separate Rust
loopback decoded both modes. All audio stayed in temporary files.

**KiwiSDR from receiver to display.** The combined build at
`ab815825a9e05e04b817de15b4ea297abcbadc0f` included #135, #152, #165,
#179, #183, #189, #196, #221, #232, #174, #175, #217, #250 and #262.
It passed 86 core, 31 desktop, three CLI and 19 JavaScript tests.
I then ran the separate opt-in Kiwi test with the debug desktop build
using embedded UI assets, Linux Xvfb, `jt9` and `ft8sim`. The simulated
peer completed its IQ handshake. The desktop showed one FT8 row
for `CQ K1ABC FN42` and recorded live reception at 14.074 MHz.

Preserve the configured IQ cuts when building the rows with the
negotiated primary rate. Pass both the attempt number and event
through the gap handler. Before forwarding the next attempt, finish
the old WSJT-X client and discard its pending spectrum. Keep the CW
overlap check on each event.

**Transmitter checks without RF.** The combination of #177, #263,
#265, #268 and #271 at `39943cd436c27db834f6ba5200b542077e445713` passed
68 core and 38 desktop tests. Keep the sender check before arming.
The invalid-message fixture must set up the requested target,
mode and settings before passing the request to the queue.

The separate combination at `257eb2c36d5bfee44cdf850cd8a529d19a89e75c`
paired #263, #265, #268 and #271 with #131, #138, #146, #180, #209,
#219, #220 and #222. It passed 84 core and 31 desktop tests.
Keep the original watchdog start time, check cancellation after
starting the timer and through the offset queries, and tie the
ready generation to the active request. Both builds passed 91 UI
tests, the two TCI CLI cases and the additional offline waveform
loopback. In each build all 12 mismatches stopped before encoder
lookup, and the 12 matching cases reached the local dummy encoder.

**Receiver form.** Switching from TCI to SmartSDR left the TCI
address, 96 kHz and 7.074 MHz in the form on the control revision
`db6859acff4e2da344549cf3867f84fdb6886225`. [#312](https://github.com/EdmundLimBoEn/tdigi/pull/312)
at `e92441853c39d02d1c5838835fa771bf21ee2537` keeps a separate
in-memory draft per driver, including partial settings.

The standalone fix and its combination with #150, #189, #261, #302
and #310 at `d1b0a01ad193d21411886b7c50694d118df3d451` each passed 648
mock submissions across TCI, SmartSDR and OpenHPSDR. The combined
revision passed 129 UI tests. Preserve the pending scan invalidation
when changing drivers, and restore the stored audio device before
loading receiver settings. When combining #189 and #302, pass the
backend’s `zeroOffsetOnly` flag in the USB audio fixture. Without
it the test incorrectly leaves the audio offset editable.

**Native USB audio controls.** With the IC-705 selected, the
desktop still offered stereo IQ. The failing UI test is at
`eeb472b3fb54d71c5ed7a428767babea29c4f85d`. Main’s form submitted 240
choices across 12 native presets, five channels and four rates
(12, 44.1, 48 and 96 kHz). The compiled Rust validator rejected 47.

[#313](https://github.com/EdmundLimBoEn/tdigi/pull/313) at
`cbf28cf7468bd3d2de319b5193b5d4ca1e1cfd8e` disables unsupported IQ
choices and keeps the KX3 IQ rate at 48 kHz. Leaving KX3 IQ restores
the previous editable rate. Native validation accepted all 193
remaining combinations. These are preset rules. Actual sound cards
can impose additional channel and rate limits.

I added this to the #312 receiver combination above. Keep the
input change handler from #150 alongside the channel and rate
handler. The combined revision `a0b109f23138a3bc1ec35a10de634a5a2aea58ab`
passed all 130 UI tests, the 193 native selections and another 648
driver changes.

I then loaded the real receiver form and its JavaScript in WebKitGTK
with a simulated desktop command handler. Main reproduced both
issues. Switching drivers retained only the intended fields with
#312, and #313 offered only the 193 supported choices. Together they
also restored the 44.1 kHz audio draft after leaving KX3 IQ mode.

**Digital confidence.** The desktop dropped the uncertainty mark
when it separated the message text from decoder metadata. The
test at `1f68e4ae5d9db564d0cac04e651d088e4c00121c` failed.
I loaded the desktop feed and stylesheet in WebKitGTK under Xvfb.
Main displayed all 24 low-confidence rows without a warning.
[#314](https://github.com/EdmundLimBoEn/tdigi/pull/314) at
`0855e8d2d5e6cceb5b2cf3981dfbdb68f675c041` marked all 24, left
24 normal rows unmarked and preserved all 48 messages. The cell
labels and tooltips kept the highlight and incomplete JS8 notice.

The same display checks and 94 UI tests passed with #93, #248,
#250, #258 and #276 at `a361fd44382f595ffc19d9fc44bd46c43fed6e8d`.
Keep the minimum CW confidence test from #248 and the missing
character test from #258. The marker for digital modes stays
outside the decoded text so copying and filtering still use the
original message.

**Band controls during reception.** With a saved 20 m preset, a TCI
dial change to 7.074 MHz left the desktop badge and selected button
on 20 m. With simulated TCI, rigctld and flrig updates in WebKitGTK
under Xvfb, main showed a stale selection in 30 of 39 cases. [#315](https://github.com/EdmundLimBoEn/tdigi/pull/315)
at `67f8056c27f1a9cafd94040370574d2a50f16064` passed all 39 cases across
ten bands, an out-of-band dial and Stop. A separate test kept an unchanged
7.225 MHz Region 2 working frequency on 40 m outside the default Region 3
preset range.

The desktop also offered a band change when the controller could only
reject it as busy. [#316](https://github.com/EdmundLimBoEn/tdigi/pull/316) at
`357e1cf433a22d8ba7c32c31ccd2f8cabf2a8e99` checks whether the running receiver
can retune before enabling the buttons or dispatching a queued click.
Three simulated fixed sources went from six unsupported commands to zero.
All 12 valid commands reached the simulated handler across tunable and
stopped receivers. File replay remained disabled.

I checked both changes with the #108, #130, #139, #157, #186, #270,
#302 and #310 combination. Applying the changes in reverse order at
`44bf4a45ebbc9d9b4ac7e09dd4a98b6b5c5c4e0e` produced the same tree.
At `10069d0e6f2b07fe86cddec3ac9d9b8491ef4c13` all 93 Node tests and both
WebKitGTK checks passed. The Rust code was unchanged from the earlier
radio band combination.

**Quiet FT4 and sideband labels.** #129 recovered two FT4 messages
at 1/48 level with `jt9`, but the offline path still reported USB for
a simulated LSB source. The same LSB input in a live session carried
the correct sideband. #295 fixes that distinction. Retain both the audio
input flag and the sideband when constructing slices and resetting the
sample clock.

At `14c65da2961e7c95cb0f153e1520c3120fbc1d90`, five focused tests passed.
The quiet mono runs decoded both messages with the expected timestamps,
audio frequencies and sideband in all three offline and all three live
cases. Full-level audio and IQ both decoded. Quiet IQ kept its original
gain and returned no messages. All six quiet audio cases used the same
two FT4 WAV fixtures with block sizes of 120, 1,024 or 4,093 samples.

**FT4 at an interrupted rtl_tcp read.** With unchanged receiver code
at `075fe1a9401160f74ed82280fd58ff032d4f4eb3`, a five-second socket timeout
lost 4,091 complete IQ pairs. The next read returned later data without
a gap. #130 at `cb3f2783a33a8e74e2756783297a7c2bce6ccd21` delivered every pair
once, withheld the trailing byte and kept the timeout on three more
reads, even with new samples waiting.

I sent synthetic IQ at 240 ksps through a loopback TCP socket and
decoded it with the installed `jt9`. At 1,800,000 samples, #130 alone
recovered `CQ K2ABC FN31` on a clean close. An extra unmatched byte
kept the filter from finishing the slot. With #80 and #130 together at
`7bc26ff7aebd9f3d8e9dcbcf694fb579be0f0425`, both endings delivered that message
at the correct UTC time and 1,500 Hz, then reported the original
disconnect or incomplete pair. At 1,799,999 samples neither ending
produced a decode. Five focused tests also passed.

**Capture, replay and the last slot.** The 11-change replay build at
`8b0d874bc7580f60be69af403078985277c70440` also passed five Listen retune cases
and 18 fractional-start FT4 replays with the installed `jt9`.

I then combined #57, #65, #73, #80, #86, #98, #125, #129, #130, #143,
#147, #151, #157, #180, #211, #240, #255, #282, #292, #294, #295 and
#296. This run used the earlier rigctld version of #292 at
`18be6503aa28455ca6effb8c778a92aadc6890c8`. At
`8b842bd9c01b217330af50112a986c395baaac0c`, 786 Rust and 91 Node tests passed
with both Clippy checks. The same 23 retune and replay cases passed,
as did the quiet audio, lower sideband, IQ gain and interrupted rtl_tcp
checks. An observed CAT change drained completed slots. Audio read
across the change stayed out of the old dial.

**Desktop controls, awards and feed.** At
`6b7ab5b1222c845deef22ffe4ad832e42a878202`, 136 Node tests passed with #93,
#108, #130, #139, #150, #157, #169, #186, #189, #248, #250, #258, #261,
#270, #276, #302, #310, #312, #313, #314, #315 and #316. In WebKitGTK
the 39 dial updates, seven receiver configurations and 193 available
input choices passed. All 48 feed rows were visible, with a marker,
tooltip and accessible description on each of the 24 low-confidence
rows. In `ipc.js` retain the location conflict message from #169 and
the band availability check from #316. Successful imports must use the
award refresh from #276.

**Receiver loss during simulated transmission.** I combined #317
and #306 with the 12 changes tested at
`257eb2c36d5bfee44cdf850cd8a529d19a89e75c`. The combined build at
`a215bcd667bb7e0be2824128faac61e180346353` passed 31 desktop, 84 core and
two TCI CLI tests. The separate offline waveform loopback passed.
I repeated the same watchdog delay trials on this combination at
`447711e0779bd7f0d9b3aa00e7b94906f2f9703e`, and on #317 paired
separately with #306 at `04881d7db1fa2e452556fbfeab700aabbd978e74`
and #209 at `514984417bee630e870bbd815ea2de39444c1908`. Each passed the
180 and 240 ms checks and rejected both 380 ms starts. These last
three hashes include the local delay hook. The PR does not.

**Desktop reception across 47 changes.** The local build at
`bd3e01f8ef9c3cffe971f9dddf21562a4dd7c051` used the current table revisions of
#57, #65, #73, #80, #86, #93, #98, #108, #125, #129, #130, #132, #139,
#143, #147, #150, #151, #157, #169, #180, #186, #189, #211, #240, #248,
#250, #255, #258, #261, #270, #276, #282, #292, #294, #295, #296, #302,
#306, #307, #308, #309, #310, #312, #313, #314, #315 and #316.
It includes the flrig changes in #292. The workspace passed 810 Rust
tests (19 ignored), 137 Node tests and both strict Clippy checks. With
SoapySDR and the custom protocol, all 47 desktop picker tests passed,
including Stop during initial and live decoder discovery. The separate
native SoapySDR test used the simulated receiver.

With the installed `jt9`, all five Listen retune checks, four interrupted
rtl_tcp streams and 18 fractional-start FT4 replays passed. At all six
sample rates an exact slot decoded and a slot one sample short did not.
Quiet audio decoded on both sidebands. The OpenHPSDR loopback checks
passed 140 times across both protocols.

The complete release smoke run on Linux used Xvfb, WebKitGTK, WSJT-X
and JS8. It found the desktop executable outside the checkout, switched
bands during reception, restored settings after restart and closed
with reception active. In 5.117 seconds it produced 41 spectrum frames,
delivered and drew 37, and counted four skipped deliveries. Separate
WebKit checks covered 39 live dial updates, 193 input choices and the
24 low-confidence messages in a feed of 48.

When combining these revisions, keep the primary capture watch when
multi-Kiwi reception starts. Preserve the cancellation check before
IC-7760 Dual Watch validation. During a band change, pass the cancellation
token to discovery and probe a selected `jt9` only for modes that use it.

**Listen during external tuning.** I applied [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318) at
`945805ed4e9256f652ec8cf238d8ea2033ecbdeb` to the 47-change desktop
revision above. Git applied the patch in either order without conflicts.
The local result at `f15585db5baa0f942e3aa8e3635ee63d13d9e73a`
passed 811 Rust tests (19 ignored), all 137 Node tests, the workspace build
and both strict Clippy runs. The desktop controller, virtual ALSA, TCI
recordings and five real FT4 decodes matched the standalone results.
On each revision the JavaScript Listen controls received 25 serialized
status updates from the desktop controller. They displayed the expected
frequency, mode, filter edges, beat frequency, volume and AGC setting
without sending another tuning request. All 37 monitor tests passed
three times, including the new regression and #98’s mute tests.

An earlier local combination at
`d422b3f1158bfe492d080f4c133743151b4ab78e` failed to compile because
#98’s mute test still called the two-argument `follow_dial` helper.
The published change keeps that interface and handles frequency-only
moves in the capture loop. It compares the radio sideband across the
read because TCI can change it before `poll_dial` reports the move.
USB CAT can change it inside `poll_dial`.

In the FT4 simulator, wait for the previous decode on the next read.
An earlier trial waited inside `poll_dial` and timed out because #294
polls again before handing the current block to the decoder. With a
nonblocking poll and a gap between dials, both builds decoded all five
messages with the expected frequencies and timestamps.

I ran `scripts/check-branches.sh` with the listed main revision and
#318 paired separately with #98 and #191. Both pairs compiled all
workspace targets with the custom protocol and SoapySDR enabled. #98
and #191 still conflict with one another in the session code.

Each PR starts on main. The combined tests above overlap and pin specific
revisions. The [current table](#current-checks) records the independent
checks. No PRs have been merged.

#### Combinations that applied cleanly but failed checks

- #119 at `75c93bb9` with #160 reported success on an interrupted
  export. The [33-change run](#33-more-changes-checked-together)
  exercised the published fix at `d8352bff`.
- #81 with #207 exposed missing CLI mode names and a removed matching
  method. #160 and #163 also changed the private entry point used in
  #207’s tests. The published #207 revision `1280352d` passed with each.
- #70 and #91 changed private fixtures used by #80. Published revision
  `e0cb3848` uses a real session with an independent capture clock.
  All eight RTTY and delivery tests passed together, including minimodem.
- #54 changes the test gate used by #98. Use `CaptureGate::new` and
  `GateEvent::Release` for the decoder gate. Keep the separate audio
  gate. See the [23-change run](#23-changes-checked-together) for the
  full workspace, desktop and SoapySDR results.
- #133 adds the session ID to the transmitter check. Pass
  `running.session_id` between the revision and mode in both #108
  picker test calls. With #177, the #154 arm tests need the full
  transmit context. Keep both the allowed and refused cases.

#### Integration details by area

- **IC-705 and IC-7760 (#52, #80, #83, #106, #137, #141, #142, #222).**
  Keep the shared CI-V bus,
  including idle broadcast and collision handling. Put the deadline-aware
  read on that bus and pass one deadline through mode and frequency
  queries. Keep the USB check on both IC-7760 receivers and the new
  source address checks in the CI-V parser. A failed CI-V check, a
  changed mode or dial, and a lost clock must all invalidate pending
  audio before #80 can submit a final slot. Validate endpoint addresses
  before serial open. Validate mode, power and meter payloads within
  the transaction. Before IC-7760 keying, require the expected Main dial
  and zero effective ΔTX offset as in #222. Recheck cancellation after
  the reads. Keep the fallback and Drop OFF commands specific to
  the IC-7760 and consume their replies before starting a new exchange.
  With the follow-up to #52, check the endpoint before reading queued
  bytes and the transmit permit after reading them. In #137’s simulator
  tests, inject a malformed answer only once the request arrives. Bytes
  that precede the request are now correctly treated as idle traffic.
- **Input startup (#52, #57, #64, #86, #143, #144, #147).** Reserve the same
  input during inspection and capture. Check the dial again after a
  cancelled opener releases the device. The picker’s time limit still
  applies while an earlier native call is outstanding. Keep the caller’s
  cancellation distinct from an input or radio failure. When adding #52’s
  idle drain to #147, check Stop both between requests and immediately
  after draining idle bytes, before the write. Use this for Dual Watch,
  mode and frequency on each receiver. Leave the PTT OFF path available.
  Share #144’s Stop token and deadline with #147’s reservations for both
  serial and audio. Check them again before entering each driver and
  before #52 sends a query after draining input.
  With #137, use the checked read helper in the malformed-frame tests too.
  When combining #64 and #147, reserve the PCM and card during startup
  for both named and positional ALSA hints with omitted or ambiguous
  device numbers. The default can be 1 even when 0 is also listed, and
  ALSA can read `010` as octal. Explicit devices 0 and 1 can still start
  independently. Keep an exact listed ID. Only resolve a missing
  positional alias with an explicit plain decimal device number and
  check all matching hints for the requested direction.
- **WSJT-X (#55, #69, #89, #126, #127).** #55 moves the broadcaster and its tests
  into core. Keep #69’s queued messages separate from the wake-up channel.
  A station edit must stay on its own side of Begin, End or a receiver
  disconnect. Reverting a queued draft should free that queue slot.
  On CLI exit, drain the queue before sending Close for each ID. After
  the worker finishes, clear the outbox configuration, enabled flag,
  target and clients together. Keep the counters and last error. Disabling
  reporting during a session still discards queued data for that listener.
  Check #89’s initial Heartbeat before the first Status on each receiver.
  A failed first send must keep that ID unannounced. On a successful
  band change (#115), let the old workers finish before replacing the
  active identities. Check both contact packet types after reversing
  the receiver order (#114). On a local Status failure (#126), clear
  only the affected receiver’s Status. Keep a successful Heartbeat on
  record and wait for a valid Status before the next Decode. When sharing
  starts during reception (#127), use current receiver states in session
  order to announce even the quiet receivers. For #174, deliver the
  last queued decodes before retiring a disconnected receiver. Keep the
  original multicast TTL from #162 on its Close. A reconnect must not
  renumber the other active IDs. Check #175 with a delayed spectrum
  after a rate change and preserve #63’s worker cancellation path.
- **Audio (#68, #73, #98, #125, #214).** Retain the replay drain and bounded driver
  shutdown. Remove the obsolete `stream_thread` field from the extracted
  replay test helper. Apply #98’s final Off or mute while the decoder
  or speaker is finishing. Propagate the first failure from tail playback
  or device close. Check stalled output and cancellation together.
  On a cancelled tail, check the device after closing it on the first
  and repeated finish calls. The monitor can still suppress that failure
  once the user has stopped listening. With #98 and #125 together, require
  `seen.is_none_or(|revision| revision <= state.revision)` as well as
  `!audio_control.has_newer_listen(state.revision)` before reporting
  a failure at EOF. The first covers consumed requests and the second
  covers queued requests. When #125 and #214 meet, keep
  the original device error across RF gaps, preserve the first failure
  at EOF and clear it on a new Listen request. A rejected band change
  has a separate event and should leave the current device state alone.
- **JS8 (#67, #70, #105, #151, #155).** Keep record validation and cancellable
  qualification. Pass the helper name to the resolver so an unavailable
  JS8 helper still identifies the right executable and environment
  variable. Validate character boundaries before reading individual
  fields. Check the fixed-width columns in both decoders and preserve
  the UTC range check before formatting. With #173, preserve the queue
  signal for gaps when adding #129’s mono slot handling. Drain earlier
  slots before reporting an incomplete message, even if no later slot
  arrives. Check #176 on Unix with both helper pipes held open.
- **Decoder discovery (#108, #112).** Pass cancellation into the first
  decoder search and the selected executable’s launch check. Tap Stop
  while each one is blocked and check that the session goes idle without
  retuning. Enabling monitored RTTY, PSK31 or Olivia also needs a live
  text delivery path such as #32 or #44. Main currently treats live
  text in this path as unreachable.
- **Band selection (#70, #78, #81, #165, #167).** Carry the cancellation token through
  profile loading and band resolution. Preserve the saved Kiwi focus until
  the new dials are known. Check a hidden FT4 receiver moving from 20 m
  to 160 m, where an old FT8 companion must not take over as the focus.
  Pass the receiver’s low and high cuts to the planner for that focus.
  When JS8Call is disabled for one invocation, preserve its tuning role,
  skip its helper checks and remove it from the active slices. Check the
  second receiver as well as the first. In a combined copy, 14 of 23
  overrides failed when the first active companion replaced a hidden
  JS8 focus. Keeping the original dial through #179’s rate negotiation
  passed all 41 checks. On 80 m, the secondary started at 3,576,500 Hz
  with FT8 alone. At 20,250 samples/s it moved to 3,574,000 Hz and
  added FT4. With #207, skip helper discovery
  for the family switch only. Apply individual profile exclusions again
  after #179 updates the receiver plan at the negotiated rate.
  #189 moves the primary status handler. Keep that change and the
  `connection_source()` call from #208 so the identity checked during
  Apply also reaches each new connection.
- **CLI receive options (#55, #64, #70, #81, #85, #93, #99, #160, #163, #167).** Keep
  list and probe commands exclusive. Reject a direct mode with a band
  preset. Pass the same cancellation token through profile loading,
  band changes, normalization and runtime resolution. A saved explicit
  Kiwi plan can first check JS8 during a band change. Preserve the
  cancellation error while redacting profile details in preview errors.
  For #99 with #191, check that at least one reportable FT8 or FT4
  slice remains after mode exclusions, even during preview. Print the
  plan before opening a source or UDP sender. Keep #93’s DX lookup on
  both output paths and keep DX columns off the wire. Pass the country
  table selected by #187 to any first-heard or local award filters.
  An explicit ADIF country code still wins for a logged contact.
  Keep #93’s parsed sender when a country lookup fails. A maritime
  mobile call can be available without a matching DXCC entity. With
  #249, count all eligible receptions in first-heard history before
  applying the display filters. Keep #55’s WSJT-X forwarding ahead
  of those filters. Only records written successfully are eligible
  for #191’s opt-in public reporting.
  Use one session event handler for WSJT-X and terminal delivery. Send
  diagnostics once, preserve failed slot counts and write slice updates
  through the interruptible stderr path. A slow terminal must not delay
  Ctrl-C or hide the original decoder failure. Route #171’s final
  spectrum lines through the same writer. A second stderr lock can
  block behind the first abandoned write.
  #242 reports the settings returned by the receiver. Emit the rate
  after #179 has checked it against the plan. #243 adds fields to
  individual decodes. Compute the signal frequency from each decode’s
  own dial, including after a reconnect. Keep the slice fields when DX
  lookup is disabled. In the replay tests, keep both #196’s privacy
  check and #243’s two dials. With #246, use the session depth in
  #99’s preview and after the live rate is negotiated. Apply #247’s
  award lookup to the same sender used by the DX columns, using the
  signal frequency to choose the ADIF band.
- **Local files (#58, #65, #101).** Validate the open file, then run
  #65's length and UTC checks on that descriptor. Keep both the award
  timestamp tests and the pipe checks in the awards module.
- **Input boundaries (#59, #65, #79, #80, #101, #128, #129, #130).**
  Keep #59's connection and I/O deadlines with #130's count of bytes
  received. Deliver intact pairs once before a terminal error. On file
  replay, validate the open descriptor and keep both the first invalid
  sample index and the UTC range check. Finish captured time before
  returning the error so a complete slot survives the USB filter delay.
  Keep #129's headroom check on mono input only. Check the same recording
  again one sample short to exclude a false final decode.
- **Live PSK Reporter (#44, #80, #158, #173, #191, #217).** Notify reporting of a
  gap or disconnect on the capture thread before draining the USB
  filter. Keep the old RF epoch on the last slot. Queue that local
  result before the normal gap event and JS8 fragment flush. Preserve
  #44’s handling of live text and queue errors. With #217, retain the
  latest slice and VFO state before each queued digital batch. Nine
  tests passed in a combined copy of #44 and #217. Recheck the age of
  reports at export and confirm that blocked output, failed writes
  and Ctrl-C cannot keep an old session eligible. When combining CLI
  filters, keep local WSJT-X delivery ahead of the display filter. Admit
  spots to the public reporter only after a successful terminal write.
  Explain the difference in the CLI guide. Keep #63’s session-wide
  cancellation and recheck receiver panic with the output blocked.
  Cancellation alone can release the workers while leaving the
  reporter active. On a gap, disarm the observer for the duration
  of the call so a failure cannot re-enter the same callback.
- **ADIF and QRZ (#84, #88, #136, #164, #169, #170, #188, #192, #193, #195).** Validate the
  complete import before publishing changes to the award store. Keep
  the credential and store locks through the active QRZ save. Check the
  timestamp destination before changing confirmations and reload the
  displayed time after notifying the desktop. Keep the typed location
  conflict on both import paths. Test a portable call and an Olivia
  profile against both the index and a direct scan. Reject duplicate
  decoded source names before rewriting an award file. The #188 and
  #193 conflict is two tests at one location. Retain both the STATUS
  error test and the misplaced header test. Include #195’s QRZ status
  in #193’s contact field list. Preserve the service’s confirmed-ID list
  when processing live QRZ results.
- **Stop during transmit setup (#56, #131, #133).** Capture the desktop
  request number before asking for consent and pass it through both
  transports as the same decimal string. Check it before waiting for
  settings and again inside the session lock. Keep the core cancellation
  check before starting a pending request.
  Apply #56's loopback wait to the tests in the common controller file.
  Recheck stale Arm and Send together with a fresh Arm after Stop.
- **Transmit timing (#52, #56, #131, #138, #180, #209).** Keep the original
  watchdog deadline. Use the remaining start allowance when requesting
  PTT. After checking the dial or draining CI-V input, check the permit
  and the deadline again before keying. Test a delayed timer reply on
  both RTS and DTR. Keep independent time for the OFF request and
  audio shutdown, even when the start deadline has passed.
- **Transmit results (#138, #140, #145, #146).** Compare the time of confirmed
  PTT release to the watchdog deadline, then check for late audio errors
  when the stream closes. Show a release warning while either output
  remains uncertain. Keep the worker’s result separate so automatic
  cleanup can restore the failure. Explicit Stop and receiver loss
  should still produce Stopped after release. At the first audio frame,
  use #146’s atomic playback decision. An unused closed stream can
  stop cleanly. Even a zero-valued waveform frame requires drainage.
- **Stop messages (#133, #145, #153, #154, #194).** Keep the request order,
  release state and affected output in the same status observation.
  An old Arm result must leave a newer warning alone. Check the main
  window and Settings after a failed retry, a failed refresh and a
  successful Stop. Do not hold a cleanup lock while waiting for a job.
  Preserve the receiver session captured by Stop through a failed
  output shutdown. Stop that receiver even if a release warning remains.
  With #145 and #153, keep both serialized `releaseUnconfirmed` assertions
  in the failed-release test. In a source-only trial the three-file diff
  placed one check in the panic test, even though Git’s branch comparison
  reported no conflict.
- **Decoder probes (#72, #105, #108, #112).** Use #108’s current
  executable for an active jt9 receiver. Keep #112’s cancellable
  probe in capture before tuning, alongside #72’s USB passband
  validation. A missing JS8 helper should still identify that helper.
- **Listen export (#64, #119, #156).** Keep optional audio-input discovery
  and the runtime tempfile dependency in the CLI manifest. Dispatch
  listen-wav before #70 installs the receiver signal handler. #160 and
  #70 treat receiver cancellation as a successful Stop. An interrupted
  export must fail with no file. Check that Ctrl-C on normal
  reception still stops cleanly. Passband limits include the filter
  transitions. The desktop can fit its defaults to the capture. A CLI
  request for an exact offset must either use that offset or fail.

#### File conflicts in the published branches

Checked 25,425 pairs across the 226 code PRs through #279 on 27 December.
Git reported 713 conflicting pairs. Only documentation conflicted in 41.
The table lists each pair against every affected file. Changes in disjoint
paths were skipped. A clean text result still needs a build and a behavior
check. This used temporary Git objects and left all branches unchanged.

<details>
<summary>Show affected files and PR pairs</summary>

| File | Conflicting PRs |
| --- | --- |
| `Cargo.lock` | #64 + #256, #202 + #256 |
| `crates/tdigi-app/src/audio.rs` | #68 + #73, #68 + #98, #68 + #125, #73 + #98, #73 + #125, #73 + #202 |
| `crates/tdigi-app/src/awards.rs` | #84 + #169, #84 + #200, #84 + #276, #104 + #247, #187 + #200, #187 + #276, #200 + #276 |
| `crates/tdigi-app/src/controller.rs` | #66 + #186, #78 + #165, #93 + #200, #93 + #206, #97 + #186, #108 + #112, #108 + #186, #133 + #177, #133 + #180, #174 + #189, #177 + #180, #180 + #189, #189 + #208 |
| `crates/tdigi-app/src/controller/picker_tests.rs` | #71 + #127, #165 + #189 |
| `crates/tdigi-app/src/main.rs` | #133 + #177, #154 + #194 |
| `crates/tdigi-app/src/qrz.rs` | #188 + #193, #193 + #234, #223 + #234 |
| `crates/tdigi-app/src/qrz_state.rs` | #84 + #169, #84 + #170, #88 + #170, #169 + #170 |
| `crates/tdigi-app/src/transmit_audio.rs` | #140 + #146 |
| `crates/tdigi-app/src/transmit_session.rs` | #133 + #153, #133 + #177, #145 + #154, #145 + #177, #153 + #154, #153 + #177, #154 + #194, #177 + #180, #177 + #265 |
| `crates/tdigi-app/src/wsjtx_udp.rs` | #69 + #89, #69 + #126, #69 + #162, #69 + #174, #89 + #126, #89 + #162, #89 + #174, #115 + #174, #126 + #162, #162 + #174 |
| `crates/tdigi-app/src/wsjtx_udp/tests.rs` | #89 + #174 |
| `crates/tdigi-app/tests/highlights.test.mjs` | #109 + #206, #109 + #276 |
| `crates/tdigi-app/tests/qrz.test.mjs` | #88 + #169 |
| `crates/tdigi-app/tests/transmit.test.mjs` | #133 + #153, #133 + #154, #153 + #154 |
| `crates/tdigi-app/ui/highlights.js` | #109 + #276 |
| `crates/tdigi-app/ui/ipc.js` | #107 + #276, #133 + #153, #169 + #234, #169 + #276, #234 + #276 |
| `crates/tdigi-app/ui/qrz.js` | #88 + #170, #169 + #170, #169 + #223, #170 + #223 |
| `crates/tdigi-app/ui/settings.js` | #150 + #189 |
| `crates/tdigi-app/ui/transmit.js` | #133 + #153, #133 + #154, #153 + #154 |
| `crates/tdigi-cli/Cargo.toml` | #64 + #119, #64 + #202, #64 + #252, #64 + #256, #119 + #202, #119 + #254, #119 + #256, #202 + #252, #202 + #256, #252 + #254, #252 + #256 |
| `crates/tdigi-cli/src/main.rs` | #55 + #93, #55 + #99, #55 + #119, #55 + #160, #55 + #163, #55 + #167, #55 + #168, #55 + #171, #55 + #179, #55 + #187, #55 + #191, #55 + #204, #55 + #207, #55 + #212, #55 + #233, #55 + #235, #55 + #236, #55 + #239, #55 + #242, #55 + #243, #55 + #244, #55 + #247, #55 + #249, #55 + #251, #55 + #252, #55 + #253, #55 + #254, #55 + #256, #55 + #272, #64 + #160, #64 + #163, #64 + #191, #64 + #202, #64 + #242, #70 + #81, #70 + #99, #70 + #119, #70 + #160, #70 + #167, #70 + #171, #70 + #179, #70 + #187, #70 + #191, #70 + #204, #70 + #212, #70 + #227, #70 + #242, #70 + #243, #70 + #247, #70 + #251, #70 + #252, #70 + #253, #70 + #254, #70 + #256, #81 + #93, #81 + #99, #81 + #119, #81 + #163, #81 + #167, #81 + #171, #81 + #179, #81 + #191, #81 + #204, #81 + #233, #81 + #247, #81 + #251, #81 + #252, #81 + #253, #81 + #254, #81 + #256, #81 + #272, #85 + #167, #85 + #207, #85 + #253, #93 + #160, #93 + #163, #93 + #168, #93 + #179, #93 + #187, #93 + #191, #93 + #204, #93 + #212, #93 + #243, #93 + #247, #93 + #251, #93 + #254, #93 + #256, #99 + #119, #99 + #163, #99 + #167, #99 + #168, #99 + #171, #99 + #187, #99 + #191, #99 + #204, #99 + #212, #99 + #227, #99 + #233, #99 + #235, #99 + #236, #99 + #242, #99 + #243, #99 + #244, #99 + #247, #99 + #249, #99 + #251, #99 + #252, #99 + #253, #99 + #254, #99 + #256, #99 + #272, #119 + #163, #119 + #167, #119 + #168, #119 + #171, #119 + #179, #119 + #187, #119 + #191, #119 + #204, #119 + #207, #119 + #212, #119 + #227, #119 + #233, #119 + #235, #119 + #236, #119 + #242, #119 + #243, #119 + #244, #119 + #246, #119 + #247, #119 + #249, #119 + #251, #119 + #252, #119 + #253, #119 + #254, #119 + #256, #119 + #272, #160 + #163, #160 + #167, #160 + #168, #160 + #171, #160 + #179, #160 + #187, #160 + #191, #160 + #196, #160 + #202, #160 + #204, #160 + #212, #160 + #233, #160 + #235, #160 + #236, #160 + #242, #160 + #243, #160 + #244, #160 + #247, #160 + #249, #160 + #251, #160 + #252, #160 + #253, #160 + #254, #160 + #256, #163 + #167, #163 + #168, #163 + #171, #163 + #179, #163 + #187, #163 + #191, #163 + #196, #163 + #202, #163 + #204, #163 + #212, #163 + #233, #163 + #235, #163 + #236, #163 + #239, #163 + #242, #163 + #243, #163 + #244, #163 + #247, #163 + #249, #163 + #251, #163 + #252, #163 + #253, #163 + #254, #163 + #256, #163 + #272, #167 + #168, #167 + #171, #167 + #179, #167 + #187, #167 + #191, #167 + #204, #167 + #207, #167 + #212, #167 + #227, #167 + #233, #167 + #235, #167 + #236, #167 + #242, #167 + #243, #167 + #244, #167 + #246, #167 + #247, #167 + #249, #167 + #251, #167 + #252, #167 + #253, #167 + #254, #167 + #256, #167 + #272, #168 + #171, #168 + #179, #168 + #187, #168 + #191, #168 + #204, #168 + #212, #168 + #233, #168 + #242, #168 + #243, #168 + #244, #168 + #247, #168 + #249, #168 + #251, #168 + #252, #168 + #253, #168 + #254, #168 + #256, #168 + #272, #171 + #179, #171 + #187, #171 + #191, #171 + #204, #171 + #212, #171 + #233, #171 + #235, #171 + #236, #171 + #242, #171 + #243, #171 + #244, #171 + #247, #171 + #249, #171 + #251, #171 + #252, #171 + #254, #171 + #256, #171 + #272, #179 + #191, #179 + #204, #179 + #207, #179 + #233, #179 + #235, #179 + #236, #179 + #242, #179 + #251, #179 + #252, #179 + #254, #179 + #256, #187 + #191, #187 + #204, #187 + #212, #187 + #227, #187 + #233, #187 + #235, #187 + #236, #187 + #242, #187 + #243, #187 + #244, #187 + #247, #187 + #249, #187 + #251, #187 + #252, #187 + #254, #187 + #256, #187 + #272, #191 + #202, #191 + #204, #191 + #212, #191 + #227, #191 + #233, #191 + #235, #191 + #236, #191 + #242, #191 + #243, #191 + #244, #191 + #247, #191 + #251, #191 + #252, #191 + #253, #191 + #254, #191 + #256, #196 + #242, #196 + #256, #202 + #242, #204 + #207, #204 + #212, #204 + #227, #204 + #233, #204 + #235, #204 + #236, #204 + #242, #204 + #243, #204 + #244, #204 + #246, #204 + #247, #204 + #249, #204 + #251, #204 + #252, #204 + #253, #204 + #254, #204 + #256, #204 + #272, #207 + #252, #207 + #253, #207 + #254, #207 + #256, #212 + #233, #212 + #235, #212 + #236, #212 + #239, #212 + #242, #212 + #243, #212 + #244, #212 + #247, #212 + #249, #212 + #251, #212 + #252, #212 + #253, #212 + #254, #212 + #256, #212 + #272, #227 + #246, #227 + #247, #227 + #251, #227 + #252, #227 + #253, #227 + #254, #233 + #235, #233 + #236, #233 + #242, #233 + #243, #233 + #247, #233 + #249, #233 + #251, #233 + #252, #233 + #253, #233 + #254, #233 + #256, #233 + #272, #235 + #236, #235 + #242, #235 + #243, #235 + #247, #235 + #249, #235 + #251, #235 + #252, #235 + #254, #235 + #256, #236 + #242, #236 + #243, #236 + #247, #236 + #249, #236 + #251, #236 + #252, #236 + #254, #236 + #256, #239 + #243, #239 + #247, #239 + #251, #239 + #254, #239 + #256, #242 + #243, #242 + #244, #242 + #247, #242 + #249, #242 + #251, #242 + #252, #242 + #253, #242 + #254, #242 + #256, #242 + #272, #243 + #244, #243 + #247, #243 + #249, #243 + #251, #243 + #252, #243 + #253, #243 + #254, #243 + #256, #243 + #272, #244 + #247, #244 + #249, #244 + #251, #244 + #252, #244 + #254, #244 + #256, #244 + #272, #246 + #252, #246 + #254, #247 + #249, #247 + #251, #247 + #252, #247 + #254, #247 + #256, #247 + #272, #249 + #251, #249 + #252, #249 + #254, #249 + #256, #249 + #272, #251 + #252, #251 + #253, #251 + #254, #251 + #256, #251 + #272, #252 + #253, #252 + #254, #252 + #256, #252 + #272, #253 + #254, #253 + #256, #254 + #256, #254 + #272, #256 + #272 |
| `crates/tdigi-cli/tests/replay.rs` | #55 + #251, #163 + #212, #163 + #239, #163 + #249, #163 + #251, #181 + #212, #181 + #239, #181 + #251, #196 + #243, #212 + #231, #212 + #239, #212 + #251, #227 + #249, #231 + #251, #239 + #251 |
| `crates/tdigi-cli/tests/soapy/harness.rs` | #244 + #245 |
| `crates/tdigi-core/src/adif.rs` | #164 + #278, #193 + #234, #193 + #247, #234 + #273, #234 + #278 |
| `crates/tdigi-core/src/awards.rs` | #58 + #101, #58 + #164, #58 + #169, #58 + #234, #58 + #269, #58 + #272, #101 + #164, #136 + #164, #136 + #169, #136 + #269, #164 + #269, #164 + #272, #169 + #234, #169 + #272, #192 + #247, #206 + #260, #234 + #272, #247 + #272, #269 + #272 |
| `crates/tdigi-core/src/civ.rs` | #52 + #137, #52 + #142, #52 + #147, #137 + #147, #142 + #147 |
| `crates/tdigi-core/src/config.rs` | #65 + #72, #70 + #167, #70 + #179, #70 + #253, #167 + #179, #167 + #253 |
| `crates/tdigi-core/src/decoder.rs` | #105 + #112, #105 + #155, #112 + #235 |
| `crates/tdigi-core/src/dxcc.rs` | #184 + #259 |
| `crates/tdigi-core/src/js8.rs` | #67 + #70, #67 + #105, #70 + #105, #70 + #181, #70 + #236, #95 + #231, #105 + #155, #105 + #181, #155 + #181, #181 + #231, #181 + #236, #181 + #239 |
| `crates/tdigi-core/src/listen/audio.rs` | #73 + #98 |
| `crates/tdigi-core/src/radio/audio_input.rs` | #57 + #86, #57 + #143, #57 + #147, #57 + #180, #64 + #147, #86 + #143, #86 + #147, #86 + #180, #143 + #147, #143 + #180, #147 + #180 |
| `crates/tdigi-core/src/radio/ic7760.rs` | #52 + #83, #52 + #137, #52 + #141, #52 + #142, #52 + #147, #52 + #180, #52 + #209, #52 + #222, #80 + #83, #83 + #137, #83 + #141, #83 + #147, #83 + #222, #137 + #141, #137 + #222, #141 + #142, #141 + #222, #142 + #222 |
| `crates/tdigi-core/src/radio/registry.rs` | #147 + #270 |
| `crates/tdigi-core/src/radio/rigctld.rs` | #53 + #225, #90 + #225 |
| `crates/tdigi-core/src/session.rs` | #54 + #180, #70 + #129, #70 + #157, #72 + #112, #72 + #129, #72 + #255, #80 + #98, #80 + #129, #80 + #180, #80 + #181, #80 + #191, #98 + #191, #108 + #112, #108 + #240, #112 + #240, #129 + #157, #129 + #173, #129 + #181, #129 + #203, #129 + #255, #173 + #180, #173 + #191, #173 + #217, #180 + #191, #191 + #217, #203 + #255 |
| `crates/tdigi-core/src/session/monitor.rs` | #73 + #125, #98 + #125, #125 + #214 |
| `crates/tdigi-core/src/session/monitor_tests.rs` | #63 + #211, #98 + #240, #112 + #125 |
| `crates/tdigi-core/src/settings.rs` | #70 + #78, #70 + #167, #70 + #179, #70 + #191, #70 + #204, #70 + #221, #70 + #253, #78 + #165, #78 + #167, #78 + #179, #78 + #204, #78 + #221, #78 + #253, #100 + #190, #149 + #221, #165 + #167, #167 + #179, #167 + #190, #167 + #191, #167 + #204, #167 + #221, #167 + #253, #179 + #190, #179 + #191, #179 + #204, #179 + #207, #179 + #221, #179 + #253, #190 + #191, #190 + #204, #190 + #253, #190 + #264, #191 + #204, #191 + #253, #204 + #253, #221 + #253 |
| `crates/tdigi-core/src/slot.rs` | #65 + #129 |
| `crates/tdigi-core/src/source.rs` | #59 + #65, #59 + #130, #65 + #119, #65 + #128, #65 + #252 |
| `crates/tdigi-core/src/source/kiwi.rs` | #59 + #80, #74 + #196, #80 + #224, #178 + #183, #183 + #224, #224 + #232 |
| `crates/tdigi-core/src/source/multi_kiwi.rs` | #63 + #174, #70 + #180, #70 + #217, #74 + #80, #77 + #179, #77 + #180, #77 + #217, #121 + #262, #148 + #179, #148 + #262, #152 + #179, #174 + #217, #174 + #262, #175 + #217, #179 + #180, #180 + #217, #217 + #262 |
| `crates/tdigi-core/src/source/multi_kiwi/tests.rs` | #63 + #175, #74 + #80, #74 + #217, #77 + #80, #77 + #174, #77 + #180, #148 + #262, #174 + #180 |
| `crates/tdigi-core/src/transmit.rs` | #101 + #271, #263 + #268, #263 + #271 |
| `crates/tdigi-core/src/transmit/controller.rs` | #56 + #131, #56 + #209, #131 + #138, #131 + #180, #131 + #209, #138 + #209, #180 + #209 |
| `crates/tdigi-core/src/transmit/rigctld.rs` | #92 + #180, #92 + #219, #92 + #220, #180 + #220 |
| `crates/tdigi-core/src/wsjt_udp/broadcast.rs` | #55 + #69, #55 + #115, #55 + #174 |
| `crates/tdigi-core/src/wsjt_udp/encode.rs` | #123 + #198 |
| `docs/M1.md` | #55 + #187, #55 + #191, #55 + #251, #55 + #256, #64 + #168, #64 + #171, #64 + #191, #64 + #236, #64 + #243, #64 + #252, #79 + #254, #85 + #168, #85 + #212, #85 + #227, #85 + #247, #99 + #233, #99 + #235, #99 + #244, #113 + #163, #113 + #202, #113 + #272, #119 + #204, #119 + #233, #119 + #242, #163 + #202, #163 + #272, #167 + #249, #167 + #256, #167 + #279, #168 + #171, #168 + #227, #168 + #236, #168 + #243, #168 + #252, #171 + #236, #171 + #243, #171 + #252, #187 + #191, #187 + #251, #187 + #256, #191 + #251, #191 + #256, #202 + #272, #204 + #242, #207 + #253, #212 + #247, #233 + #235, #233 + #244, #235 + #244, #236 + #243, #236 + #252, #243 + #252, #249 + #256, #249 + #279, #251 + #256, #256 + #279 |
| `docs/NEW-STRINGS.md` | #64 + #191, #68 + #125, #68 + #132, #74 + #196, #83 + #137, #85 + #168, #85 + #187, #85 + #251, #85 + #253, #99 + #252, #105 + #151, #105 + #155, #105 + #236, #119 + #233, #125 + #132, #125 + #202, #144 + #150, #151 + #155, #163 + #171, #163 + #212, #163 + #272, #168 + #187, #168 + #251, #168 + #253, #171 + #212, #171 + #272, #179 + #196, #183 + #196, #187 + #243, #187 + #247, #187 + #249, #187 + #251, #187 + #253, #187 + #254, #187 + #256, #212 + #272, #218 + #226, #218 + #235, #226 + #235, #229 + #236, #243 + #247, #243 + #254, #243 + #256, #247 + #254, #247 + #256, #251 + #253, #254 + #256 |
| `docs/RIGCTLD.md` | #53 + #225, #92 + #220 |
| `docs/SETTINGS.md` | #69 + #89, #69 + #126, #89 + #126, #100 + #139, #149 + #201 |
| `docs/TX-TEST-PLAN.md` | #180 + #268 |
| `docs/WEBSDR.md` | #74 + #152, #165 + #179 |

</details>

I also checked each branch against the 19 other PRs open at that point. The table
below separates new file conflicts from changes to conflict blocks
that already exist against main at `7a47238`.

| Other PR | File | Conflict against main | Affected Astra PRs |
| --- | --- | --- | --- |
| #32 | `crates/tdigi-core/src/session.rs` | New | #258 |
| #43 | `crates/tdigi-app/src/awards.rs` | New | #247, #276 |
| #44 | `crates/tdigi-core/src/session.rs` | New | #217, #258 |
| #45 | `crates/tdigi-app/src/discovery.rs` | New | #112 |
| #210 | `crates/tdigi-core/src/settings.rs` | New | #190 |
| #210 | `docs/SETTINGS.md` | New | #139 |
| #277 | `README.md` | New | #201 |
| #277 | `crates/tdigi-app/src/controller.rs` | New | #177, #206 |
| #277 | `crates/tdigi-app/src/controller/picker_tests.rs` | New | #165, #189 |
| #277 | `crates/tdigi-app/src/transmit_audio.rs` | New | #202 |
| #277 | `crates/tdigi-app/ui/settings.js` | New | #150, #189 |
| #277 | `crates/tdigi-cli/src/main.rs` | New | #55, #64, #70, #81, #93, #99, #119, #160, #163, #167, #168, #171, #187, #191, #202, #204, #212, #227, #233, #235, #236, #239, #242, #243, #244, #247, #249, #251, #252, #253, #254, #256, #272 |
| #277 | `crates/tdigi-core/src/decoder.rs` | New | #151 |
| #277 | `crates/tdigi-core/src/radio/audio_input.rs` | New | #57, #86, #143, #147 |
| #277 | `crates/tdigi-core/src/session.rs` | New | #70, #72, #129, #157, #180, #191, #217, #258 |
| #277 | `crates/tdigi-core/src/slice.rs` | New | #255 |
| #277 | `crates/tdigi-core/src/source.rs` | New | #180 |
| #277 | `docs/M1.md` | New | #55, #64, #191 |
| #277 | `docs/NEW-STRINGS.md` | New | #187, #243, #247, #254, #256 |
| #26 | `crates/tdigi-app/src/controller.rs` | Already present | #133, #177, #180 |
| #26 | `crates/tdigi-app/ui/ipc.js` | Already present | #276 |
| #26 | `docs/NEW-STRINGS.md` | Already present | #57, #74, #83, #85, #88, #137, #144, #150, #160, #163, #164, #165, #168, #169, #171, #183, #187, #196, #207, #208, #212, #225, #239, #242, #243, #246, #247, #249, #251, #253, #254, #256, #270, #272 |
| #29 | `crates/tdigi-app/src/controller.rs` | Already present | #133, #177, #180 |
| #29 | `crates/tdigi-app/ui/ipc.js` | Already present | #276 |
| #29 | `crates/tdigi-core/src/radio/audio_input.rs` | Already present | #57, #86, #143, #147, #180 |
| #29 | `crates/tdigi-core/src/source/kiwi.rs` | Already present | #59 |
| #29 | `docs/NEW-STRINGS.md` | Already present | #52, #55, #62, #64, #69, #89, #101, #126, #138, #154, #191, #244, #265, #271 |

These comparisons use each PR's full branch. #210 is based on #100.
Its own change adds only two test files. The overlaps shown
for #210 are inherited from #100. Keep the strict boolean visitor
and annotations from #100 with the diagnostic handling from #190.
Keep the boolean and IC-7760 notes together before PSK Reporter.
Keep #149’s wideband profile example next to #201’s distinct
desktop transmission section.

For #45 with #112, keep one resolution of each candidate and pass
the cancellation flag to its launch check. Cancellation must stop
discovery before the next candidate. An ordinary failure can still
advance to the fallback.

The new USB audio source in #277 follows a rig over CAT. When combining
it with #180, revoke the old capture when either side of a paired IQ
stream fails or the reported sideband changes, including a sideband
change at the same frequency. A CAT poll cannot date an external tune
to a particular IQ sample. Keep #211’s verified Listen boundary separate
from external tunes. Carry the sideband into the receive record and
any reporter calculations. The native Icom drivers keep their own
dial and mode checks from #52 and #83.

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
- Use Rust 1.100.1, separate build directories under the shared Cargo target,
  and local WSJT-X tools. Run the workspace build, tests, strict Clippy and
  formatting, plus Linux CI feature checks and direct exercises. Each PR
  records the commands, results, shared files and remaining gaps.
- Keep test traffic local. A simulated serial device can verify protocol
  behavior. Radio firmware, USB, audio routing and RF require separate
  operator testing. No physical radio is part of this run.
- Inspect disk space between items. Never clean the shared target or another
  checkout. Avoid UI changes and log any new user-facing text for review.

## Review queue

All counts below are local Linux passes. The three release figures cover
the non-desktop workspace, custom-protocol desktop, and full workspace
with SoapySDR. Each PR gives its exact commands and untested areas.
Every listed branch passed the build, formatting, strict Clippy checks
and the full JavaScript suite. Individual PRs give the test counts.
An earlier pass does not cover later changes to main.

| Change | Base | Debug workspace | Release tests | Direct check |
| --- | --- | ---: | --- | --- |
| [#51 Run log](https://github.com/EdmundLimBoEn/tdigi/pull/51) | `7a47238` | 370 | 306 / 63 / 378 | Markdown link and log-only diff |
| [#52 Native IC-705 CI-V](https://github.com/EdmundLimBoEn/tdigi/pull/52) | `7a47238` | 420 | 356 / 63 / 428 | Both VFOs and ten modes. Includes 340 nested update trials and 369 identity and state checks on pseudo-terminals. No physical IC-705. |
| [#53 rigctld deadlines](https://github.com/EdmundLimBoEn/tdigi/pull/53) | `7a47238` | 371 | 307 / 63 / 379 | Three slow operations timed out, the next read reconnected, and a real Hamlib dummy round trip passed. |
| [#54 Stalled-worker test](https://github.com/EdmundLimBoEn/tdigi/pull/54) | `7a47238` | 370 | 306 / 63 / 378 | 10 debug and 80 release runs passed, including 56 on one loaded CPU. Six more loaded runs passed for the held spectrum observer. |
| [#55 CLI WSJT-X UDP](https://github.com/EdmundLimBoEn/tdigi/pull/55) | `7a47238` | 372 | 315 / 56 / 380 | Four FT8/FT4 decodes, status and Close on loopback. Checked mapped IPv4, TTL 7, Ctrl-C and injected send failures. Seven desktop tests moved to core. |
| [#56 Loopback timing](https://github.com/EdmundLimBoEn/tdigi/pull/56) | `7a47238` | 371 | 307 / 63 / 379 | All 15 controller tests passed. The panic case passed 100 loaded runs and 10 paired thread-delay trials. |
| [#57 Stalled audio capture](https://github.com/EdmundLimBoEn/tdigi/pull/57) | `7a47238` | 373 | 306 / 63 / 381 | A blocked ALSA input timed out in 5.904 s and Ctrl-C stopped it in 1.070 s. Closing one of two channels preserved continuous samples on the other. |
| [#58 ADIF timestamps](https://github.com/EdmundLimBoEn/tdigi/pull/58) | `7a47238` | 372 | 308 / 63 / 380 | 15,442 date and time cases agreed with Python. An invalid replacement left both the old file and the in-memory contacts intact. |
| [#59 rtl_tcp deadlines and Ctrl-C](https://github.com/EdmundLimBoEn/tdigi/pull/59) | `7a47238` | 375 | 311 / 63 / 383 | Slow peer, DNS and connection bounds. In 15 interrupted CLI setups the number of commands sent after Ctrl-C fell from 46 to zero. |
| [#60 USB audio filter](https://github.com/EdmundLimBoEn/tdigi/pull/60) | `7a47238` | 371 | 307 / 63 / 379 | Matched the original float hashes at seven rates and decoded the same FT4 messages. Median replay CPU fell 35% at 12 kHz and 26% at 240 kHz. |
| [#61 Kiwi loopback timing](https://github.com/EdmundLimBoEn/tdigi/pull/61) | `7a47238` | 371 | 307 / 63 / 379 | Passed the loaded IQ tests and 200 socket checks distinguishing an empty setup message from WebSocket Close. |
| [#62 WSJT-X UTC bounds](https://github.com/EdmundLimBoEn/tdigi/pull/62) | `7a47238` | 375 | 311 / 63 / 383 | 17,274 UTC boundary cases agreed with Python. Invalid QSO times now fail before queueing or encoding. |
| [#63 Capture shutdown on panic](https://github.com/EdmundLimBoEn/tdigi/pull/63) | `7a47238` | 374 | 310 / 63 / 382 | All 120 loaded fault injections returned without rescue. A stalled CLI replay returned the decoder error. |
| [#64 CLI audio input discovery](https://github.com/EdmundLimBoEn/tdigi/pull/64) | `7a47238` | 372 | 308 / 63 / 380 | Virtual ALSA routing passed 65/65 checks twice. Both parameter orders of a custom plugin retained the listed device and failed safely after it disappeared. |
| [#65 Replay timestamps](https://github.com/EdmundLimBoEn/tdigi/pull/65) | `7a47238` | 375 | 311 / 63 / 383 | Checked 384 UTC boundaries. A one-pair overrun now delivers the last 16,160 valid pairs before the error. The final legal FT8 slot decodes. |
| [#66 Desktop replay imports](https://github.com/EdmundLimBoEn/tdigi/pull/66) | `7a47238` | 371 | 306 / 64 / 379 | Old listener received Close, imported endpoint stayed silent, local decoder and disk settings survived. 30 loaded runs and four messages with real jt9. |
| [#67 Decoder record validation](https://github.com/EdmundLimBoEn/tdigi/pull/67) | `7a47238` | 372 | 308 / 63 / 380 | 6,208 mutations, four bad CLI replies rejected and five additional real-helper IQ tests passed. LF remains a record separator. |
| [#68 Bound speaker shutdown](https://github.com/EdmundLimBoEn/tdigi/pull/68) | `7a47238` | 372 | 306 / 65 / 380 | 16 ALSA trials. Stalled finishes returned an error in 1,100–1,104 ms, ordinary ones succeeded in 2–10 ms. All owners exited when the private pipes drained. |
| [#69 WSJT-X listener changes](https://github.com/EdmundLimBoEn/tdigi/pull/69) | `7a47238` | 383 | 306 / 76 / 391 | A queued edit crossed a session boundary and reassigned the earlier session. Verified the old and new identities on loopback, 10,922 session sequences, 104,121 packets and contact admission after reverting settings. |
| [#70 JS8 startup cancellation](https://github.com/EdmundLimBoEn/tdigi/pull/70) | `7a47238` | 372 | 307 / 64 / 380 | Interrupted all 27 CLI trials. Ten guarded desktop closes kept settings unchanged and reaped the stalled helper. |
| [#71 PSK Reporter consent](https://github.com/EdmundLimBoEn/tdigi/pull/71) | `7a47238` | 371 | 306 / 64 / 379 | A stale edit re-enabled reporting and sent a 200-byte packet on main. The loopback listener stayed silent after the fix. Correcting a field preserves edits with reporting off. |
| [#72 USB passband bounds](https://github.com/EdmundLimBoEn/tdigi/pull/72) | `7a47238` | 371 | 307 / 63 / 379 | Six of 37 boundary cases exposed a panic or wrapping. Both builds now match all 37 cases and 512 seeded inputs, including usable edge retunes. |
| [#73 Short replay audio](https://github.com/EdmundLimBoEn/tdigi/pull/73) | `7a47238` | 373 | 307 / 65 / 381 | All 3,072 frames reached a simulated callback in order. The former EOF write lost 1,872. Passed 50 ring-wrap runs and 10 monitored sessions. |
| [#74 KiwiSDR access limits](https://github.com/EdmundLimBoEn/tdigi/pull/74) | `7a47238` | 374 | 310 / 63 / 382 | Five focused failures reproduced and 60 repeated checks passed. Both refusals stop the session. A healthy sibling stayed connected. |
| [#75 Refresh stale Ubuntu package indexes](https://github.com/EdmundLimBoEn/tdigi/pull/75) | `7a47238` | 370 | 306 / 63 / 378 | Tested ten cases with real APT and a signed local repository. One install after a transiently short index or stale URL. No repeat of a failed install. Docker socket unavailable. |
| [#76 Keep hidden imported slices](https://github.com/EdmundLimBoEn/tdigi/pull/76) | `7a47238` | 372 | 306 / 65 / 380 | Gain and offset edits retained the complete plan on disk. Re-enabled FT8 and FT4 and recovered a hidden KiwiSDR URL and CW tuning. |
| [#77 Time connected KiwiSDR capture](https://github.com/EdmundLimBoEn/tdigi/pull/77) | `7a47238` | 371 | 307 / 63 / 379 | Two loopback streams gave 2, 4, 2 second reconnect waits. Held a decoder past 30 s after 19 s of capture. All 50 loaded runs passed. |
| [#78 Retain hidden KiwiSDR receivers](https://github.com/EdmundLimBoEn/tdigi/pull/78) | `7a47238` | 378 | 313 / 64 / 386 | A hidden receiver survived a band change and restart. In 14 two-server trials, a hidden JS8 focus kept its tuning without launching a decoder. Primary visibility and consent checks still apply. |
| [#79 Finite IQ limits](https://github.com/EdmundLimBoEn/tdigi/pull/79) | `7a47238` | 373 | 309 / 63 / 381 | 4,096 component cases, three CLI hangs fixed, valid CW through 2⁴⁰ and a virtual SDR gap. |
| [#80 Captured slots and text before gaps](https://github.com/EdmundLimBoEn/tdigi/pull/80) | `7a47238` | 376 | 312 / 63 / 384 | Recovered FT4 slots and final RTTY characters at five alignments. All eight combined #70 and #91 tests passed, including minimodem. |
| [#81 Live CLI band presets](https://github.com/EdmundLimBoEn/tdigi/pull/81) | `7a47238` | 381 | 317 / 63 / 389 | 32 loopback KiwiSDR trials covered switching bands, excluded modes, secondary placement and unchanged profiles. Checked all ten rtl_tcp presets and repeated with #207. |
| [#82 QRZ downloads](https://github.com/EdmundLimBoEn/tdigi/pull/82) | `7a47238` | 372 | 306 / 65 / 380 | 16 HTTP fixtures. All four lost tails rejected. Accepted 10,000 complete streams and rejected 9,505 inconsistent streams. |
| [#83 IC-7760 receive mode](https://github.com/EdmundLimBoEn/tdigi/pull/83) | `7a47238` | 375 | 311 / 63 / 383 | Main and Sub rejected four stale mode or dial readings after delayed CI-V replies. Both healthy paths kept all three audio blocks. Also exercised malformed replies, cancellation and device errors without a physical rig. |
| [#84 Concurrent award imports](https://github.com/EdmundLimBoEn/tdigi/pull/84) | `7a47238` | 374 | 306 / 67 / 382 | Four processes, 16 rounds. All 32 successful imports persisted and 48 competing writes returned errors. An unreadable cache stayed intact. |
| [#85 Direct CLI mode selection](https://github.com/EdmundLimBoEn/tdigi/pull/85) | `7a47238` | 374 | 310 / 63 / 382 | Real jt9 returned two FT8 or two FT4 messages. All four JS8 speeds returned the expected text. Loopback rtl_tcp decoded CW. |
| [#86 Clock gaps in audio input](https://github.com/EdmundLimBoEn/tdigi/pull/86) | `7a47238` | 374 | 306 / 63 / 382 | The simulated input detected a 1.85 s interruption, tolerated a 250 ms pause and kept the first error after disconnect. All three blocked-reader cases passed 50 repetitions. |
| [#87 Check SoapySDR after activation](https://github.com/EdmundLimBoEn/tdigi/pull/87) | `7a47238` | 370 | 306 / 63 / 378 | Startup and retune refused both wrong settings. All 18 bad CLI readbacks closed the device without reading IQ. |
| [#88 Serialize QRZ profile changes](https://github.com/EdmundLimBoEn/tdigi/pull/88) | `7a47238` | 372 | 306 / 65 / 380 | Seven two-process race cases, two private Linux keyring tests and 10,000 altered error messages passed. No public QRZ connection. |
| [#89 WSJT-X receiver announcements](https://github.com/EdmundLimBoEn/tdigi/pull/89) | `7a47238` | 374 | 306 / 67 / 382 | Forced the first secondary Heartbeat to fail on Linux. Only a successful retry unlocked further reports. All 240 loaded checks passed. |
| [#90 Hyphenated Hamlib modes](https://github.com/EdmundLimBoEn/tdigi/pull/90) | `7a47238` | 372 | 308 / 63 / 380 | 11 real Hamlib dummy round trips. Main failed 10. All 11 rigctld tests passed with the optional daemon test enabled. |
| [#91 Quiet RTTY](https://github.com/EdmundLimBoEn/tdigi/pull/91) | `7a47238` | 371 | 307 / 63 / 379 | Minimodem replay recovered the full text at 0, −40 and −80 dB. Silence stayed empty. All 47 negative controls passed. |
| [#92 Guarded rigctld PTT](https://github.com/EdmundLimBoEn/tdigi/pull/92) | `7a47238` | 375 | 311 / 63 / 383 | All 405 malformed replies blocked keying and allowed release. A Hamlib dummy rig passed 100 additional on/off cycles. |
| [#93 JS8 sender and DX columns](https://github.com/EdmundLimBoEn/tdigi/pull/93) | `7a47238` | 373 | 308 / 64 / 381 | 18 CLI cases and six desktop records. Only three ambiguous JS8 frames identified senders. The same three generated award queries. |
| [#94 Hidden mode preferences](https://github.com/EdmundLimBoEn/tdigi/pull/94) | `7a47238` | 370 | 306 / 63 / 378 | An antenna edit kept the same exclusions while idle and during simulated reception. All 16,256 valid transitions passed. |
| [#95 JS8 line breaks](https://github.com/EdmundLimBoEn/tdigi/pull/95) | `7a47238` | 372 | 308 / 63 / 380 | Three slots through the real JS8 helpers yielded two complete messages. Five extra IQ tests passed. |
| [#96 Quiet PSK31](https://github.com/EdmundLimBoEn/tdigi/pull/96) | `7a47238` | 372 | 308 / 63 / 380 | Recovered the exact message at −40 and −80 dB in s16le and cf32le. Silence produced no text. |
| [#97 Reload migrated receivers](https://github.com/EdmundLimBoEn/tdigi/pull/97) | `7a47238` | 373 | 306 / 66 / 381 | Reload, Apply and reopen preserved both slices and the trusted decoder. Missing files left the active receiver alone. |
| [#98 Listen Off and mute](https://github.com/EdmundLimBoEn/tdigi/pull/98) | `7a47238` | 381 | 316 / 64 / 389 | Off or mute silenced 16,384 frames after a gap and 6,504 after a write error before a blocked decoder resumed. All 150 checks on a shared CPU passed. |
| [#99 CLI receive plan preview](https://github.com/EdmundLimBoEn/tdigi/pull/99) | `7a47238` | 379 | 315 / 63 / 387 | Nine previews tested. All 30 tuner and bias tee predictions matched the live CLI on loopback. No preview opened a receiver. Included mixed 24/12 kHz receivers and a timed-out child. |
| [#100 YAML switches](https://github.com/EdmundLimBoEn/tdigi/pull/100) | `7a47238` | 372 | 308 / 63 / 380 | 242 CLI imports. Rejected 176 malformed values and preserved all 66 valid switches. |
| [#101 Regular-file reads](https://github.com/EdmundLimBoEn/tdigi/pull/101) | `7a47238` | 377 | 311 / 65 / 385 | Replay, award and transmit audio paths reject pipes. A real encoder with simulated PTT preserved every sample for files and symlinks. FT8 and FT4 pipes failed in 423 ms and 109 ms. |
| [#102 Desktop decoder failures](https://github.com/EdmundLimBoEn/tdigi/pull/102) | `7a47238` | 370 | 306 / 63 / 378 | A loopback FT4 failure stayed visible through recovery and idle. Starting a new session cleared it. The drop counter stayed zero. |
| [#103 Zoom filter CPU cost](https://github.com/EdmundLimBoEn/tdigi/pull/103) | `7a47238` | 372 | 308 / 63 / 380 | Matched 1,490 rows including their delivery positions. Isolated zoom CPU fell 28.5% to 78.2% across five spans. |
| [#104 Desktop award state lookups](https://github.com/EdmundLimBoEn/tdigi/pull/104) | `7a47238` | 370 | 306 / 63 / 378 | Matched 352 logbooks and an empty store. A 500-call batch on 100,000 distinct contacts fell from 160.56 to 75.21 ms median. |
| [#105 JS8 helper diagnostics](https://github.com/EdmundLimBoEn/tdigi/pull/105) | `7a47238` | 371 | 307 / 63 / 379 | All 12 failure cases identified the correct executable. Actual JS8 helpers decoded generated IQ at all four speeds. |
| [#106 CI-V source addresses](https://github.com/EdmundLimBoEn/tdigi/pull/106) | `7a47238` | 371 | 307 / 63 / 379 | 194,304 byte streams and seven size controls. No unexpected frames or lost follow-ups. Simulated only. |
| [#107 Award refresh during text](https://github.com/EdmundLimBoEn/tdigi/pull/107) | `7a47238` | 370 | 306 / 63 / 378 | 301 lookups fell to one across 100 CW events, one FT8 sender and 200 RTTY events. All 32 JS tests passed. |
| [#108 Live band decoder selection](https://github.com/EdmundLimBoEn/tdigi/pull/108) | `7a47238` | 370 | 306 / 63 / 380 | Stop responded in all 48 blocked-lookup trials without changing RF. A successful CW to FT8 change and decoder path replacement were verified. |
| [#109 DXCC highlight agreement](https://github.com/EdmundLimBoEn/tdigi/pull/109) | `7a47238` | 370 | 306 / 63 / 378 | All 13 serialized decodes matched the expected novelty decisions. The old lookup disagreed on KG4ABC, KG4ZZ and OR4TN/P. Removed 225,708 bytes of duplicate data. |
| [#110 Complete packaging caches](https://github.com/EdmundLimBoEn/tdigi/pull/110) | `7a47238` | 370 | 306 / 63 / 378 | A cancelled AppImage job saved a 203-byte archive. The workflow evaluator found eight unsafe saves on main and none after the fix. |
| [#111 PSK Reporter opt-out ordering](https://github.com/EdmundLimBoEn/tdigi/pull/111) | `7a47238` | 371 | 307 / 63 / 379 | Reproduced with 400 ms per sync. All 40 loaded trials passed. The regression caught a premature acknowledgement in 20 of 20 negative controls. |
| [#112 Stop during decoder discovery](https://github.com/EdmundLimBoEn/tdigi/pull/112) | `7a47238` | 376 | 308 / 67 / 384 | Stop reaped the probe, skipped later candidates and avoided a false missing-decoder warning. Both final search boundaries passed 25 repetitions each. |
| [#113 Serial port discovery](https://github.com/EdmundLimBoEn/tdigi/pull/113) | `7a47238` | 373 | 309 / 63 / 381 | Linux tracing found no candidate opens or network connections across unplug, missing and empty directory cases. Hardware, macOS and Windows remain untested locally. |
| [#114 Logged contact IDs](https://github.com/EdmundLimBoEn/tdigi/pull/114) | `7a47238` | 373 | 306 / 66 / 381 | Two receivers in the same mode on different bands. Incorrect IDs fell from 20 of 40 contacts to zero for both QSO Logged and Logged ADIF. |
| [#115 WSJT-X live retuning](https://github.com/EdmundLimBoEn/tdigi/pull/115) | `7a47238` | 371 | 306 / 64 / 379 | Two old receiver IDs closed after the last FT4 decode. The new 40 m status and decode stayed live across 160 loopback repetitions. |
| [#116 Short CW replay endings](https://github.com/EdmundLimBoEn/tdigi/pull/116) | `7a47238` | 375 | 311 / 63 / 383 | Recovered all 484 CLI cases. A separate timing sweep missed four complete ET endings, with zero wrong decodes and all 3,784 short gaps silent. |
| [#117 WSJT-X mapped addresses](https://github.com/EdmundLimBoEn/tdigi/pull/117) | `7a47238` | 372 | 307 / 64 / 380 | Four loopback address forms delivered the expected packets. Checked TTL 7 and multicast loopback without sending to a group. |
| [#118 WS source recovery](https://github.com/EdmundLimBoEn/tdigi/pull/118) | `7a47238` | 370 | 306 / 63 / 378 | Curl finished the previously timed-out replay in 812.59 s, verified the archive and reused the cache. The model recovered 27 additional schedules in 12,453. |
| [#119 CLI Listen WAV export](https://github.com/EdmundLimBoEn/tdigi/pull/119) | `7a47238` | 387 | 323 / 63 / 395 | 105 filter and WAV checks, eight mid-read input length changes and 16 output or cancellation controls passed. Six modes, no hardware. |
| [#120 WSJT-X client IDs](https://github.com/EdmundLimBoEn/tdigi/pull/120) | `7a47238` | 372 | 307 / 64 / 380 | Rust and JavaScript agreed on 2,264 inputs. Qt preserved all 2,622 base and secondary IDs derived from accepted values. |
| [#121 KiwiSDR confidence upgrades](https://github.com/EdmundLimBoEn/tdigi/pull/121) | `7a47238` | 371 | 307 / 63 / 379 | Two loopback receivers reproduced suppression of a confident FT4 reply. Opposite order, equal confidence and a unique final decode passed. |
| [#122 Rigctld reply boundaries](https://github.com/EdmundLimBoEn/tdigi/pull/122) | `7a47238` | 372 | 308 / 63 / 380 | A mixed reply left 15,000 Hz in the socket as the next dial. All 888 follow-up reads and 1,000 dummy-daemon state reads passed. |
| [#123 WSJT-X timing conversion](https://github.com/EdmundLimBoEn/tdigi/pull/123) | `7a47238` | 372 | 308 / 63 / 380 | The reader and writer matched Qt on all 32,768 packets, including overflow boundaries and tiny offsets. |
| [#124 AppImage source downloads](https://github.com/EdmundLimBoEn/tdigi/pull/124) | `7a47238` | 370 | 306 / 63 / 378 | Reproduced curl exit 92 with a local TLS peer. One HTTP/1.1 fallback recovered the pinned archive. Bad bytes and missing licenses still failed. |
| [#125 Final replay audio failures](https://github.com/EdmundLimBoEn/tdigi/pull/125) | `7a47238` | 372 | 308 / 63 / 380 | 84 stress replays passed. Four controller runs retained their CW decode, showed both simulated close failures and cleared the errors on success. |
| [#126 WSJT-X Status delivery](https://github.com/EdmundLimBoEn/tdigi/pull/126) | `7a47238` | 374 | 306 / 67 / 382 | At the UDP size limit both Decodes arrived. One byte over caused two Status retries and no misattributed Decodes. |
| [#127 Enabling UDP mid-session](https://github.com/EdmundLimBoEn/tdigi/pull/127) | `7a47238` | 371 | 306 / 64 / 379 | Five loopback cases passed 25 repetitions, including replay, stale receivers and reversed receiver order. |
| [#128 Damaged replay files](https://github.com/EdmundLimBoEn/tdigi/pull/128) | `7a47238` | 375 | 311 / 63 / 383 | All 512 cases kept the valid prefix. CLI replay recovered the preceding FT8 slot and reported both kinds of truncation. |
| [#129 Mono decoder levels](https://github.com/EdmundLimBoEn/tdigi/pull/129) | `7a47238` | 372 | 308 / 63 / 380 | The FT4 fixture decoded at 11 of 17 levels, up from 7. No extra two-tone clipping. All 17,034,000 ordinary IQ samples matched. |
| [#130 Incomplete rtl_tcp reads](https://github.com/EdmundLimBoEn/tdigi/pull/130) | `7a47238` | 372 | 308 / 63 / 380 | Recovered 12,320 complete pairs and all four jt9 messages from a stream with an odd final byte. Timeout and reset errors stayed visible. |
| [#131 Stop during transmit preparation](https://github.com/EdmundLimBoEn/tdigi/pull/131) | `7a47238` | 371 | 307 / 63 / 379 | All 2,048 paused requests were rejected after Stop. All 256 fresh loopback requests delivered exactly 30,720 samples. |
| [#132 Desktop smoke executable](https://github.com/EdmundLimBoEn/tdigi/pull/132) | `7a47238` | 370 | 306 / 63 / 378 | Twelve artifact selection cases and the full desktop smoke run passed with an external Cargo target and no local executable. |
| [#133 Stop and receiver lifetime across IPC retries](https://github.com/EdmundLimBoEn/tdigi/pull/133) | `7a47238` | 374 | 306 / 67 / 382 | Actual Tauri handlers rejected 128 stale Arm and 128 stale Send requests across restarts, accepted 128 fresh requests. Simulated only. |
| [#134 Speaker frames after retuning](https://github.com/EdmundLimBoEn/tdigi/pull/134) | `7a47238` | 372 | 306 / 65 / 380 | 554,400 stereo pairs across 240 retunes in both debug and optimized builds. Preserved all 240 fresh frames after a second retune. |
| [#135 Explicit KiwiSDR plans](https://github.com/EdmundLimBoEn/tdigi/pull/135) | `7a47238` | 371 | 307 / 63 / 379 | 36 disk-backed trials preserved extra receivers and wide single-receiver profiles. Only the original 12 kHz default migrated. |
| [#136 Award index allocations](https://github.com/EdmundLimBoEn/tdigi/pull/136) | `7a47238` | 371 | 307 / 63 / 379 | 7,260 comparisons passed. On 100,000 contacts with 12,000 distinct combinations, median build CPU fell from 86.83 to 30.85 ms. |
| [#137 IC-7760 data replies](https://github.com/EdmundLimBoEn/tdigi/pull/137) | `4942bdea` | 630 | 498 / 132 / 638 | 138 stale-dial trials and 3,849 malformed payloads. Twelve command controls and the Main and Sub dial controls remained usable. |
| [#138 PTT release deadline](https://github.com/EdmundLimBoEn/tdigi/pull/138) | `7a47238` | 372 | 308 / 63 / 380 | The 250 ms watchdog now catches a 380 ms release. A prompt release followed by slow audio shutdown still succeeds. |
| [#139 IC-7760 audio dial](https://github.com/EdmundLimBoEn/tdigi/pull/139) | `7a47238` | 371 | 306 / 64 / 379 | All 12 virtual Main and Sub selections kept the expected dial and mode. Ten failed on main. |
| [#140 Late transmit audio error](https://github.com/EdmundLimBoEn/tdigi/pull/140) | `7a47238` | 371 | 306 / 64 / 379 | A callback error after the final buffer now fails that transmission. All 200 repeated loopback trials passed. |
| [#141 CI-V endpoint validation](https://github.com/EdmundLimBoEn/tdigi/pull/141) | `7a47238` | 374 | 309 / 64 / 382 | All 65,536 address pairs checked. Rejected 2,786 invalid pairs and completed 62,750 simulated round trips. |
| [#142 IC-7760 OFF replies](https://github.com/EdmundLimBoEn/tdigi/pull/142) | `7a47238` | 373 | 309 / 63 / 381 | A fallback OFF reply cannot confirm the next mode change. Exercised 96 protocol cases and 20 delayed replies. |
| [#143 Receive PCM formats](https://github.com/EdmundLimBoEn/tdigi/pull/143) | `7a47238` | 371 | 306 / 63 / 379 | Ten virtual formats delivered exact stereo samples. Rejected DSD at inspection and open. Tested every unused high byte for signed and unsigned 24-bit conversion. |
| [#144 IC-7760 picker and input scan](https://github.com/EdmundLimBoEn/tdigi/pull/144) | `7a47238` | 376 | 306 / 69 / 384 | Actual blocked ALSA scans and Apply returned at 5.007 s and 5.001 s. No late CI-V query. Both virtual inputs recovered. |
| [#145 Transmit cleanup and receiver loss](https://github.com/EdmundLimBoEn/tdigi/pull/145) | `7a47238` | 380 | 306 / 73 / 388 | 19 session checks and 200 one-CPU cases passed. Receiver cancellation no longer leaves an idle job preparing. Uncertain release still blocks new jobs. |
| [#146 Stop before the first transmit frame](https://github.com/EdmundLimBoEn/tdigi/pull/146) | `4942bdea` | 624 | 491 / 133 / 632 | 30,000 callback races. Zero frames allowed a clean close. Any frame taken still required a confirmed drain. |
| [#147 Cancel audio input startup](https://github.com/EdmundLimBoEn/tdigi/pull/147) | `7a47238` | 385 | 306 / 63 / 393 | All 24 retries waited for the cancelled opener before reading the dial. The final 15 startup tests also passed 30 concurrent runs. |
| [#148 KiwiSDR slot consent](https://github.com/EdmundLimBoEn/tdigi/pull/148) | `7a47238` | 372 | 308 / 63 / 380 | 51 CLI profiles on both versions and 35,203 local address comparisons. No socket opens. Distinct hostnames still cannot be linked. |
| [#149 Wideband decoder profiles](https://github.com/EdmundLimBoEn/tdigi/pull/149) | `7a47238` | 372 | 308 / 63 / 380 | All four JS8 speeds decoded. RTTY, PSK31 and both Olivia widths each yielded CQ TEST 73 on simultaneous stations with both band and explicit plans. No drops. |
| [#150 Remember receiver selection across rescans](https://github.com/EdmundLimBoEn/tdigi/pull/150) | `7a47238` | 370 | 306 / 63 / 378 | 53 JavaScript tests. WebKitGTK retained serial setup, PTT, audio channels and Soapy device identity. Four controller applications passed with simulated input and a virtual serial port. |
| [#151 Decoder UTC boundaries](https://github.com/EdmundLimBoEn/tdigi/pull/151) | `7a47238` | 374 | 310 / 63 / 382 | Across 28,790 offset and year cases, 23,034 timestamps survived exactly and 5,756 returned a controlled error. |
| [#152 KiwiSDR primary bandwidth](https://github.com/EdmundLimBoEn/tdigi/pull/152) | `7a47238` | 371 | 307 / 63 / 379 | All 24 simulated two-receiver trials passed. A narrow initial connection retried while CW stayed connected. |
| [#153 Transmit status recovery](https://github.com/EdmundLimBoEn/tdigi/pull/153) | `7a47238` | 370 | 306 / 63 / 378 | Checked 1,080 reply orders, 16 button cases and nine desktop session tests. Status recovers on a current poll and uncertain release still blocks Arm. |
| [#154 Audio and PTT stop warnings](https://github.com/EdmundLimBoEn/tdigi/pull/154) | `7a47238` | 371 | 306 / 64 / 379 | Alternated failed outputs across retries. Verified 160 repeated cases and the Settings controls at three window sizes in WebKitGTK. |
| [#155 Fixed-width decoder fields](https://github.com/EdmundLimBoEn/tdigi/pull/155) | `7a47238` | 374 | 310 / 63 / 382 | Verified 101 real candidates, 12,000 Fortran records, 164,700 timing cases and 666,029 integer cases. |
| [#156 Listen tuning limits](https://github.com/EdmundLimBoEn/tdigi/pull/156) | `7a47238` | 372 | 307 / 64 / 380 | Checked 1,133,838 mode choices, 7,009 controller and planner cases, 576 retunes and three WebKitGTK window sizes. |
| [#157 Receiver handoff](https://github.com/EdmundLimBoEn/tdigi/pull/157) | `7a47238` | 371 | 307 / 63 / 379 | Both decoders stayed active in 48 verified cases and paused in 24 unverified ones. Fresh rtl_tcp decoded H. Retuned rtl_tcp kept all 114,688 samples with no mislabeled text. |
| [#158 PSK Reporter spot age](https://github.com/EdmundLimBoEn/tdigi/pull/158) | `7a47238` | 375 | 311 / 63 / 383 | Read back 13 expected spots in six boundary and retry packets and 1,536 eligible senders from 47 local datagrams with 512 expired. All 80 single-CPU repeats passed. |
| [#159 Linux desktop smoke cleanup](https://github.com/EdmundLimBoEn/tdigi/pull/159) | `7a47238` | 370 | 306 / 63 / 378 | Reproduced the live mount in all three original exit traps. The 36-case expanded sweep and real desktop smoke passed. |
| [#160 Interruptible CLI output](https://github.com/EdmundLimBoEn/tdigi/pull/160) | `7a47238` | 374 | 310 / 63 / 382 | Closed readers ended reception, 10 full-pipe interrupts exited in 45–71 ms and a later failure preserved the earlier FT8 decode. |
| [#161 SoapySDR settling timeout](https://github.com/EdmundLimBoEn/tdigi/pull/161) | `7a47238` | 370 | 306 / 63 / 378 | The virtual driver passed 12 extra cases including startup, retune, overflow, late errors and cancellation. |
| [#162 WSJT-X multicast scope](https://github.com/EdmundLimBoEn/tdigi/pull/162) | `7a47238` | 372 | 306 / 65 / 380 | Retiring IDs retain their original TTL across a settings change. All 16 kernel socket checks passed with packets redirected to loopback. |
| [#163 CLI slice status](https://github.com/EdmundLimBoEn/tdigi/pull/163) | `7a47238` | 377 | 313 / 63 / 385 | Added opt-in live and replay status on stderr. A loopback reconnect reached epoch 2 and reported the failed decode once. |
| [#164 ADIF submode names and Olivia profiles](https://github.com/EdmundLimBoEn/tdigi/pull/164) | `7a47238` | 374 | 310 / 63 / 382 | All 22 standard names passed. Logged ADIF round trips distinguish both Olivia profiles. Rejected 3,940 malformed cases. |
| [#165 KiwiSDR preset filter limits](https://github.com/EdmundLimBoEn/tdigi/pull/165) | `7a47238` | 376 | 311 / 64 / 384 | The corrected 0–4 kHz passband restored the FT8 call at its original dial. All 22 WebSocket cases and six regressions passed. |
| [#166 Settings test lock](https://github.com/EdmundLimBoEn/tdigi/pull/166) | `7a47238` | 370 | 306 / 63 / 378 | An inherited descriptor reproduced all 30 failures. Explicit unlock passed 240 loaded checks and stale saves now have to report a changed file. |
| [#167 KiwiSDR mode exclusions](https://github.com/EdmundLimBoEn/tdigi/pull/167) | `7a47238` | 375 | 311 / 63 / 383 | Fit active FT8 and JS8 on an 80 m preset. All 42 CLI cases passed with the saved tuning focus intact. |
| [#168 CLI replay text lines](https://github.com/EdmundLimBoEn/tdigi/pull/168) | `7a47238` | 378 | 314 / 63 / 386 | Twelve default and twelve grouped trials covered CW, RTTY, PSK31, both Olivia variants, and mixed digital replay. |
| [#169 Conflicting contact locations](https://github.com/EdmundLimBoEn/tdigi/pull/169) | `7a47238` | 374 | 310 / 63 / 382 | Verified 48 ADIF and 24 QRZ conflicts with rollback, plus 1,188 valid and 5,637 malformed locator variants. The revised branch applies alongside #43. |
| [#170 QRZ timestamp destination](https://github.com/EdmundLimBoEn/tdigi/pull/170) | `7a47238` | 373 | 306 / 66 / 381 | All 31 offline paths passed. The original lost confirmations or replaced non-file state in 19 cases. |
| [#171 CLI spectrum summary](https://github.com/EdmundLimBoEn/tdigi/pull/171) | `7a47238` | 373 | 309 / 63 / 381 | Fifty IQ replays and four two-socket runs resolved the expected peak bins, with default output preserved. |
| [#172 Desktop warning output](https://github.com/EdmundLimBoEn/tdigi/pull/172) | `7a47238` | 372 | 306 / 65 / 380 | Replay and two live sockets finished with blocked or closed stderr. An overflowing warning queue can lose diagnostics. |
| [#173 JS8 gaps and Listen retunes](https://github.com/EdmundLimBoEn/tdigi/pull/173) | `7a47238` | 371 | 307 / 63 / 379 | Capture signals interrupted slots even without later IQ. The previous partial keeps its original tuning. Eight loaded repetitions and the #181 fixture combination passed. |
| [#174 WSJT-X on receiver loss](https://github.com/EdmundLimBoEn/tdigi/pull/174) | `7a47238` | 374 | 306 / 67 / 382 | With two local KiwiSDR sockets, the lost FT4 client closed once and resumed under its original ID. FT8 kept its ID throughout. |
| [#175 Waterfall rows after reconnect](https://github.com/EdmundLimBoEn/tdigi/pull/175) | `7a47238` | 371 | 307 / 63 / 379 | A 12 to 24 kHz reconnect kept the old spectrum on the old connection in 30 repetitions. Five canvas checks preserved the sibling pixels. |
| [#176 Unix decoder pipe lifetime](https://github.com/EdmundLimBoEn/tdigi/pull/176) | `7a47238` | 373 | 309 / 63 / 381 | Across five failed slots the CLI stayed at four descriptors and four threads. The original grew to 14 of each. Forty decoder suites and real mixed replay passed. |
| [#177 Transmit mode and dial](https://github.com/EdmundLimBoEn/tdigi/pull/177) | `7a47238` | 376 | 306 / 69 / 384 | Ten two-socket trials admitted only the primary FT4 mode and dial. Reject Send if the approved session, settings, RF epoch or mode changed. |
| [#178 KiwiSDR sample activity](https://github.com/EdmundLimBoEn/tdigi/pull/178) | `7a47238` | 372 | 308 / 63 / 380 | Empty frames, repeated frames and alternating old frames all timed out within 20.3 s. Checked sequence wrap and 40 repeated cases. |
| [#179 CLI KiwiSDR negotiated presets](https://github.com/EdmundLimBoEn/tdigi/pull/179) | `7a47238` | 376 | 312 / 63 / 384 | The real decoder recovered all three 30 m messages and a missing 600 Hz FT4 call on 80 m. Simulated receivers negotiated 12, 20.25 and 24 kHz. |
| [#180 Revoke queued TX on capture loss](https://github.com/EdmundLimBoEn/tdigi/pull/180) | `7a47238` | 380 | 313 / 63 / 388 | A primary capture outage revokes queued TX. Simulated CAT, RTS and DTR issued only OFF after a stall. |
| [#181 Unix executable fixtures](https://github.com/EdmundLimBoEn/tdigi/pull/181) | `7a47238` | 370 | 306 / 63 / 378 | An inherited writer caused 50/50 Linux launch failures. The revised runner held no writable descriptor in 25 trials. All 576 stress checks passed. |
| [#182 Shared-dial profile labels](https://github.com/EdmundLimBoEn/tdigi/pull/182) | `7a47238` | 370 | 306 / 63 / 378 | All 33 Node tests and 5,000 simulated layouts checked. The new labels fit when the row has room. |
| [#183 KiwiSDR retune queue](https://github.com/EdmundLimBoEn/tdigi/pull/183) | `7a47238` | 375 | 311 / 63 / 383 | Six socket cases passed 180 repetitions. The first debug run hit #111’s timeout. All debug checks passed on rerun. |
| [#184 Big CTY country headers](https://github.com/EdmundLimBoEn/tdigi/pull/184) | `7a47238` | 372 | 308 / 63 / 380 | Retained heap fell from 5.57 to 2.56 MB. All 1,055,880 lookup and 24,041 parser comparisons matched. |
| [#185 FT4 timing across a UTC day](https://github.com/EdmundLimBoEn/tdigi/pull/185) | `7a47238` | 371 | 307 / 63 / 379 | Both schema versions matched Qt on 11,520 FT4 slots, including half seconds and rollover. The test caught truncated milliseconds and local time. |
| [#186 Failed band changes](https://github.com/EdmundLimBoEn/tdigi/pull/186) | `7a47238` | 370 | 306 / 63 / 378 | A virtual receiver retained the saved 20 m plan through an antenna edit and reporting opt-out. Retry and explicit 40 m Apply still worked. |
| [#187 Local CLI country files](https://github.com/EdmundLimBoEn/tdigi/pull/187) | `7a47238` | 378 | 314 / 63 / 386 | Four real replay and three private live decodes kept their expected labels. All 17 file and input-order checks passed. |
| [#188 QRZ key error](https://github.com/EdmundLimBoEn/tdigi/pull/188) | `7a47238` | 371 | 306 / 64 / 379 | All three loopback stages, 20,240 response cases and ten settings messages passed. |
| [#189 Primary KiwiSDR rate](https://github.com/EdmundLimBoEn/tdigi/pull/189) | `7a47238` | 371 | 306 / 64 / 379 | Two loopback receivers and four snapshots proved that the primary rate follows reconnects without rewriting saved settings. |
| [#190 Profile parse diagnostics](https://github.com/EdmundLimBoEn/tdigi/pull/190) | `7a47238` | 373 | 309 / 63 / 381 | No private markers in 90 malformed CLI profiles or five desktop scenarios. Valid inputs and semantic errors stayed intact. |
| [#191 CLI live reporting](https://github.com/EdmundLimBoEn/tdigi/pull/191) | `7a47238` | 383 | 319 / 63 / 391 | Three loopback spots with permission, none by default or on a broken pipe. All 75 negative cases and 24 blocked-output regressions passed. |
| [#192 Duplicate award source names](https://github.com/EdmundLimBoEn/tdigi/pull/192) | `7a47238` | 372 | 308 / 63 / 380 | Both QRZ operations refused malformed input without modifying the file. All 736 literal, escaped and Unicode name cases passed. |
| [#193 ADIF record boundaries](https://github.com/EdmundLimBoEn/tdigi/pull/193) | `7a47238` | 374 | 309 / 64 / 382 | Both readers rejected 1,088 misplaced headers. The QRZ splitter rejected 768 repeated names and accepted 768 controls. Nine damaged imports left the saved file unchanged. |
| [#194 Stop reception during a transmit fault](https://github.com/EdmundLimBoEn/tdigi/pull/194) | `7a47238` | 372 | 306 / 65 / 380 | A busy simulated IC-7760 left PTT unconfirmed twice. The live rtl_tcp socket closed, restart stayed blocked, and Stop TX confirmed release after the port recovered. |
| [#195 Offline QRZ confirmations](https://github.com/EdmundLimBoEn/tdigi/pull/195) | `7a47238` | 372 | 308 / 63 / 380 | All 864 local combinations survived save and reload. A second import upgraded existing contacts with no duplicates. A 251-row loopback sync kept the service’s confirmed IDs authoritative. |
| [#196 KiwiSDR diagnostic privacy](https://github.com/EdmundLimBoEn/tdigi/pull/196) | `7a47238` | 373 | 309 / 63 / 381 | All 24 original trials exposed a private value. None did after the change. Tested redirect, certificate and reconnect failures on loopback. |
| [#197 FM and AM audio filtering](https://github.com/EdmundLimBoEn/tdigi/pull/197) | `7a47238` | 372 | 308 / 63 / 380 | All 1,920,864 samples matched exactly. Median CPU savings ranged from 30% to 63% across five AM and FM cases. |
| [#198 WSJT-X Decode text](https://github.com/EdmundLimBoEn/tdigi/pull/198) | `7a47238` | 373 | 309 / 63 / 381 | Qt generated 1,560 malformed and 48 printable packets. The encoder rejected all 780 invalid input combinations. Logged ADIF retained line breaks. |
| [#199 Listen Off and mute](https://github.com/EdmundLimBoEn/tdigi/pull/199) | `7a47238` | 370 | 306 / 63 / 378 | 20 of 28 new tests failed on main. All 57 Node tests and 9,604 command sequences passed after the fix. |
| [#200 Desktop country data](https://github.com/EdmundLimBoEn/tdigi/pull/200) | `7a47238` | 374 | 306 / 67 / 382 | All eight FT8 and FT4 rows agreed with the imported country table, including after restart and with the award lock held. Forty concurrent imports in ten rounds left disk and memory in agreement. |
| [#201 Desktop help and package descriptions](https://github.com/EdmundLimBoEn/tdigi/pull/201) | `7a47238` | 370 | 306 / 63 / 378 | Five descriptions now agree. Checked real desktop help, the Linux launcher, defaults, simulated transmit controls and the waveform adapter requirements. |
| [#202 CLI playback devices](https://github.com/EdmundLimBoEn/tdigi/pull/202) | `7a47238` | 373 | 308 / 64 / 381 | 65 virtual ALSA checks. Listen and TX kept exact routes and rejected vanished aliases across 18 repeated trials. No physical audio. |
| [#203 Capture time after retuning](https://github.com/EdmundLimBoEn/tdigi/pull/203) | `7a47238` | 371 | 307 / 63 / 379 | Synthetic Morse across two retunes matched the new capture within 20 ms. Passed 12 loaded repetitions. |
| [#204 CLI working frequencies](https://github.com/EdmundLimBoEn/tdigi/pull/204) | `7a47238` | 375 | 311 / 63 / 383 | All 29 valid profiles matched the expected table. All 22 invalid inputs failed without a partial table. Six traced examples opened no receiver or decoder. |
| [#205 Paused CW event consumer](https://github.com/EdmundLimBoEn/tdigi/pull/205) | `7a47238` | 370 | 306 / 63 / 378 | All 260 characters accounted for with no audio loss, 40 release repetitions including 20 on one loaded CPU. |
| [#206 ADIF band round trips](https://github.com/EdmundLimBoEn/tdigi/pull/206) | `7a47238` | 374 | 309 / 64 / 382 | 165 logged contacts across all 33 bands, 99 out-of-band checks and 2,309 malformed batches. Verified separately with #46. |
| [#207 CLI profile exclusions](https://github.com/EdmundLimBoEn/tdigi/pull/207) | `7a47238` | 372 | 308 / 63 / 380 | At `1280352d`, 64 combinations and eight invalid values preserved saved settings. Separate builds with #81, #160 and #163 passed the CLI and JS8 trials. |
| [#208 KiwiSDR station identity](https://github.com/EdmundLimBoEn/tdigi/pull/208) | `7a47238` | 373 | 306 / 66 / 381 | Six successful local handshakes sent the expected callsign. Four invalid settings stopped before connecting and left the profile intact. |
| [#209 Transmit start deadline](https://github.com/EdmundLimBoEn/tdigi/pull/209) | `4942bdea` | 625 | 493 / 132 / 633 | All 48 delayed rigctld starts withheld PTT. Timely starts still played. No RF. |
| [#211 FT slots across Listen retunes](https://github.com/EdmundLimBoEn/tdigi/pull/211) | `7a47238` | 375 | 311 / 63 / 383 | Two real jt9 messages retained with their original dial and epoch. A one-pair-short slot stays incomplete. |
| [#212 CLI decode details](https://github.com/EdmundLimBoEn/tdigi/pull/212) | `7a47238` | 373 | 309 / 63 / 381 | Eight live loopback combinations and three JS8 speeds. Raw frame tokens and rejected text stayed out of detailed output. |
| [#213 Listen tuning margin](https://github.com/EdmundLimBoEn/tdigi/pull/213) | `7a47238` | 373 | 309 / 63 / 381 | All 7,200 plans matched exhaustive scoring across 121,475,563 valid tunings. No hardware. |
| [#214 Speaker error visibility](https://github.com/EdmundLimBoEn/tdigi/pull/214) | `7a47238` | 372 | 308 / 63 / 380 | Two RF gaps kept the original device error. A rejected tune kept both its reason and the speaker failure. Each regression passed 50 loaded runs. |
| [#215 WSJT-X contact identifiers](https://github.com/EdmundLimBoEn/tdigi/pull/215) | `7a47238` | 372 | 308 / 63 / 380 | Qt read all 8,192 padded call and locator packets correctly. All 650 control-character cases were rejected. Free text stayed intact. |
| [#216 Multi-Kiwi feed activity](https://github.com/EdmundLimBoEn/tdigi/pull/216) | `7a47238` | 370 | 306 / 63 / 378 | The renderer kept history and matched the current attempt across ten transitions, 810 receiver-state combinations and four same-dial cases. |
| [#217 Reporting after KiwiSDR gaps](https://github.com/EdmundLimBoEn/tdigi/pull/217) | `7a47238` | 372 | 308 / 63 / 380 | A delayed FT4 call stayed local after a 3,000-sample gap. Six core and four desktop trials sent only the two current spots to loopback. |
| [#218 Branch compatibility check](https://github.com/EdmundLimBoEn/tdigi/pull/218) | `7a47238` | 370 | 306 / 63 / 378 | 17 offline cases and seven TDIGI checks caught stale test callers, a CLI mismatch and a text conflict without altering the caller's checkout. |
| [#219 Bounded rigctld fixtures](https://github.com/EdmundLimBoEn/tdigi/pull/219) | `7a47238` | 371 | 307 / 63 / 379 | Reproduced a join that hung after preemption. All 1,350 loopback cases passed. Removing the production read timeout made the revised test fail. |
| [#220 Rigctld transmit offset](https://github.com/EdmundLimBoEn/tdigi/pull/220) | `4942bdea` | 623 | 491 / 132 / 631 | 702 loopback cases and Hamlib model 1. All 683 refusals withheld PTT. |
| [#221 KiwiSDR planner inputs](https://github.com/EdmundLimBoEn/tdigi/pull/221) | `7a47238` | 373 | 309 / 63 / 381 | 504 valid plans retained the expected dial and focus. All 1,159 malformed plans were refused. |
| [#222 IC-7760 Main dial and ΔTX](https://github.com/EdmundLimBoEn/tdigi/pull/222) | `4942bdea` | 626 | 494 / 132 / 634 | 264 serial trials and 36 malformed-reply retries. A stale reply can no longer satisfy a new guard after a framing error. No physical RF. |
| [#223 QRZ key validation](https://github.com/EdmundLimBoEn/tdigi/pull/223) | `7a47238` | 372 | 306 / 65 / 380 | Rejected malformed pastes before Save. Both isolated Linux credential checks passed. |
| [#224 KiwiSDR clock coverage](https://github.com/EdmundLimBoEn/tdigi/pull/224) | `7a47238` | 372 | 308 / 63 / 380 | One real CW message appeared on two dials with a half-speed input clock. The receiver now rejects impossible bandwidths. Tested both message orders and 192 rate combinations. |
| [#225 Verify rigctld mode changes](https://github.com/EdmundLimBoEn/tdigi/pull/225) | `7a47238` | 374 | 310 / 63 / 382 | Hamlib acknowledged a mode change while locked in USB. Read it back under the original deadline. Tested 50 mode cases, 511 malformed or mismatched responses and recovery. |
| [#226 Reuse pinned Qt sources on Arch](https://github.com/EdmundLimBoEn/tdigi/pull/226) | `7a47238` | 370 | 306 / 63 / 378 | Restored all 6,375 KDE objects and exercised makepkg 7.1.0 offline. A changed checksum failed. Eight cache scenarios passed. |
| [#227 One-run CLI replay offset](https://github.com/EdmundLimBoEn/tdigi/pull/227) | `7a47238` | 372 | 308 / 63 / 380 | Seven real jt9 trials completed 18 slots with no drops. The corrected mixed recording produced all four expected decodes. The profiles and their metadata stayed unchanged. |
| [#228 JS8 slot errors during cleanup](https://github.com/EdmundLimBoEn/tdigi/pull/228) | `7a47238` | 373 | 309 / 63 / 381 | All six replays retained their expected result. Exit status, stderr and malformed output survive a missing WAV. |
| [#229 Decoded audio offsets](https://github.com/EdmundLimBoEn/tdigi/pull/229) | `7a47238` | 372 | 308 / 63 / 380 | All 30 replays passed. FT8, FT4 and JS8 reject impossible offsets before emitting any part of the slot. |
| [#230 Alpine recipe downloads and reproducible archives](https://github.com/EdmundLimBoEn/tdigi/pull/230) | `7a47238` | 370 | 306 / 63 / 378 | Eight recipe tests and 11 HTTP trials passed on each of two Python versions. Six real abuild trials produced repeatable archives without broken links. Deliberate corruption stopped both builds. |
| [#231 JS8 text qualification](https://github.com/EdmundLimBoEn/tdigi/pull/231) | `7a47238` | 370 | 306 / 63 / 378 | A banner-only helper no longer passes. The real helper pair passed all three IQ tests and returned the reference message in two slots. |
| [#232 KiwiSDR IQ interpolation](https://github.com/EdmundLimBoEn/tdigi/pull/232) | `7a47238` | 380 | 316 / 63 / 388 | Three loopback trials duplicated a call on another dial. Four corrected trials decoded only the real one. Checked 105 rates, 315 changing-rate cases and the final sample at gaps. |
| [#233 Zoomed spectrum CSV](https://github.com/EdmundLimBoEn/tdigi/pull/233) | `7a47238` | 378 | 314 / 63 / 386 | Both FT8 peaks landed in the expected bins. All 35 tone, alias, precision, and malformed-file checks passed. |
| [#234 Listening reports and awards](https://github.com/EdmundLimBoEn/tdigi/pull/234) | `7a47238` | 373 | 308 / 64 / 381 | Confirmed listening reports no longer count as contacts. All 128 ASCII flag values, disk rollback, QRZ replacement and the import notices passed. |
| [#235 Offline jt9 launch check](https://github.com/EdmundLimBoEn/tdigi/pull/235) | `7a47238` | 377 | 313 / 63 / 385 | Real jt9, missing programs, slow help, closed pipes and cancellation. |
| [#236 Offline JS8 helper checks](https://github.com/EdmundLimBoEn/tdigi/pull/236) | `7a47238` | 378 | 314 / 63 / 386 | Real helpers and simulated failures at each stage. Interrupts took 15–25 ms. |
| [#237 Silent rigctld peer](https://github.com/EdmundLimBoEn/tdigi/pull/237) | `7a47238` | 371 | 307 / 63 / 379 | 16 delayed calls and 160 loaded deadline checks passed. The early-close case reports a transport error. |
| [#238 Qt Decode field coverage](https://github.com/EdmundLimBoEn/tdigi/pull/238) | `7a47238` | 371 | 307 / 63 / 379 | 4,642 Qt packets, 241,408 truncated inputs and six isolated parser mutations. |
| [#239 Preserve earlier JS8 frames](https://github.com/EdmundLimBoEn/tdigi/pull/239) | `7a47238` | 374 | 310 / 63 / 382 | Two accepted headers survived forced helper failures. Later orphan frames stayed separate and replay still failed visibly. |
| [#240 JS8-only band retunes](https://github.com/EdmundLimBoEn/tdigi/pull/240) | `7a47238` | 371 | 307 / 63 / 379 | Real JS8 helpers accepted all four speeds through a simulated band change. Mixed FT8 and FT4 plans still needed jt9. |
| [#241 Reporter session boundaries](https://github.com/EdmundLimBoEn/tdigi/pull/241) | `7a47238` | 373 | 308 / 64 / 381 | Stop ends eligibility immediately. Two live FT4 sessions and 16 loopback cycles preserved only valid spots. |
| [#242 Opened receiver readback and retries](https://github.com/EdmundLimBoEn/tdigi/pull/242) | `7a47238` | 386 | 322 / 63 / 394 | Three local receivers exercised 14 connection changes. Virtual IC-7760 and SoapySDR checks compared reports with readback. |
| [#243 CLI receiver fields](https://github.com/EdmundLimBoEn/tdigi/pull/243) | `7a47238` | 372 | 308 / 63 / 380 | Two FT4 dials, four real jt9 decodes and two concurrent loopback receivers. Default output matched byte for byte. |
| [#244 CLI receiver discovery](https://github.com/EdmundLimBoEn/tdigi/pull/244) | `7a47238` | 373 | 309 / 63 / 382 | Three feature configurations, 19 virtual devices, 42 invalid selections and two explicit probes. No hardware, tuning or streaming. |
| [#245 SoapySDR test directory](https://github.com/EdmundLimBoEn/tdigi/pull/245) | `7a47238` | 370 | 306 / 63 / 378 | Reproduced six directory-name failures. Twelve names passed with the fix, including a real broken-library diagnostic. |
| [#246 CLI decoder depth](https://github.com/EdmundLimBoEn/tdigi/pull/246) | `7a47238` | 372 | 308 / 63 / 380 | Traced all three settings through jt9 and exercised FT4 live on virtual SoapySDR. The profile stayed unchanged. |
| [#247 CLI ADIF award status](https://github.com/EdmundLimBoEn/tdigi/pull/247) | `7a47238` | 375 | 311 / 63 / 383 | 11 JS8 metadata checks, 12 loopback labels, real jt9 and VUCC grid trials. Tested the 64 MiB limit and 240 file replacements. |
| [#248 Grouped CW confidence](https://github.com/EdmundLimBoEn/tdigi/pull/248) | `7a47238` | 370 | 306 / 63 / 378 | A weaker fifth character triggered the existing warning on a decoded CQ TEST line. The clean control kept all seven characters unflagged. |
| [#249 CLI CQ filter](https://github.com/EdmundLimBoEn/tdigi/pull/249) | `7a47238` | 371 | 307 / 63 / 379 | Matched the desktop boundary test on 1,112,064 Unicode values. A mixed FT8 and FT4 replay retained two CQ calls from four messages without dropping a slot. |
| [#250 Text across receiver reconnects](https://github.com/EdmundLimBoEn/tdigi/pull/250) | `7a47238` | 370 | 306 / 63 / 378 | Real Morse C and Q decoded on separate connections no longer appear as CQ. All three real-time controller and renderer comparisons passed. |
| [#251 CLI first-heard filter](https://github.com/EdmundLimBoEn/tdigi/pull/251) | `7a47238` | 374 | 310 / 63 / 382 | Four FT8 and FT4 decodes gave two new grids, one DXCC entity and two rows for either. Two receivers shared the expected five of eight messages. |
| [#252 CLI waterfall export](https://github.com/EdmundLimBoEn/tdigi/pull/252) | `7a47238` | 377 | 313 / 63 / 385 | Checked 4,320 bin values independently across 144 rows. All 24 file and cancellation trials passed. |
| [#253 Session-only decoder restoration](https://github.com/EdmundLimBoEn/tdigi/pull/253) | `7a47238` | 379 | 315 / 63 / 387 | 4,244 preset plans worked and 12 conflicts surfaced. Preserved 3,480 existing mode and dial pairs and passed 17 loopback cases. |
| [#254 Mono WAV replay](https://github.com/EdmundLimBoEn/tdigi/pull/254) | `7a47238` | 384 | 320 / 63 / 392 | Real FT4 replay retains valid audio before damaged samples. Tested 594 malformed inputs and 56 alignments. A filter tail at the exact slot boundary still needs #80. |
| [#255 Complete FT4 slots at fractional capture starts](https://github.com/EdmundLimBoEn/tdigi/pull/255) | `7a47238` | 371 | 307 / 63 / 379 | Real jt9 passed 12/12 IQ alignments after 6/12 on main. No false positives or misses among 7,651,320 targeted boundaries. Also checked eight live-gap cases and five monitored band changes. |
| [#256 CLI JSON Lines](https://github.com/EdmundLimBoEn/tdigi/pull/256) | `7a47238` | 380 | 316 / 63 / 388 | Matched default output byte for byte in 16 comparisons. A reconnect produced 12 RTTY characters with the correct RF epochs. Also exercised broken pipes, full disks, DX and simultaneous receivers. |
| [#257 JS8 fragment limits](https://github.com/EdmundLimBoEn/tdigi/pull/257) | `7a47238` | 373 | 309 / 63 / 381 | 129 Turbo slots and 4,096 generated sequences preserved each fragment once at the 128-frame and 4,096-byte limits. |
| [#258 CW event continuity](https://github.com/EdmundLimBoEn/tdigi/pull/258) | `7a47238` | 371 | 307 / 63 / 379 | A full live queue dropped X from CXQ. Both event variants kept C and Q separate with no false CQ highlight. |
| [#259 Portable operating prefixes](https://github.com/EdmundLimBoEn/tdigi/pull/259) | `7a47238` | 371 | 307 / 63 / 379 | 33-call CLI replay recovered 11 Scotland entries and one Spanish entry. All 528,557 independent CTY checks agreed. |
| [#260 ADIF import memory and writes](https://github.com/EdmundLimBoEn/tdigi/pull/260) | `7a47238` | 371 | 307 / 63 / 379 | With 100,000 existing contacts, peak additional heap fell from 41.8 MB to 20.9 MB and write calls from 7,600,095 to 1,778. A failed flush preserved the original file. |
| [#261 Add missing frequencies](https://github.com/EdmundLimBoEn/tdigi/pull/261) | `7a47238` | 370 | 306 / 63 / 378 | The Add button now checks for missing FT8, FT4 or CW rows. All 2,187 combinations and 32 Node tests passed. |
| [#262 CW across receivers](https://github.com/EdmundLimBoEn/tdigi/pull/262) | `7a47238` | 371 | 307 / 63 / 379 | Two loopback receivers retained one copy of X without splicing C and QR. The 100 Hz control retained all five events. |
| [#263 Adjacent call digits](https://github.com/EdmundLimBoEn/tdigi/pull/263) | `7a47238` | 371 | 307 / 63 / 379 | All 370 cases agreed with ft8code and ft4code. The rebuilt bundled jt9 passed four waveform round trips and both CTest checks. |
| [#264 Stray settings fields](https://github.com/EdmundLimBoEn/tdigi/pull/264) | `7a47238` | 373 | 309 / 63 / 381 | Rejected 18 malformed YAML profiles and extra PTT fields in desktop JSON. Both valid controls decoded and no profile was rewritten. |
| [#265 Desktop sending callsign](https://github.com/EdmundLimBoEn/tdigi/pull/265) | `7a47238` | 372 | 307 / 64 / 380 | Checked 476,576 sender positions and 28 desktop cases. A recipient match cannot authorize a different sender. |
| [#266 Local Cargo tests](https://github.com/EdmundLimBoEn/tdigi/pull/266) | `7a47238` | 370 | 306 / 63 / 378 | Two shared-output checkouts ran the wrong test twice. Isolated outputs fixed all four runs. Both core profiles passed the same 296 tests. |
| [#267 Free text and PSK Reporter](https://github.com/EdmundLimBoEn/tdigi/pull/267) | `7a47238` | 372 | 308 / 63 / 380 | Loopback rejected false QSY2M and Q1A spots. All 90 intact FT8/FT4 exchanges and 15,381 sender checks passed. |
| [#268 Standard transmit message fidelity](https://github.com/EdmundLimBoEn/tdigi/pull/268) | `7a47238` | 373 | 309 / 63 / 381 | All 980 discrepancies in 36,204 packer comparisons resolved. Both jt9 decoders recovered all 22 valid signals. |
| [#269 ADIF contacts outside DXCC](https://github.com/EdmundLimBoEn/tdigi/pull/269) | `7a47238` | 371 | 307 / 63 / 379 | Saved and reloaded explicit DXCC zero without assigning a country. Checked 192 spellings and nine malformed contacts. |
| [#270 Dual Watch import](https://github.com/EdmundLimBoEn/tdigi/pull/270) | `7a47238` | 372 | 306 / 65 / 380 | 1,536 single and paired profiles. Rejected imports preserve the saved receiver and revision. |
| [#271 Reject silent transmit audio](https://github.com/EdmundLimBoEn/tdigi/pull/271) | `7a47238` | 372 | 308 / 63 / 380 | Six all-zero PCM waveforms stopped before PTT. Eight nonzero FT8 and FT4 controls retained every sample. |
| [#272 Offline CLI award lookup](https://github.com/EdmundLimBoEn/tdigi/pull/272) | `7a47238` | 379 | 315 / 63 / 387 | All eight DXCC flags matched saved contacts across 81 requests, seven modes and a 100,000-contact logbook. |
| [#273 Verified QSL imports](https://github.com/EdmundLimBoEn/tdigi/pull/273) | `7a47238` | 371 | 307 / 63 / 379 | Verified a 1,000-contact save and reload across card, LoTW and DCL fields. Only the expected 784 confirmed. |
| [#274 Missing SoapySDR on macOS](https://github.com/EdmundLimBoEn/tdigi/pull/274) | `7a47238` | 370 | 306 / 63 / 378 | Exercised nine absent-library paths on Linux. The picker recovered and saved an rtl_tcp selection. Native macOS check added. |
| [#275 Stop during playback discovery](https://github.com/EdmundLimBoEn/tdigi/pull/275) | `7a47238` | 372 | 306 / 65 / 380 | Held the ALSA list during real Apply and Reload. Stop took 35–36 µs, idle took 10–47 ms, and 300 overlap trials preserved the output. |
| [#276 Responsive desktop award imports](https://github.com/EdmundLimBoEn/tdigi/pull/276) | `7a47238` | 374 | 306 / 67 / 382 | Both accepted imports survived all 24 close and exit trials. Stop returned in 1–16 ms during a held save. |
| [#278 ADIF custom fields and line breaks](https://github.com/EdmundLimBoEn/tdigi/pull/278) | `7a47238` | 373 | 309 / 63 / 381 | 1,536 field names, 7,700 line endings and 5,200 typed values checked against contact and confirmation boundaries. |
| [#279 DXCC distance and direction](https://github.com/EdmundLimBoEn/tdigi/pull/279) | `7a47238` | 372 | 308 / 63 / 380 | 310,176 grid pairs agreed with the independent check. Real FT4 and FT8 replays retained distance and genuine northbound directions. |
| [#280 Linux ALSA test launchers](https://github.com/EdmundLimBoEn/tdigi/pull/280) | `4942bdea` | 622 | 490 / 132 / 630 | Verified both launchers and their four child tests with isolated Linux sound devices. Compared test selection under Linux and Windows attributes. The portable playback test stays enabled on both. |
| [#281 Last sound-card dial after Stop](https://github.com/EdmundLimBoEn/tdigi/pull/281) | `4942bdea` | 622 | 490 / 132 / 630 | 26 incorrect results in 54 desktop scenarios on main, zero after the fix. All 85 Node tests passed. Used simulated receiver snapshots and a DOM fixture. |
| [#282 Latest CAT transition during capture](https://github.com/EdmundLimBoEn/tdigi/pull/282) | `4942bdea` | 626 | 494 / 132 / 634 | Five rigctld loopback scenarios reproduced three lost transitions and passed 100 repeated checks after the fix. Includes a mode error and a return to the original dial. |

## Progress

- **16 Dec, planning.** Read the contributor guide, product and radio notes,
  CI workflows and open change lists. The checkout has no project AGENTS.md.
  Available disk space was 45 GiB. The baseline debug workspace passed
  370 tests (18 ignored) and the desktop passed 29 JavaScript tests. The
  release builds passed 306 tests without the desktop, 63 desktop tests
  with the custom protocol, and 378 workspace tests with SoapySDR enabled.
  Formatting, strict Clippy, dependency notices and the fetch test passed.
- **16 Dec, IC-705 scope.** The existing model entry lacks a default address.
  [Icom's reference](https://www.icomeurope.com/wp-content/uploads/2020/08/IC-705_ENG_CI-V_1_20200721.pdf)
  describes relative VFO selection and one data flag. Use a separate CAT
  adapter and share the CI-V bus. No new PTT provider or sample source.
  The simulated wire exercised fragmented frames, echoes, rejection,
  corrupt BCD, collision and timeout recovery. No physical IC-705 tested.
- **16 Dec, load reproduction.** On unmodified main, three concurrent debug
  copies of the stalled-worker test sharing one CPU with two busy processes
  failed in both rounds (6/6). The FT8 callback hit a closed gate at
  `session.rs:2396` after 53–66 seconds. The gate times out 30 seconds
  after worker launch, including all preceding signal processing.
- **16 Dec, instrumentation.** In one loaded run, the gate expired at
  30.003 seconds, after 108,000 of 192,000 samples. The FT8 callback
  arrived at 50.601 seconds. The test now watches capture progress and
  keeps the worker stalled until the expected FT8 decode arrives. The
  same six loaded runs passed. Production session behavior is unchanged.
- **16 Dec, build isolation.** Discarded a repeat stress batch after
  checking the test list showed Cargo had reused another checkout's
  executable. Rebuilt, checked and copied the binary before repeating
  the experiment. Each concurrently tested checkout now gets its own
  target directory under the shared cache.
- **16 Dec, rigctld.** A local server answering each command in 250 ms
  returned a successful state after 1.25 s on main despite a 400 ms
  timeout. A common deadline now bounds multi-command operations. The
  slow server, reconnect and real Hamlib dummy tests passed.
- **16 Dec, rtl_tcp.** On main, a trickle of bytes kept the CLI running
  beyond 6.6 s during the header, settling and live reads. With a fixed
  five-second budget for each stage, all three loopback cases stopped in
  5.04–5.27 s. All 14 source tests passed.
- **16 Dec, missing audio callbacks.** A held-open channel reproduced an
  indefinite wait. With a five-second inactivity limit a real block of
  silent samples is accepted, then the decode source returns a typed
  timeout if no more samples arrive. All four focused tests passed.
- **16 Dec, CLI parity.** The mixed-mode fixture delivered all four real
  jt9 decodes over UDP with the correct per-slice dials and off-air flags.
  Both clients closed on process exit. The CLI requires an explicit
  destination and leaves local station details out of outgoing status.
- **16 Dec, Apple Silicon CI on #52.** The
  [first run](https://github.com/EdmundLimBoEn/tdigi/actions/runs/49796525308/job/153417321932)
  failed in the existing loopback panic-cleanup test at
  `transmit/controller.rs:895`. The branch did not change this path.
  Pausing just that test process for 250 ms after the watchdog started
  reproduced the same assertion on Linux. The start window can expire
  before the intended audio panic. The job passed on a single re-run of
  unchanged commit `fdd48e3`. All ten GitHub jobs passed by 13:13 UTC.
  The loopback test fix is independent of the IC-705 branch.
- **16 Dec, shared capture check.** The heavily loaded rtl_tcp verification
  also exposed a total-duration timeout while a spectrum observer was held.
  Three out of three runs on one busy CPU reproduced it. The worker branch
  now shares a test-only progress gate with both held-observer tests.
  The file-observer and stalled-worker cases each passed 6/6 loaded runs.
  The stalled worker passed another 4/4 serial runs. The original 10 s and
  30 s limits now apply between signs of progress.
- **16 Dec, ADIF.** The input parser and award store both accepted invalid
  UTC values. A shared check preserves minute or second precision and
  enforces the [ADIF date and time ranges](https://www.adif.org/316/ADIF_316.htm).
  All 13 focused tests passed, including 2,000 input mutations and an
  atomic replacement check. A separate Python oracle agreed on 15,442
  cases. This does not change #46's frequency-to-band conversion.
- **16 Dec, CLI live check.** The loopback rtl_tcp session emitted a
  heartbeat and FT8 status at 14,074,000 Hz. After Ctrl-C it sent Close
  and exited successfully. The local grid was absent from the datagrams.
- **16 Dec, loopback timing.** The focused controller tests now keep the
  scheduled start stable while the real watchdog still runs. A distinct
  test advances past the late-start cutoff after the mock keys and checks
  that no audio gets through. All 15 tests passed, including the panic
  path in 100 loaded runs. An attempted repeat of the external pause on
  the new test missed the much shorter watchdog lifetime.
- **16 Dec, KiwiSDR load.** The lower-priority rtl_tcp verification exposed
  three failures in tests unchanged from main. Two were the capture timers
  above. The third was a mock server outpacing debug DSP, filling the TCP
  buffer and disconnecting a healthy sibling. Reproduced twice on one CPU.
  Limiting outstanding IQ with WebSocket Ping/Pong passed all nine related
  tests and 4/4 loaded reconnect runs. Holding the status consumer until
  the actual retry also passed 4/4 loaded runs. The changes are test-only.
  Repeating rtl_tcp verification with normal scheduling, separately.
- **16 Dec, USB filter.** Compared the original ring buffer with several
  ways of doing the same convolution. Applying one tap across a block
  preserved accumulation order and matched direct convolution at 2,000
  samples. Output lengths, indices and hashes matched on 49 short and
  irregular inputs in each build. In the isolated, optimized slice harness
  the median CPU time over five runs fell from 1,302 to 151 ms at 12 kHz
  and from 824 to 212 ms at 240 kHz. These measurements cover the slice
  alone.
- **16 Dec, release stress.** On the final worker commit the 30 serial
  release runs took 35.57 s and all 50 loaded runs passed in 89.37 s.
  The loaded runs used three concurrent instances competing on one CPU
  with two busy processes. No retries or longer timeouts were needed.
- **16 Dec, contact logging.** A valid local timestamp at the end of 9999
  crossed into year 10000 in UTC. Contact validation accepted it and three
  WSJT-X output paths panicked. Reproduced all four failures with focused
  tests. Check the UTC range before queuing a contact and guard the wire
  encoders separately. This work stays independent of the CLI UDP branch.
  The 25 protocol tests passed. A separate calendar oracle agreed on
  17,274 cases covering every minute offset from −23:59 to +23:59.
- **16 Dec, CLI audio.** The standalone binary had no way to enable audio
  input or list the IDs used by the desktop. Exercised device discovery
  and format inspection on ALSA, then checked frequency mismatch, matching
  capture and Ctrl-C with the CI-V simulator and a paced stereo FIFO.
  Bursting a buffer into the unpaced ALSA null device produced one-frame
  callbacks that overran the capture queue. The paced check exercises the
  control path only. Leaving callback changes separate from discovery and
  from #29's multi-channel audio work.
- **16 Dec, replay boundaries.** A recording that crossed the end of year
  9999 panicked in the CW decoder. Extending the same input left capture
  waiting past 25 seconds. A local year 0000 timestamp with a positive
  offset also panicked when the CLI printed a negative UTC year. Check the
  first and last sample in UTC, including files that grow after open.
  All 15 source tests passed. The CLI rejected both invalid recordings
  before emitting output and still decoded a normal `SOS SOS` signal.
- **16 Dec, session shutdown.** Separate from timestamp validation, the
  session now cancels peers during unwinding before scoped joins can
  deadlock. Without the guards, panic tests for capture, the subscriber
  and the spectrum observer needed external cancellation. All three
  passed 30 consecutive rounds sharing a busy CPU. The long CW recording
  on this branch still triggered the decoder panic and now returned the
  existing worker error without hanging.
- **16 Dec, verification.** The rtl_tcp branch passed all 371 debug tests
  on the normal scheduler. The [Apple Silicon job for #54](https://github.com/EdmundLimBoEn/tdigi/actions/runs/49806098448/job/153450505460)
  hit four HTTP 503 responses downloading the WSJT-X source. Requested
  one rerun on the unchanged commit. No CI configuration changed.
  That job passed on the rerun.
- **16 Dec, CLI UDP.** With `sendto` forced to return ENOBUFS, the CLI
  reported all three local send errors and exited 1. The same replay with
  UDP disabled opened no datagram socket and exited 0. External logging
  programs and multicast still need real network testing.
- **16 Dec, loopback reproduction.** Delaying thread creation by 250 ms
  under `strace` reproduced the original Apple assertion on Linux in 10/10
  trials. The revised test reached the intended panic and checked cleanup
  in all ten runs with the same delay.
- **16 Dec, decoder records.** The CLI published all four corrupted
  candidate or completion records as valid FT8. The same trimming bug
  affected JS8. With a shared check, 6,208 byte mutations across FT8/FT4
  records and the focused JS8 cases passed. The CLI still accepted clean
  CRLF output and rejected the four corruptions. Built the pinned JS8
  helper locally for additional generated-IQ checks.
- **16 Dec, audio shutdown.** The initial callback timeout passed the
  workspace checks, but a native ALSA stream left the CLI hung after the
  timeout. A blocked FIFO read kept the device thread from joining until
  another buffer arrived. #57 now waits up to one second for the native
  stream to close. The device and thread can outlive the session if the
  driver never returns. The paced virtual input closed and reopened
  successfully. All five focused tests and a fresh workspace run passed.
- **16 Dec, rtl_tcp cancellation.** Even with bounded reads, Ctrl-C took
  4.986 s during a pending TCP connection. Sharing the Kiwi connector
  brought that down to 5 ms on a saturated loopback listener. A blocked
  resolver test also verifies that a late lookup cannot start a connection
  after cancellation. All 31 focused tests passed.
- **16 Dec, USB slice limits.** With a dial near the largest signed RF
  value the top of the USB passband overflowed. Debug panicked and release
  silently wrapped. Validating both edges before capture passed 37 fixed
  boundary cases and 512 seeded CLI cases. Release recheck still due.
- **16 Dec, CLI bands.** Checked 29 default dials over 10 bands. A local
  rtl_tcp peer received the correct tuning commands on all 10 bands plus
  a 240 kHz input with FT4 disabled. A Region 2 profile used its saved
  FT8 override and regional FT4 dial without changing the file.
- **16 Dec, CLI pipes.** A reader that stopped after the first Morse
  character made the CLI panic and exit 101. A full output device and
  closed stderr also reproduced the panic. Two regression tests fail
  before the fix. Investigating clean cancellation and error reporting.
- **16 Dec, GitHub.** All ten checks passed for #52, #53 and #54. Started
  parallel reviews of receiver, decoder, parser and CLI behavior alongside
  the remaining builds.
- **16 Dec, review findings.** The simulated IC-705 accepted a stale
  frequency reply after an idle collision. The follow-up to #52 also
  invalidates idle connections on a hard read error. A normal quiet poll
  leaves the connection usable. Thirty focused tests passed and a fresh
  workspace run is underway before updating the PR.
- **16 Dec, KiwiSDR and CLI.** A 40 m preset on a narrow receiver could
  exclude FT4 while tuning to a hidden FT8 dial. Filtering before tuning
  now selects 7,047,500 Hz with either saved visibility or CLI flags.
  Separately, a local WebSocket sent one block and then only empty IQ
  frames. Main still needed Ctrl-C after 24 seconds. The fix reported
  inactivity after 20.01 seconds despite 79 such frames. The focused
  receiver tests passed 17 cases, with one packaged test ignored.
- **16 Dec, session shutdown.** A fourth reproduction stranded the
  multi-Kiwi retry loop after a subscriber panic. The shared cancellation
  guard now covers those workers. All four cases passed 30 rounds on a
  busy CPU. The CLI kept decoding with closed stderr. Broken stdout
  and a full output device stopped a one-hour sparse replay early with
  exit codes 0 and 1 respectively.
- **16 Dec, USB filtering.** Two real FT4 messages and the entire CLI
  output matched on all five paired runs per rate. Median process CPU
  fell from 1.49 s to 0.96 s at 12 kHz and 1.53 s to 1.13 s at 240 kHz.
  Five additional generated-IQ tests passed for Olivia, RTTY and JS8.
- **16 Dec, import boundaries.** A missing ADIF end-of-record tag allowed
  the next call to inherit the previous station's confirmation. Two new
  regressions failed before the fix and passed afterward. A standalone
  check exercised 2,560 field combinations and proved that four damaged
  imports left the saved contacts unchanged.
- **16 Dec, parallel investigations.** Independent implementations are
  exercising JS8 fragment recovery, interruptible JS8 setup, SoapySDR
  discovery and per-session decoder depth. The JS8 worker lost two
  accepted headers when later slots failed. Staged assembly preserved
  both headers without publishing the failed slot. The SoapySDR test
  module reported 19 receivers without activating a stream.
- **16 Dec, CLI discovery.** An audio host scan failure produced the
  same empty list as a successful search. A local CPAL fault injection
  now gives exit 1 and an error. With the unmodified backend, a paced
  virtual stereo input passed the frequency and shutdown checks.
  Nine invalid SoapySDR requests opened no device. The live CW decoder
  also shut down cleanly after a pipe closed on a local KiwiSDR stream.
- **16 Dec, GitHub.** All ten checks passed for #55, #56 and #57. The
  verification queue includes a boundary case where framing the last
  valid FT8 slot advances the clock into year 10000, and the ADIF
  convention for a station outside any DXCC entity.
- **16 Dec, KiwiSDR fixture.** The test peer filled the TCP send buffer
  on a healthy receiver while debug signal processing fell behind.
  Waiting for a matching Pong every two frames keeps the test from
  inventing a second disconnect. Socket timeouts and production code
  are unchanged.
- **16 Dec, valid boundaries.** The CLI delivered the final complete
  FT8 slot of year 9999 after deferring the next timestamp conversion.
  The award store preserved 192 confirmed records with explicit
  [ADIF DXCC code zero](https://www.adif.org/318/ADIF_318.htm) outside
  all entities. It rejects a conflicting duplicate and preserves
  prefix inference for records that omit the code.
- **16 Dec, follow-up reviews.** Reproduced exit 101 during audio host
  initialization with a malformed ALSA configuration. The earlier
  enumeration check could never see this failure. An explicitly empty
  SoapySDR serial also acted like an omitted selector. Added regression
  checks for both. A separate review found that KiwiSDR preset selection
  can probe JS8 before the session's cancellation token exists.
- **16 Dec, IC-705 follow-up.** Updated #52 to `26a37c1` after rerunning
  the full suite, including the documented serial example. The original
  head had ten passing GitHub checks. Two TCP peers sent a stale reply
  after an idle collision, first alone and then inside a partial frame.
  The client refused a new read without sending another command.
  #58 also passed all ten GitHub checks.
- **16 Dec, JS8.** Three cancelled KiwiSDR preset loads on main each
  left the helper and scratch directory behind. Ctrl-C now covers
  preset loading and session setup. Twenty-seven trials across replay,
  rtl_tcp and saved KiwiSDR profiles exited cleanly in 3–31 ms, with
  no helper or scratch directory left. The single-receiver CLI now
  distinguishes incomplete messages on stderr while preserving stdout.
- **16 Dec, receiver discovery.** The malformed ALSA fixture now
  produced a command error on both operations. The virtual SoapySDR
  plugin reported 19 receivers. Ten invalid selectors opened none,
  including an explicitly empty serial number.
- **16 Dec, reporting.** An offset could push a locally valid logged
  contact into year 10000 on the wire. #62 checks UTC at both ends of
  a contact. Four regressions failed before the fix. #59 and #61 passed
  all ten GitHub checks.
- **16 Dec, session shutdown.** Four independent panic paths stranded
  peers in scoped joins. #63 cancels the other workers during unwinding.
  A replay near year 10000 exposed both a calendar bug and the hang.
  The input validation and final valid slot have a separate branch.
- **16 Dec, desktop imports.** Replay discarded the saved decoder path
  and left the previous UDP output active. Both failures reproduced.
  The candidate retained the local fallback, closed the old listener
  and decoded four FT8/FT4 messages without sending to the imported
  endpoint. The profile stayed byte-identical.
- **16 Dec, UDP congestion.** Delaying one send and queuing 1,100
  decodes let the worker ignore a disable or target change. Starting
  capture with output off also marked later live reports as off-air.
  A candidate passed the loopback load checks. A further test is needed
  for a station change just before ending a two-slice session. #55 moves
  this worker into core, so the two branches will need reconciliation.
- **16 Dec, receive audio.** #64 adds the optional CLI audio-input
  feature. The scanner keeps empty results separate from host errors.
  A private CPAL copy injected an enumeration failure. An invalid ALSA
  configuration also failed cleanly on the original dependency. The null
  input can overrun capture with unpaced writes, so the live check uses
  a paced FIFO and makes no throughput claim. #60 passed ten GitHub checks.
- **16 Dec, queue and playback.** Changing the station grid and ending
  a two-slice session could misattribute a queued FT4 contact. The new
  test checks both wire messages and the original slice ID. Four queue
  tests passed 100 times each on a single CPU. A separate monitor fix
  kept the same speaker error visible across two RF gaps and delivered
  PCM on the next listening request in 50 loaded runs.
- **16 Dec, speaker output.** A 64 ms replay delivered 1,200 of 3,072
  frames. The proposed tail drain delivered all 3,072 in order. A
  separate ALSA FIFO experiment showed that shutdown could wait on a
  blocked device even after the normal 100 ms drain interval.
- **16 Dec, ADIF import.** Older logs marked verified with `V` imported
  as unconfirmed. The proposed fix agreed with all 1,000 combinations
  of the three supported confirmation fields after saving and reloading.
- **16 Dec, replay and decoding.** #65 checks the last sample even if
  the file grows. #66 shares the picker policy with desktop replay.
  The previous broadcaster could stay enabled despite an unchecked
  setting. Handling a saturated send queue is a separate change. #67
  validates printable characters in candidate and completion lines
  before trimming. #52, #62 and #63 passed all ten GitHub checks.
- **16 Dec, receiver retries.** A slow handshake used up part of the
  30 seconds required for a stable stream. Two local peers reproduced
  this and the proposed fix retained the higher delay. KiwiSDR and
  Web-888 send a valued inactivity notice, already handled. Upstream
  code also showed repeated daily-limit attempts can trigger a block.
  Stop only the affected receiver on an explicit limit or operator kick.
- **16 Dec, saved Band plans.** Local JS8 profile trials selected four
  speeds with distinct slice names. Deferred the other text profiles
  because monitored text delivery can panic on main. #32 and #44
  already work in that area. No changes to their branches.
- **16 Dec, output shutdown.** #68 limits the wait after silencing the
  queue. A stuck driver can still hold its device. I tested a local
  FIFO and a null sink without opening a physical speaker. #64 passed
  all ten GitHub checks after an unchanged rerun of the Ubuntu smoke
  job. Its first attempt hit package mirror HTTP 404s before startup.
- **16 Dec, KiwiSDR.** Both mock receivers saw repeated attempts on main
  after refusing access. The change made one attempt per receiver and
  stopped with an error. A surviving peer delivered 46 IQ packets until
  cancellation. Five regressions passed 60 times under load in total.
  A second experiment found decoder shutdown could count towards retry
  stability even after excluding setup. A 19 s stream became a 32 s
  session with a deliberately blocked helper. Retesting the endpoint.
- **16 Dec, reporting.** The original controller accepted a stale enabled
  profile after an invalid opt-out and sent a 200-byte packet on loopback.
  The proposed revision check rejected that edit and the listener stayed
  silent. A failed save can still leave older settings on disk. The
  dedicated revoke path passed the restart check. Public reporting was
  never used. A separate core test covers events received after Stop.
- **16 Dec, band selection.** Disabling the only secondary mode could
  block the primary receiver. The two-peer CLI test now sees one primary
  connection and none to the disabled receiver. Hidden settings can
  also be lost on save. Checking explicit imports and saved KiwiSDR
  profiles on separate branches.
- **16 Dec, UDP.** #69 changes both files that #55 moves into core.
  When combining them, retain the control queue and listener generation
  from #69 and the CLI drain completion from #55. Both PRs start on main.
- **16 Dec, receiver timing.** With a 19 s FT4 stream and the helper
  blocked until 32 s, the retry interval was 2.127 s when it counted
  decoder shutdown. Measuring until capture ended produced 4.145 s.
  A separate CW test decoded a C one hour early after a band change.
  It now follows the new UTC origin in both directions, with 12 of 12
  runs passing under CPU contention.
- **16 Dec, blocked SoapySDR flag.** A native test receiver set
  [END_ABRUPT](https://github.com/pothosware/SoapySDR/blob/master/include/SoapySDR/Constants.h)
  on a valid second 3,001-sample read. Instead of a gap and index zero,
  TDIGI continued at indices 6,002 and 9,003. The pinned
  [Rust stream API](https://docs.rs/soapysdr/0.5.1/soapysdr/struct.RxStream.html)
  hides the returned flags. Avoided relying on a private memory layout
  or replacing the binding. Negative overflow results remain handled.
- **16 Dec, parallel review.** Found two further cases before opening
  settings PRs. A corrected opt-out can retry with a stale revision
  after field validation fails. A hidden KiwiSDR receiver can block
  a band with its working frequency disabled. Testing both cases.
- **16 Dec, verification.** All ten GitHub checks passed on #65–67.
  Ubuntu smoke on #66 hit the same Python package 404 as #64. The
  unchanged rerun passed. In an isolated signed APT repository the
  proposed refresh recovered when a replacement package appeared. It
  still failed on a persistent 404, either index update failing, a bad
  signature, invalid package data and an installer error. Docker access
  is unavailable here. The local test installed only a marker under
  a temporary root and left all 15 required packages unchanged.
- **16 Dec, draft recovery.** The initially stale opt-out retry now
  saves the corrected grid and antenna, without re-enabling consent.
  An old enabled draft still fails after two retries. A failed write
  may leave earlier consent on disk. The new frontend test runs with
  in-memory form controls. No visual changes.
- **16 Dec, integration.** Moved several ADIF regressions and the CLI
  receiver documentation to avoid conflicting insertions. #67 and
  #70 need both `check_decoder_record` and `Cancelled` in the JS8
  imports when combined. The CLI catalog listed five drivers without
  loading a receiver module. Scanning the test module found 19 devices.
- **16 Dec, decode gaps.** Real jt9 returned four messages for 15 seconds
  of simultaneous FT8 and FT4. Reporting a gap at the very end left just
  the first FT4 message. Testing the USB filter drain at this boundary,
  with a one-sample-short control. Two additional checks cover shrinking
  IQ files and reader cleanup after a decoder process exits.
- **16 Dec, RF range.** Kept the checked dial and upper transition
  together in the capture state. The tuner can still select the final
  valid interval. This was tested with file replay and simulated tuning,
  without hardware.
- **16 Dec, short replay audio.** The drain keeps the 100 ms limit and
  respects cancellation. A stalled device can still lose queued audio.
  The replay test fixture in #73 overlaps #68. Keep both sets of tests
  and remove the obsolete `stream_thread` field when combining. All ten
  GitHub checks passed on #68, #69 and #70. Checks on #71–73 are pending.
- **16 Dec, recorded and live input.** A 15-second capture ending in a
  gap now yields the same four real jt9 messages as normal EOF. Removing
  one sample still drops unfinished slots. Truncating either IQ format
  at a whole-sample boundary now fails through the CLI. A PTY and
  virtual ALSA device confirmed that unchanged IC-7760 dials can hide
  a switch to LSB. The mode check caught the switch on Main and Sub.
  No hardware was connected.
- **16 Dec, helper lifetimes.** A loopback FT4 receiver and a wrapper
  retaining both output writers left ten reader threads behind after
  five failures. Nonblocking Unix reads held steady at four total
  threads and four descriptors. Stress exposed a test race during
  parallel process creation. Resolving that before full verification.
- **16 Dec, access limits.** Compared the sender code from both
  KiwiSDR and Web-888 with local WebSocket peers. A daily IP limit
  or an operator kick ends that receiver's session. Other transient
  failures still back off. The CLI printed neither a client address
  nor the private kick payload. No public receivers were used.
- **16 Dec, parallel stress.** A new Unix pipe test exposed short-lived
  writer inheritance during unrelated forks. It failed 8 of 25 parallel
  runs and none of 25 serial runs. Isolating the test's descriptors
  yielded 25/25 serial and 45/45 parallel passes. On #71 Apple Silicon
  saw an empty command during KiwiSDR negotiation. Reproduced with 100
  loopback Close frames on main. #61 correctly distinguished all 100
  from 100 genuine empty messages. Reran the unchanged job on #71.
- **16 Dec, input validation.** Two finite, maximum CF32 components
  triggered a resampler panic and a hang. The proposed 2⁴⁰ limit leaves
  room for the FFT and squared power. All 4,096 exponent, sign and
  component cases passed. Normal and unscaled recordings still decoded
  the same CW text. Portable DX lookup passed 12,480 positional checks.
  Malformed settings previously lost unknown fields on four variants.
  The stricter parser rejected them and left the saved files alone.
- **16 Dec, [#75](https://github.com/EdmundLimBoEn/tdigi/pull/75).** Ubuntu
  smoke setup hit a superseded Python 3.12 package on #64 and #66.
  Both passed unchanged on rerun. #71 passed its Apple Silicon rerun,
  then saw the same Ubuntu 404. Requested a rerun of that failed job.
  Added one cache-bypassing index refresh after a failed download.
  The package list and all smoke checks are intact. Bad signatures,
  corrupt bytes, failed indexes and lasting outages failed locally.
- **16 Dec, audio timing.** A 1.85-second break in a local ALSA FIFO
  appeared in both CPAL timestamps. The CLI now reports an interruption.
  A 250 ms pause and continuous input both ran until cancellation.
  Delayed callbacks alone did not interrupt contiguous stereo input.
  Drivers can conceal discontinuities or supply unknown timestamps.
- **16 Dec, [#76](https://github.com/EdmundLimBoEn/tdigi/pull/76).**
  Receiver edits used the active slices as the new saved list.
  Update only the first visible offset and keep the saved source.
  An intermediate fix still lost a hidden secondary KiwiSDR.
  Repeated the save and restore checks with both receiver types.
  This protects explicit plans. Band presets have a separate path.
- **16 Dec, [#77](https://github.com/EdmundLimBoEn/tdigi/pull/77).**
  Time from Connected to the first capture-end event. Five seconds
  of setup followed by streams of 0, 29 and 30 seconds gave test
  delays of 150, 300 and 150 ms. Timing the whole operation reset
  all three to 150 ms. A separate FT4 trial ruled out extra uptime
  from waiting on a decoder. No real receiver was contacted.
- **16 Dec, CLI parity.** Replayed real FT4, default FT8, CW and all
  four JS8 speeds using the new mode flag. A local RTL-TCP stream
  decoded CQ TEST in CW. Traced local serial discovery with simulated
  devices and confirmed it only read directory entries. Preserved
  mobile callsigns without assigning them a country. These changes
  are queued for full verification.
- **16 Dec, package mirrors.** #71 and #72 passed all ten hosted
  checks. #73 had an Ubuntu index size mismatch before the
  install step. Reran that job unchanged. This failure occurred one
  step earlier than the superseded package URLs covered by #75.
- **16 Dec, [#78](https://github.com/EdmundLimBoEn/tdigi/pull/78).**
  Use the full saved receiver list when changing bands. A hidden
  secondary keeps its focus when 40 m CW is disabled or 160 m lacks
  an FT4 working frequency. The desktop restored the secondary URL
  and CW at 7.0293 MHz. Retain #70’s cancellable availability check
  when combining the changes in the settings resolver.
- **16 Dec, Ubuntu.** #74 passed all ten hosted checks. #73 passed
  the previously failing index read but then hit a Python package
  404. Reran the failed job. An equivalent 20-byte short index on
  a signed local mirror failed with exit 100 on the first #75
  revision. The follow-up recovered when the index became consistent.
  Permanent cases still failed, including bad signatures and payloads.
- **16 Dec, logbook.** Loopback QRZ replies offering 251 contacts
  and returning 250 were accepted. A short list of confirmation IDs
  was also accepted. Both can replace a good cache with incomplete
  data. Checking page totals and stale desktop writes independently.
- **16 Dec, [#79](https://github.com/EdmundLimBoEn/tdigi/pull/79).**
  Two maximum finite I samples were enough to panic the resampler
  and stall the CLI. Enforce a shared 2⁴⁰ component bound before
  filtering and leave room for unscaled ADC values. SoapySDR treats
  these samples like other corrupt input. #63 covers unwinding
  independently.
- **16 Dec, [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80).**
  An overflow on a slot boundary could discard the final audio still
  in the USB filter. Finish only captured time in the old RF epoch.
  The 15-second replay and simulated live receiver recovered all
  four expected messages, with no duplicates or invented audio.
- **16 Dec, hosted checks.** #73 and the first revision of #75 passed
  all ten checks. The earlier index failure still warrants the signed
  mirror regression on #75.
- **16 Dec, independent writers.** Clearing QRZ from a stale desktop
  erased another session’s ADIF import. It also replaced an unreadable
  snapshot. Exercise both writers against disposable files. A separate
  issue concerns a QRZ fetch that finishes after another instance
  changed or removed the key. No real credential or logbook used.
- **16 Dec, device readback.** A virtual SoapySDR fixture changed
  rate or centre during activation. All four startup and retune
  variants reported the requested values as verified. Check again
  after activation before accepting samples.
- **16 Dec, [#75 follow-up](https://github.com/EdmundLimBoEn/tdigi/pull/75).**
  Pushed `f6d0441` after a second full verification. A signed mirror
  first served 635 of 655 bytes. The new revision recovered if the
  next index was complete and failed with exit 100 if still short.
  All ten mirror cases behaved as expected, including bad signatures,
  corrupt packages and a failing installer. Local Docker remains
  unavailable. #77 passed all ten hosted checks.
- **16 Dec, award and QRZ checks.** Four test processes shared one
  disposable award cache. All 32 successful imports persisted and 48
  competing imports returned errors. A distinct QRZ lock covers key
  changes, downloads and the separate timestamp. Seven two-process
  trials and both isolated Linux keyring tests passed. The QRZ lock
  covers cooperating writers in the same app data directory. The
  cache and timestamp still cannot be committed atomically together.
- **16 Dec, active radio checks.** The native SoapySDR fixture rejected
  four settings changes before reading IQ. The live CLI refused all 18
  faulty readbacks and stopped normally on a stable stream. Cached
  values in the driver can still hide physical changes.
- **16 Dec, UDP and desktop checks.** A second WSJT-X client ID sent
  Status before its initial Heartbeat. The new ordering passed 60
  loopback repetitions under load. On a mixed feed, a pending FT8
  award result was superseded by text-only updates. The 301 requests
  became one and the result stayed visible.
- **16 Dec, [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81).** The
  built-in list is available offline. Filter disabled modes before
  checking bandwidth or choosing the narrow KiwiSDR centre. Tested
  10 m at 240 kHz and a single active 40 m receiver with two saved
  endpoints. Custom working rows still depend on core decoder support.
- **16 Dec, [#82](https://github.com/EdmundLimBoEn/tdigi/pull/82).** Track
  the outstanding count separately for contacts and confirmations.
  The old client accepted 250 records after the server promised 251.
  Concurrent deletions may require a fresh sync. QRZ has no snapshot
  across requests. Only synthetic logbooks and a local server were used.
- **16 Dec, JS8 and award lookups.** A free-text message resembling
  a contact got a confirmed award in the first CLI draft. The sender
  now has to come from reliable JS8 metadata. Confirmed, senderless
  and low-confidence frames passed together in a JS8Turbo replay.
  For 100,000 synthetic US contacts, the median time for 500 award
  lookups fell from 259 to 65 ms across 11 alternating pairs. This
  excludes index building and display time.
- **16 Dec, [#83](https://github.com/EdmundLimBoEn/tdigi/pull/83).**
  AF decodes assume positive offsets from the dial. Verify the selected
  receiver’s sideband as well as frequency, sharing the two-second
  deadline. The check reads the radio without changing its mode. When
  combining with #52 keep the deadline on the shared CI-V bus. This
  used a pseudo-terminal and an ALSA FIFO. Routing on a real radio
  remains unverified.
- **16 Dec, hosted checks.** All ten checks passed on #78 and #79.
  The Ubuntu mirror sent 1,915,025 bytes for a 1,915,045-byte index
  on #80. Reran only the failed smoke job. This matches the short
  index reproduction in #75.
- **16 Dec, rig replies.** A simulated split result of just `0` with
  no following VFO still allowed the key command. Hamlib also returns
  `FM-D` after accepting `PKTFM`, which broke readback. Exercise each
  separately against simulated or dummy receivers only.
- **16 Dec, [#84](https://github.com/EdmundLimBoEn/tdigi/pull/84).** Lock
  a stable sibling file, read the latest award data under the lock,
  then write. An older window can still show stale data until it
  writes or restarts. The lock relies on cooperating clients. Retain
  the `Qso` import needed by the new methods alongside #43.
- **16 Dec, Hamlib.** The local 4.5.5 dummy rig passed all 11 mode
  checks. In 1,000 read-only transactions, connecting separately for
  each command caused nine resets or early closes. One connection
  per check had zero. A follow-up test reproduced a queued frequency
  mistaken for a later reply. Reject queued data at command boundaries.
  All 100 repeated dummy checks then passed. No RF was involved.
- **16 Dec, spectrum CPU.** Ran 178 old/new comparisons on synthetic
  IQ. All 695 zoom rows and frequency mappings matched. Skipping
  discarded filter work alone slowed the narrowest case, so use a
  power-of-two history buffer too. Isolated CPU time fell by 33–83%
  across five zoom settings. A longer 128-second full-width control
  took 139 and 140 ms with the same 1,024 rows. No UI changes.
- **16 Dec, [#85](https://github.com/EdmundLimBoEn/tdigi/pull/85).**
  Choose a single mode without YAML on direct replay or rtl_tcp.
  Keep FT8 as the default and share the slice-to-decoder mapping.
  The final example uses Cargo so the shared target works on edserve.
  A release replay returned both FT4 messages with zero drops. All
  ten hosted checks on #80 passed after the mirror recovered.
- **16 Dec, quiet RTTY.** The absolute power threshold rejected every
  window at −40 dB despite 1,414 of 1,416 remaining coherent. The
  relative test passed 47 negative controls. A separate minimodem
  recording yielded `CQ TEST 73` at the original gain, −40 and −80 dB
  with no clipping or drops. Silence was empty. Wrong baud rates and
  marginal tuning can still yield fragments at any gain.
- **16 Dec, JS8 attribution.** All six simulated messages from different
  senders and confidence levels were labelled K1ABC at zero distance.
  The desktop also treated free text as a parsed contact. Test one
  shared interpretation at the decode boundary. This may cover the
  desktop award lookup problem without a separate UI change.
- **16 Dec, [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86).**
  The input counter hid missing time. Require at least one unaccounted
  second on both capture and callback clocks, after buffer durations.
  This covers a stream that resumes. #57 addresses one that stays
  silent. Its test fixture needs the shared failure field from #86.
- **16 Dec, [#87](https://github.com/EdmundLimBoEn/tdigi/pull/87).**
  The virtual Soapy driver changed rate or frequency at activation.
  Verify both again before the first read. Cached or stale driver
  getters and hardware behaviour remain untested.
- **16 Dec, CI.** All ten checks passed on the revised #75. Hosted
  AppImage jobs on #81, #82 and #85 hit registry authentication
  errors pulling Ubuntu or Arch before the application ran. Keep
  these separate from the local passes. No workflow changes.
- **16 Dec, sender and display follow-up.** The desktop and CLI
  trials now accept exactly three of six candidate JS8 senders. The
  Call column still showed raw sender metadata after the decoder had
  rejected it. A failing feed test caught this and passes after removing
  that fallback. The shared fix also covers JS8 award lookup, so the
  separate desktop-only patch will stay unpublished.
- **16 Dec, [#88](https://github.com/EdmundLimBoEn/tdigi/pull/88).**
  Coordinate QRZ save, delete and sync per profile. Recheck the key
  after the fetch to catch outside changes. A different writer can
  still change it after that check. ADIF imports do not wait for HTTP.
- **16 Dec, [#89](https://github.com/EdmundLimBoEn/tdigi/pull/89).**
  The reference listener takes client metadata from the first packet.
  Send a Heartbeat before each new receiver's Status and Decode. Keep
  this order if #55 moves the sender into core. UDP delivery remains
  best effort.
- **16 Dec, rigctld dial checks.** A delayed extra split line fooled a
  single-connection prototype. Separate connections avoided that error
  but reset in 4 of 100 Hamlib 4.5.5 trials. A dummy-daemon trace
  confirmed [an upstream descriptor reuse bug](https://github.com/Hamlib/Hamlib/commit/a31705698eded8509bcba90c44eaaf33b3c4e3ff).
  Labeled replies with final status passed 100 of 100 real dummy-rig
  trials and rejected 405 malformed replies. This requires extended
  replies for guarded PTT. Verify the new tree from scratch.
- **16 Dec, more reception work.** The CLI now preserves two JS8
  messages containing line feeds through real checksum verification.
  A temporary controller and the real JS preferences form reproduced
  hidden decoder variants disappearing on an idle antenna edit and
  a Busy error while running. Both saved correctly after the fix.
  PSK31 also rejected quiet, coherent input. The new code recovered the
  original text at −40 and −80 dB in both file formats. Silence stayed
  empty. Mistuning and narrowband noise can still produce fragments.
- **16 Dec, hosted checks.** The Docker Hub pulls on #81 through #88
  failed with registry authorization or failed-login rate errors. Defer
  reruns until a normal pull works. The separate Apple Silicon failure
  on #87 matches the canceled Kiwi handshake already handled in #61.
  Reran that one job with its unchanged test.
- **16 Dec, rig control.** Hamlib 4.5.5 accepted PKTFM and returned
  FM-D. Both that response and hyphenated commands had failed. Testing
  the first fix also turned up four reverse and data-mode aliases.
  #90 uses the same bounded syntax for reads and writes. VFO checks
  still reject these strings.
- **16 Dec, hosted checks.** The unchanged Apple Silicon rerun on #87
  also failed at the Kiwi handshake. A canceled connection produced an
  empty string where the test expected an audio acknowledgment. #61
  distinguishes Close from empty text in this fixture. Docker Hub still
  rejected image pulls on #89. No registry reruns yet.
- **16 Dec, independent reviews.** Reloading before the first Apply
  appears to drop a migrated receiver. Test both valid and malformed
  legacy profiles. A queued Listen Off or mute also lost to a gap or
  band switch. Three new audio tests failed on the original code and
  passed on the proposed change. Testing queued sound separately.
- **16 Dec, stream flags.** The upstream [Rust binding change](https://github.com/kevinmehall/rust-soapysdr/pull/44)
  to expose receive flags is still pending. Keeping this blocked. Short
  reads alone do not establish a discontinuity.
- **19 Dec, resumed.** Restarted the three interrupted workspace checks
  on the same commits after confirming the base is still `7a47238`.
  All ten hosted checks passed on #52 through #80. Registry pulls
  failed on #81 through #90. Retried the Arch check on #90 to see
  whether the service has recovered. No CI changes.
- **19 Dec, [#91](https://github.com/EdmundLimBoEn/tdigi/pull/91).**
  The RTTY power floor rejected quiet IQ even when 1,414 of 1,416
  windows met the coherence threshold. Retained relative energy and
  framing. The Olivia, minimodem and JS8 IQ fixtures passed. Mistuning
  and incorrect baud rates can still produce fragments.
- **19 Dec, further regressions.** Reload and first Apply now keep the
  migrated receiver. Three direct regressions, 24 picker tests and 22
  settings tests passed. Previewing the receive plan passed 192 dial
  checks and two traced examples. Reject IC-7760 Dual Watch explicitly
  because the CLI cannot open the second channel. Two rapid band changes
  reproduced a lost mute while status updates were still in flight.
  Tracking operator commands independently fixed both schedules and
  preserved fresh commands on a reused control. All 13 monitor tests
  passed before the load trial.
- **19 Dec, [#92](https://github.com/EdmundLimBoEn/tdigi/pull/92).**
  Require labeled Hamlib replies for the desktop dial check. The
  missing VFO and a delayed stray number each let an earlier version
  try to key the dummy rig. All 14 focused tests passed, including
  reading the dummy state from a separate connection. Short-reply-only
  daemons cannot pass guarded keying. Release still uses a new connection.
  The check cannot prevent a separate operator from retuning the radio.
- **19 Dec, monitor load test.** All eight new tests passed ten times
  with two test processes and a CPU burner pinned to one core. On an
  additional synthetic live stream the old worker played 6,504 audible
  frames after either stop request. With the change, Off delivered no
  frames and mute delivered 6,504 zero-valued frames.
- **19 Dec, packaging.** The Arch job passed on #90 without source or
  CI changes. Retried its image build and began retrying the affected
  smoke checks on the unchanged heads.
- **19 Dec, parallel investigations.** A live FT4 timeout increments
  a per-slice counter that the desktop status ignores. Investigating
  how to show it alongside dropped slots. A regular IQ path replaced
  by a FIFO during open could wait for a writer. Check that replay,
  country data and award storage use the same safeguards as YAML.
- **19 Dec, [#93](https://github.com/EdmundLimBoEn/tdigi/pull/93).**
  Both frontends use complete JS8 frame metadata. All six ambiguous
  messages had the same text. The old CLI reported K1ABC in the US
  in each case. One came from JA1ABC in Japan. Another was maritime
  mobile, with no DXCC entity. Three lacked reliable sender data.
  Preserve #55’s UDP output and #81’s band selection in CLI dispatch.
  This also addresses the desktop-only lookup candidate.
- **19 Dec, JS8 and preferences.** Direct three-slot replay with
  real JS8 helpers recovered both multiline messages, with zero drops
  or clipping. Before the change only a header reached the CLI. The
  antenna edit passed eight controller-to-form scenarios, comparing
  old and new settings behaviour while idle and simulated running.
- **19 Dec, [#94](https://github.com/EdmundLimBoEn/tdigi/pull/94).**
  The original preferences form discarded four variants on Apply, or
  reordered two families and returned Busy while running. The fixed
  form preserved both lists through a controller and YAML round trip.
  All 128 attempts to hide every family were rejected.
- **19 Dec, verification.** All ten checks passed on #81 through #84.
  Remaining container retries are on the original heads. Apple Silicon
  hit the known secondary Kiwi fixture race on #87 and #91. The separate
  fix is #61. I am keeping these branches independent.
- **19 Dec, local files.** Reproduced a blocked open while a symlink
  changed between a file and a FIFO. New readers completed 240 IQ trials
  and 240 ADIF trials with no waits for a writer. The desktop status
  also showed one FT4 failure through recovery and Stop on a local
  two-slice receiver. A new session cleared the count.
- **19 Dec, decoder output.** Retaining both output writers across five
  failed live slots left no open readers after the fix. The 13 decoder
  tests passed 20 times serially and 20 times in parallel.
- **19 Dec, [#95](https://github.com/EdmundLimBoEn/tdigi/pull/95).**
  LF belongs to JS8 data. Keep it during checksum verification, then
  display a space. Both full messages survived a fresh CLI run. Other
  controls in the message and metadata stayed invalid.
- **19 Dec, profile recovery.** A file vanishing before Reload could
  restore obsolete receiver settings. Reproduced this first with YAML,
  then with the legacy JSON before the first save. Both regressions,
  all 24 picker tests and all 22 core settings tests now pass.
  A running desktop can migrate from JSON to YAML only in that order.
- **19 Dec, [#96](https://github.com/EdmundLimBoEn/tdigi/pull/96).**
  For the same signal-to-noise ratio, a fixed power threshold vetoed
  quiet PSK31 recordings. The normalized detector recovered the full
  message in both formats. The 102-case sweep also exposed the existing
  false fragments on 10 Hz noise, mistuning and overlapping signals at
  low levels. No hardware or on-air recording tested.
- **19 Dec, hosted verification.** Arch passed on #86, #88 and #89,
  and Apple Silicon passed on #91. The image build is still running on
  several branches. #87 still needs the Arch job after its pull failure.
- **19 Dec, CLI.** Kept the plan preview separate from normal live
  startup. All eight CLI integration cases and 192 dial checks passed
  again. Traced both examples with no receiver or IQ file opened.
- **19 Dec, parser and CLI review.** A quoted consent switch passed
  when the station identity matched. The old rejection test also had
  an invalid identity. Check the actual YAML type with valid profiles.
  Separate reviews found a same-mode QSO attached to the wrong receiver
  band, a timing value that overflows a Qt float and missing slice
  diagnostics in the CLI. Verify each independently.
- **19 Dec, settings validation.** The CLI accepted 66 of 176 malformed
  switch values on main. With a shared boolean reader it rejected all
  176 and still accepted 66 actual booleans. The 34 focused settings
  and config tests passed. No profile changes or public transmissions.
- **19 Dec, WSJT-X receiver checks.** Sent synthetic contact pairs to a
  loopback listener in both orders across five bands. On main, 20 of
  40 contacts used the wrong ID. All 40 now match in both QSO Logged
  and Logged ADIF. Ambiguous bands still use the first mode match.
  IPv4-mapped targets now use the IPv4 validation and socket options.
  Verified four loopback address forms and read back TTL 7 on the
  multicast socket without sending a multicast packet.
- **19 Dec, hosted verification.** All ten checks passed on #85, #86,
  #88 and #90–#93. Retried #87's Arch job after Docker Hub refused
  its image pull. The separate Apple Silicon failure is the slow
  KiwiSDR fixture covered by #61. Kept the two changes independent.
- **19 Dec, WSJT-X timing.** Compared both protocol directions against
  Qt 6.4.2 reading schema 2 and 3 packets. On main, 14,726 of 32,768
  adversarial values passed TDIGI validation and became non-finite at
  the receiver. The fix agreed with Qt on all 32,768 and preserved
  every accepted wire value. All 22 focused tests passed.
- **19 Dec, [#97](https://github.com/EdmundLimBoEn/tdigi/pull/97).**
  Unified the desktop startup and Reload paths. Both malformed JSON and
  an active profile disappearing now fail without replacing the current
  receiver. A new process cannot infer that a missing YAML previously
  existed. The old JSON is retained. No physical receiver was used.
- **19 Dec, receiver IDs.** Profile validation used UTF-8 bytes and
  Preferences used UTF-16 units. Both now count Unicode scalar values.
  All 2,264 cross-checks agreed, including 951 rejections. A 32-radio
  emoji ID and its second receiver round-tripped as 128 and 130 bytes
  with the same decoded labels. Combining marks count separately.
- **19 Dec, [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98).**
  Band changes and operator commands shared a revision counter. A gap
  could invalidate the pending silence request, and a rejected later
  tune could replace it. Capture now tracks operator input separately
  and keeps pending silence. A recording sink confirmed actual sample
  values. Already buffered device audio remains outside this guarantee.
- **19 Dec, [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99).**
  Preview `m1 live` or `m1 replay` with `--show-plan`. The CLI reads
  settings and filters slices before opening an input. It rejects
  IC-7760 Dual Watch. Saved KiwiSDR presets may still perform local
  JS8 qualification. The preview cannot check receiver availability.
- **19 Dec, UDP sender.** A 65,507-byte Status reached loopback. One
  extra byte caused encoding to fail but both dependent Decodes still
  arrived on main. The proposed guard dropped both and retried Status.
  A partial write or socket error affects only that receiver. All
  eleven sender tests passed.
- **19 Dec, CI-V review.** On #52 at `26a37c1`, an acknowledgment
  started during idle polling could finish the next write. A stale
  7,074,000 Hz frame could also win over 14,074,000 Hz. Local TCP
  reproduced 20 wrong replies across 30 split points. The fix keeps
  those frames in the unsolicited queue. All 30 cases now returned
  the right reply and retained the older frame. All 32 focused tests
  and the pseudo-terminal example passed. A lone idle preamble can
  still make an indistinguishable response time out. Verifying the
  full workspace before updating the open PR.
- **19 Dec, slice status.** Reproduced a missing decoder diagnostic
  in multi-Kiwi. The proposed CLI change now emits one warning per
  failed slot. A local receiver disconnected and returned at epoch 2.
  Status mode also keeps the configured receiver URL out of the final
  summary. Other diagnostics and decode output can contain user data.
  Replay output with and without DX details matched the original byte
  for byte. Ten focused tests and CLI Clippy passed.
- **19 Dec, follow-up checks.** The Arch retry on #87 passed. Its
  separate Apple Silicon issue remains. The ten hosted checks passed
  for all other code PRs from #52 through #96 on the heads checked.
  Repeated the zoom comparison on 178 streams with 695 matching rows.
  On this host the existing full-span path varied by 2.2% in the long
  run. Zoomed paths used 28.5% to 78.2% less CPU in this run.
- **19 Dec, CLI destination checks.** Reproduced both the unspecified
  address and skipped IPv4 socket settings on #55. After the fix,
  the CLI rejected the bad address before opening a file. The socket
  reported TTL 7 and the broadcast option worked without a test send.
  Loopback received four decodes on two dials and both Close packets.
  Injected send failures exited with an error. Neither the desktop
  fix nor this CLI follow-up depends on the other.
- **19 Dec, spectrum timing.** An additional seeded run fed each
  version 100,248,577 samples one at a time. All 795 rows across
  200 pairs agreed on the exact input sample, mapping and bytes.
- **19 Dec, [#100](https://github.com/EdmundLimBoEn/tdigi/pull/100).**
  A mismatched callsign hid a test gap in PSK Reporter settings. With
  a valid station the parser accepted a quoted opt-in. All eleven
  affected switches now require YAML booleans. Handwritten profiles
  with string switches need unquoted values. The app already writes
  native booleans.
- **19 Dec, [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101).**
  Share YAML's regular-file checks with IQ and award data. Use a
  nonblocking Unix open and validate the actual descriptor. Linux
  replay completed 91 reads and rejected 149 pipe substitutions.
  Existing symlinks to files still work. Windows delete sharing is
  retained in code and has not been exercised locally.
- **19 Dec, blocked IC-7760 recovery.** Forced a write failure during
  the initial PTT release, before any keying. The simulator stayed in
  receive mode, but the same handle could not confirm release on four
  retries after the link returned. A new handle reported success on the
  simulator. The current transport cannot tell whether a failed write
  sent part of a frame. Untracked release attempts can leave stale
  acknowledgments behind. Simply clearing the in-flight exchange or
  reopening a device at the same path could give a false confirmation.
  Left the unknown-state lockout intact. Safe recovery needs a way to
  identify the same radio and verify its current state on a synchronized
  connection. No physical device was used.
- **19 Dec, short Morse recordings.** A complete 20 WPM K followed by
  a word gap was absent at both 12 and 24 kHz on main. The replay-only
  draft recovered 472 of 484 clean short messages across 5–50 WPM.
  Twelve fast patterns were omitted. None was misidentified and all
  138 ambiguous or truncated cases were silent. Kept live timing and
  the existing long-idle path unchanged.
- **19 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) updated.**
  Pushed `accd465` after all four local suites passed. Command matching
  now excludes partial frames begun by an idle poll. The documented
  serial example read 14,074,000 Hz on a pseudo-terminal. No physical
  IC-705 was used.
- **19 Dec, CW replay follow-up.** Accounted for the last captured
  frame hop and millisecond quantization in the timing fit. The CLI
  recovered all 484 complete messages at 12 and 24 kHz. All 138
  ambiguous and clipped cases remained silent. Varying the sample
  alignment in a separate audio sweep recovered 3,780 of 3,784
  complete messages. Four fast ET endings were omitted and no spurious
  characters appeared. Kept the conservative gate.
- **19 Dec, jt9 startup.** Stop waited 2.03 s for the probe timeout
  during replay. Passing the session cancellation token through
  discovery passed the replay and multi-Kiwi regression and the child
  reaping test. Live band selection still holds controller and transmit
  configuration locks during discovery. The startup change alone
  cannot interrupt that path. Investigating it separately.
- **19 Dec, CI-V framing.** A source byte of `FE` reached callers even
  though the encoder reserves it for the preamble. Shared the address
  check. An independent sweep of 194,304 cases found 759 unexpected
  frames before the change and none afterward. All seven length
  controls and all following frames survived.
- **19 Dec, CI.** All ten checks passed on #98 and #99. The
  [Apple Silicon run on #101](https://github.com/EdmundLimBoEn/tdigi/pull/101/checks)
  received Close before the fake Kiwi's expected audio acknowledgment
  at line 149, as on #87. The fixture fix stays in #61. The
  [AppImage build on #52](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50460582758/job/155698989518)
  failed to fetch verified WS source after HTTP 503 responses.
  GitHub declined a retry while the workflow was still active.
- **19 Dec, [#102](https://github.com/EdmundLimBoEn/tdigi/pull/102).**
  The desktop already collected failed-slot counts. The existing status
  and tooltip now show nonzero counts per slice. Checked snapshots
  from a real controller with a simulated rtl_tcp input and a helper
  that failed once. Multi-Kiwi totals arrive at completion.
- **19 Dec, [#103](https://github.com/EdmundLimBoEn/tdigi/pull/103).**
  Skip complete decimator groups between FFT windows. Keep oscillator
  phase and enough input history for all filter stages. Measured only
  spectrum CPU time. The full-span path and the gestures in #39 are
  untouched. A temporary build that removed the required history
  failed the new comparison test.
- **19 Dec, startup and highlights.** All 90 repeated jt9 cancellation
  tests passed. The replay and multi-Kiwi trace showed two launches
  and two process-group kills. In a separate trial of 13 serialized
  decodes the old DXCC highlights disagreed with the country column
  for KG4ABC, KG4ZZ and OR4TN/P. Reusing the controller result resolved
  all three discrepancies.
- **19 Dec, remote checks.** All ten checks passed on #97, #98 and
  #99. GitHub accepted a retry of the AppImage job on #52 after the
  other six checks passed. No workflow changes.
- **19 Dec, award lookup measurements.** All results matched across
  352 synthetic logbooks and an empty store. In release builds with
  100,000 distinct contacts, the 500-call batch including index and
  country lookups fell from 160.56 ms to 75.21 ms median across
  eleven alternating pairs. Limited per-call state tracking to the
  calls being queried. Kept confirmations across the whole logbook.
- **19 Dec, #55 updated at `fc15746`.** Mapped IPv4 addresses now
  use IPv4 validation and TTL. Rejected the mapped unspecified address,
  checked multicast options without sending multicast and confirmed
  two dials and both Close packets on loopback. Repeated the full
  local checks. Desktop settings have a separate validation path.
- **19 Dec, live band changes.** A stalled decoder launch held the
  desktop locks and delayed Stop. Replacing its symlink mid-session
  also changed the dial to 7.074 MHz despite losing the original
  decoder. With reuse of the selected path, the virtual receiver
  stayed at 14.074 MHz and Stop responded during the next probe.
- **19 Dec, CI.** All ten checks passed on #100. On #101 the
  Apple Silicon job hit the existing extra-slot fixture failure, as on
  #87. The fixture repair is separate in #61. On #102 Apple Silicon
  stopped at the pinned WS source fetch with HTTP 503, the same
  upstream error seen earlier on #52. Investigating the download
  path without changing CI or relaxing the digest check.
- **19 Dec, band and decoder cancellation.** The revised band switch
  passed 16 simulated Soapy runs under load. The only RF command
  selected the initial centre. A separate capture test found Stop
  could still wait two seconds for the second jt9 probe, report a
  timeout and try another read. Passing the cancellation token into
  that probe and checking it before accepting or rejecting the
  request passed 20/20 runs. Traced one launch and one process-group
  kill. No hardware used.
- **19 Dec, host load.** Two tests with elapsed-time watchdogs from
  main failed under load. These were the held spectrum observer and
  stalled continuous worker covered by #54. Keeping the affected
  checks open and the PRs independent. Reduced build concurrency.
- **19 Dec, packaging input caches.** The cancelled 13 December
  AppImage build saved an incomplete archive. A subsequent #52
  build restored its exact key. In both explicit save steps the
  original conditions allowed saving after failure or cancellation.
  Eight cases failed the test before a change to require success.
  All 18 expression checks passed after the change. No build,
  verification step or hash check was removed.
- **19 Dec, award index.** Interning band and mode labels and
  aggregating confirmations across distinct combinations passed
  7,260 independent comparisons after saves, reloads and replacements.
  With 100,000 contacts and 12,000 combinations, median CPU time for
  index construction fell from 98.10 to 34.11 ms across 20 alternating
  pairs. Peak requested heap fell from 1.90 to 0.81 MB. With a unique
  band and mode label on each row, a 500-call lookup took 75 µs
  longer even though building and querying together was faster.
- **19 Dec, [#104](https://github.com/EdmundLimBoEn/tdigi/pull/104).**
  Track possible states only for calls in the current lookup. Keep
  confirmed states and missing-data checks across the whole logbook.
  All local checks passed at `a93816e`. A separate single-CPU run
  reduced CPU time for the 500-call batch from 265.39 to 129.98 ms.
  The measurements exclude rendering and time waiting for the lock.
- **19 Dec, ADIF transaction.** Importing one contact into a synthetic
  logbook of 100,000 QRZ contacts allocated 41,779,648 extra bytes at
  peak. One staging copy and buffered output brought this to 20,898,025.
  Linux reported 1,778 write calls during the import, down from 7,600,095.
  Forced a final write failure with a process file-size limit. The old
  bytes and contacts survived, as they also did on a conflicting batch.
- **19 Dec, CQ display filter.** The CLI and desktop agree on all 25
  characters accepted immediately after `CQ` across 1,112,064 Unicode
  scalar values. JS8 metadata overrides the text on both paths. Combined
  replay kept the two calling stations from four messages with zero
  dropped slots. The filter must run after UDP forwarding with #55.
- **19 Dec, duplicate award sources.** Confirmed in core and the desktop
  that clearing QRZ could silently remove an earlier ADIF contact from
  a file with the same source name twice. Checking the file reader
  against equivalent spellings and legacy source names.
- **19 Dec, saving a damaged logbook.** All 736 name and escape
  combinations passed with the reader guard. The desktop refused
  QRZ clear and replacement, leaving the damaged file byte-identical.
  A clean logbook still retained the ADIF copy after QRZ clear. The
  existing desktop message suggests checking storage permissions,
  so the PR will also explain how to identify duplicate keys.
- **19 Dec, another test timeout.** On the JS8 diagnostic branch,
  the desktop opt-out test timed out after Apply resumed. Reproduced
  at the same line on unmodified main by delaying each `fsync` by
  400 ms. Six syncs and a restart shared a two-second deadline.
  Isolating this test repair from JS8. Keep the deadline for closing
  the local gate and verify the file on return from revocation.
- **19 Dec, opt-out ordering.** The revised desktop regression
  passed with all ten file and directory syncs delayed by 400 ms
  apiece. Forty runs across four processes pinned to one CPU passed
  with no clock-service calls. A deliberate change to acknowledge
  revocation while the writer still held the file failed all 20
  trials. Restored the source and rechecked three consent tests.
  The core test now advances the reporter clock and checks that the
  next datagram excludes a call queued before revocation.
- **19 Dec, CI.** All ten checks passed on the current versions of
  #52, #55 and #103. Reran the #102 Apple Silicon job after its input
  downloads returned HTTP 503. The CI-V framing branch hit the same
  unrelated desktop opt-out timeout. Rerunning the whole matrix
  with an isolated temporary directory on tmpfs and one test thread.
  No test or workflow change on the CI-V branch.
- **19 Dec, mixer measurement.** Caching a repeating 1,024-sample
  oscillator matched every audio bit and sample position across 189
  inputs. The first version cut median slice CPU by about 4% to 6%
  at two standard offsets on a 2.048 MS/s stream. It cost up to 22%
  more CPU at other rates. Holding that version back and measuring
  a second implementation with the original per-slice state size.
- **19 Dec, USB mixer decision.** The second implementation also
  matched all 189 inputs and 21,308,225 IQ samples. It saved 4–7%
  of median CPU on three high-rate inputs, but 12 kHz and 240 kHz
  took 11–15% more time. The slowdown affected an input that did
  not use the table. Compiled FIR loop alignment also changed.
  Leaving both versions out of the review queue.
- **19 Dec, WSJT-X.** Checking two fast edits in succession and
  a busy sender that misses periodic updates. Also checking the
  receiver list after switching from two slices to one. Old workers
  can still deliver valid data after capture ends, so only a
  successful band change should retire the old receivers.
- **19 Dec, UDP follow-up.** Three new tests failed on #69's
  first revision. Delaying the fifth UDP send confirmed that a grid
  edit followed by a destination change, or switching away and
  back, assigned FT4 to the wrong ID. The correction passed all
  14 sender tests, 300 repeated checks on one CPU and 625 sequences
  of four edits. This update awaits its full workspace checks.
- **19 Dec, band changes.** A listener on main received a 40 m
  Status and Decode while both old 20 m IDs were still active.
  With the event fix it first got the last FT4 message and both
  Close packets. Verified 80 repetitions. The direct queue on main
  can still drop transitions under saturation. Combine with #69 to
  keep session boundaries under load.
- **19 Dec, IQ validation.** Tried three ways to check one block
  before passing it to several slices. Across 720 paired runs the
  output stayed identical. Savings of about 5% in an isolated path
  did not translate into consistent gains in separate executables.
  No change proposed. Revisit after #60 and #79.
- **19 Dec, hosted checks.** All ten jobs passed on both #102 and
  #104, including the Apple Silicon retry on #102. The separate
  Apple Silicon failures on #87 and #101 remain recorded above.
- **19 Dec, [#105](https://github.com/EdmundLimBoEn/tdigi/pull/105).** The
  JS8 setup errors now name the missing helper and its environment
  variable. The unchanged jt9 diagnostic still identifies jt9. All five
  extra IQ checks passed, including Olivia and RTTY. After the separate
  desktop opt-out timeout, the complete debug suite passed with one test
  thread. Keep the named resolver alongside the cancellation argument from
  #70 and validation from #67.
- **19 Dec, contact boundaries.** An ADIF end-of-header marker
  after a confirmation could erase it before the callsign appeared.
  A QRZ page could lose its first contact the same way. The two
  readers previously accepted 896 and 960 of 960 damaged examples,
  respectively, after the first duplicate-field fix. With the
  shared header check they accepted none, kept all five controls
  and left the saved file byte-for-byte intact in nine bad imports.
  Fifteen focused tests passed. Full checks are queued.
- **19 Dec, WSJT-X compatibility.** Checked the revised #69 queue
  together with #89 and the band-change patch in a temporary copy.
  One test caught an extra Heartbeat on an unchanged configuration.
  Moved the repeat announcement to the queued configuration path.
  All 17 combined sender tests then passed.
- **19 Dec, [#106](https://github.com/EdmundLimBoEn/tdigi/pull/106).**
  The CI-V parser produced 759 frames with a reserved source byte
  in 194,304 cases. It now rejects all of them and retains the
  following valid frame. An unrelated settings test timed out on the
  first combined release pass. A complete run with one test thread
  and an isolated temporary directory passed. Keep #52's partial
  frame tracking alongside the address check.
- **19 Dec, [#107](https://github.com/EdmundLimBoEn/tdigi/pull/107).**
  Text batches no longer supersede an in-flight digital award request.
  Checked the actual IPC code with controlled replies, explicit refresh
  and eviction from the 500-row history. The first debug run hit
  main's stalled-worker timeout from #54. The complete repeat passed
  with one test thread. No Rust or layout changes.
- **19 Dec, CLI status.** The final receive totals now share the
  opt-in slice status flag. On virtual hardware, 3,360,000 samples,
  37 measured losses, one overflow and one gap of unknown size all
  appeared separately. Disconnecting after 3,001 samples kept the
  count and returned failure. Default replay output was unchanged.
  One CLI flag covers both events and counters.
- **19 Dec, clock status.** A standalone `tdigi m1 clock-status`
  command shares the desktop observation. The real system query agreed
  with the CLI. Sixty controlled replies passed. A probe that printed
  success and stalled was reaped after 3.087 seconds and yielded
  `unavailable`. This checks the system's flag, not UTC accuracy.
- **19 Dec, portable calls.** A controlled replay of 33 calls now
  recovers all 12 Scottish and Spanish matches missed on main,
  including exact Scottish portable calls. The lookup still excludes
  mobile suffixes and the exact non-DXCC Shetland entries. All 12,480
  positional cases passed. These three changes await full checks.
- **19 Dec, combined Icom check.** Exercised temporary sources from
  #52, #83 and #106 together. All 34 focused tests, 12 virtual audio
  and serial cases, 194,304 framing cases, seven length checks and
  strict core and CLI Clippy passed. On both IC-7760 receivers an
  LSB switch stopped the stream in under 1.1 seconds. A delayed
  mode reply left only the balance of the same deadline for frequency.
  Both idle collisions stopped the next command. No hardware was used
  and no branch was combined.
- **19 Dec, [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69).**
  Updated to `ed3feef`. A change of grid followed by a new listener,
  or a switch away and back, could send FT4 under the primary FT8 ID.
  An uninterrupted stream could also starve quiet receivers of their
  periodic Heartbeat. All three regressions and 14 sender tests passed.
  A temporary combination with #89 and the pending band-retune change
  exposed an extra Heartbeat on an unchanged configuration. Moved that
  forced refresh to the queued update. All 17 combined tests then passed.
  Repeated the non-desktop release commands on the final commit.
- **19 Dec, CLI and settings.** All 2,224,128 own-call boundary checks
  matched the desktop, including the two whitespace exceptions. With
  the option off, both plain and DX replay matched main byte for byte.
  A separate schema fix rejected 18 malformed PTT profiles that main
  silently accepted. Both valid profiles and saved receiver formats
  1 and 2 still load. These branches await full verification.
- **19 Dec, awards review.** Reproduced incorrect confirmation transfer
  in the logbook. An unconfirmed FN31 contact became confirmed when the
  same contact arrived as confirmed FN32. State and CQ zone showed the
  same issue. All 48 contradictory imports passed through main. Mixed-case
  labels in a manually supplied JSON store also made indexed results
  disagree with direct scans. Normal imports already uppercase the labels.
  #88 covers the separate race between QRZ sync and key replacement.
- **19 Dec, [#108](https://github.com/EdmundLimBoEn/tdigi/pull/108).**
  A live change between two jt9 bands reuses the selected path. Capture
  validates it before retuning. A changed resource symlink could formerly
  redirect the session. The original test also blocked Stop for over
  a second. All four native picker tests passed. An active capture
  probe can still take two seconds to exit and a first change from
  CW to jt9 still has to discover a decoder. No physical RF tests.
- **19 Dec, import verification.** The corrected merge rejected all
  48 conflicting imports, retained the original file bytes and kept
  FN31PR when combined with FN31. Checking the desktop error path so
  a location conflict cannot be mistaken for a disk error.
- **19 Dec, hosted checks.** All ten checks passed for #105.
  #106 and #107 were awaiting AppImage builds at the last check.
  The latest #69 revision and #108 have fresh hosted runs.
- **19 Dec, combined CLI check.** In temporary sources from #55,
  #64, #70, #81, #85, #93 and #99, all 28 focused checks, strict
  CLI Clippy, 192 dial cases and mixed-mode replay passed. Tracing
  three previews showed no recording opens, receiver connections or
  UDP writes. A saved explicit Kiwi profile can reach JS8 checks only
  after a band is chosen. Passing the cancellation token into the
  band setter stopped all six stalled probes within 94 ms, including
  preview. The real mixed replay emitted four terminal DX rows and
  four unadorned UDP decodes on two IDs followed by two Close packets.
  No branches were combined or changed by this compatibility check.
- **19 Dec, hosted and offline verification.** All ten hosted checks
  passed on #106 and #107. Fresh runs on #69 and #108 are in progress.
  All 24 simulated QRZ location conflicts left the original state,
  CQ zone and VUCC indicators in place after reload. The compatible
  update used QRZ's explicit confirmation list even when its ADIF
  flag disagreed. The import and sync handlers accepted only the
  specific conflict message across 18 tests.
- **19 Dec, [#109](https://github.com/EdmundLimBoEn/tdigi/pull/109).**
  The New DXCC rule now uses the country already displayed for the
  decode. With W1AW first, KG4ABC stays within the same entity and
  KG4ZZ correctly counts as new. All six highlight tests, Rust country
  tests and serialized examples passed. Removed the duplicate JavaScript
  table and updated the packaged attribution. Imported award databases
  remain separate. No visual changes.
- **19 Dec, indexed awards.** A legacy label regression failed on
  the candidate index. The corrected version agreed with direct
  scans across all 7,260 additional comparisons. Reran the paired
  benchmarks. At 100,000 contacts and 12,000 distinct combinations,
  median build CPU time fell from 86.83 to 30.85 ms. Peak requested
  heap fell from 1.90 MB to 0.81 MB. With unique names for every
  band and mode the build alone slowed from 158.10 to 172.72 ms.
  Total build, lookup and disposal still improved in that stress case.
- **19 Dec, reporter sessions.** On 16 simulated restarts the original
  core API sent 64 stale spots and suppressed all 16 first valid
  spots after restart. Ten corrected IPFIX runs delivered exactly
  the 32 valid spots each, preserving pending reports across stop.
  No public reporting service was used. I found no evidence that
  desktop callers had already leaked data along this path.
- **19 Dec, combined logbook check.** Used scratch copies of 15
  independent changes covering ADIF, QRZ, local file handling,
  the award index and CLI output. All 22 core, seven CLI and 29
  JavaScript tests in the focused checks passed, along with strict
  core and CLI Clippy. Real mixed replay labelled both FT8 messages
  confirmed and both FT4 messages new for that mode. Eight damaged
  logs failed before helper launch. Explicit DXCC zero, legacy QSL V,
  custom field payloads and all 72 location conflicts behaved as
  expected. The QRZ exercise used the desktop conversion and lookup
  functions offline. No remote sync or combined desktop build.
- **19 Dec, listening.** A failed band change replaced a speaker
  error with “tuning” even though the dial stayed put. Reproduced
  through a monitored session after receiving the audio failure.
  Testing the dedicated rejection event without a duplicate VFO
  update. Checking for requested silence during the last replay read.
- **19 Dec, [#110](https://github.com/EdmundLimBoEn/tdigi/pull/110).**
  Save input caches only after successful Windows and AppImage steps.
  Rotated the AppImage key because an incomplete immutable entry
  survived several builds. Both cold builds still save on success.
  All build, integrity, smoke and artifact checks remain enabled.
  The first hosted build will need the upstream downloads.
- **19 Dec, monitor and UDP verification.** Both audio failure
  regressions passed 50 times apiece with two test processes and a
  CPU burner on one CPU. A separate replay check found 8,192 audible
  frames still queued after Off during the final read. In #69's sender,
  3,620 of 7,776 sequences mislabelled decodes when station edits
  overtook the queue. The correction matched all 12,960 messages.
  A scratch combination with #89, contact matching, retunes and
  Status delivery passed 25 tests. Retain the generation check on
  both send paths, immediately before writing the packet.
- **19 Dec, [#111](https://github.com/EdmundLimBoEn/tdigi/pull/111).**
  The opt-out test now observes the local gate closing while Apply
  holds the file. Verify persistence after the operation returns and
  use a controlled reporter clock for queued data. Kept the two-second
  responsiveness limit. Production behavior is unchanged.
- **19 Dec, CI.** Six hosted checks passed for #69 at `ed3feef`,
  #108 and #109. The AppImage jobs were in progress at this check.
- **19 Dec, [#112](https://github.com/EdmundLimBoEn/tdigi/pull/112).**
  Stop now interrupts jt9 launch probes during ordinary and multi-Kiwi
  startup and on the capture side of a band change. Process traces
  confirmed child termination. Two focused runs hit the unrelated
  held-observer timeout on a busy host. The full matrix passed.
  With #108 keep the monitor binding and send the cancellation
  token to fallback discovery. Keep #45’s single path resolution.
- **19 Dec, combined audio check.** Temporary sources with the
  final-read mute fix, #63, #68, #73, #98, #111, monitor failure
  recovery and the CW clock and JS8 retune changes passed 33 core
  and 17 playback tests. A simulated sink recovered from an opening
  failure, a gap and a rejected band change. A fresh revision played
  all 8,192 expected samples. Each of four Off and mute variants
  played zero. This exercised the actual playback code without a
  physical sound device.
- **19 Dec, combined decoder check.** Temporary sources from #67,
  #70, #95, #105, #108 and #112 with three pending decoder fixes
  passed 38 focused tests, strict Clippy and two CLI trials. The
  real JS8 helper verified the original two-line payload. Failing
  that check preserved the two earlier frames as a partial. That
  partial has the same displayed text as a verified message from
  another receiver. Checking duplicate suppression across sockets.
- **19 Dec, hosted checks and next gaps.** All ten checks passed
  for #69 at `ed3feef`, #108 and #109. #110 and #111 are still
  building. Checking how a JS8 worker can publish an interrupted
  message when repeated RF gaps prevent the next full slot.
- **19 Dec, combined CLI output.** Repeated the CLI check with
  six additional changes for CQ, own-call matching, ADIF awards,
  decoder depth, slice status and output errors. All 47 focused
  tests passed. With the filters active, two decorated CQ lines
  went to the terminal and all four unmodified FT8/FT4 decodes and
  both Close packets reached a loopback listener. JS8 metadata,
  broken pipes, full output devices and unchanged profiles passed.
  Three traced previews made no connections. Stop interrupted six
  stalled band probes in at most 105 ms. These were temporary
  combined sources. No branch depends on the others.
- **19 Dec, KiwiSDR.** Two local sockets delivered one FT4 slot
  apiece without drops. The first returned a questionable copy of
  K1ABC. The second decoded it with confidence, but the listener
  never saw that copy. Checking the same ordering with an
  interrupted JS8 message and a verified checksum.
- **19 Dec, [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69) updated.**
  `45d627c` preserves queued station edits on both sides of a
  decode. All 15 sender tests, 400 concurrent checks and 625
  listener sequences passed again. The additional 7,776 sequences
  covered station changes, restarts, FT8 and FT4. Coalesce only
  adjacent changes with no intervening data. The full matrix passed.
- **19 Dec, [#113](https://github.com/EdmundLimBoEn/tdigi/pull/113).**
  The desktop and CLI now share serial discovery. Linux lists USB
  and ACM device names directly because the library can open
  some ports during enumeration. Kept manual input available.
- **19 Dec, hosted checks.** All ten passed for #110 and #111.
  SourceForge returned HTTP 503 on #112 and the new #69 head.
  Retrying the affected builds and checking the download path.
- **19 Dec, JS8 and KiwiSDR.** A 900,000-sample stream with two
  failing slots lost both earlier partials. The corrected version
  returned all five events with no drops and replay still failed
  on errors. A separate two-socket test now retains confident FT4
  copies. All eight JS8 arrival orders passed with the real text
  helper. A further test reproduced a delayed partial when a gap
  leaves no next slot. Checking that fix under CPU load.
- **19 Dec, local builds.** Four alternating runs against a shared
  Cargo target all selected the first checkout. Separate targets
  fixed that. Compiling just the core package at optimization level
  one kept debug assertions and the same 296 passing tests. Test
  time fell from 1,218 to 169 seconds on this host, with a longer
  initial compile. Separately, seven smoke launch cases picked the
  wrong program. Reading the executable from Cargo's build result
  passed all 12 launch checks. A real desktop run is still due.
- **19 Dec, [#114](https://github.com/EdmundLimBoEn/tdigi/pull/114).**
  The five-band loopback run checked both receiver orders and a
  1,022 Hz audio offset. Use the transmit band when exactly one
  receiver matches. A same-band tie keeps the previous fallback.
- **19 Dec, WS sources.** The four SourceForge addresses redirected
  to the same host during a local HEAD check. A real curl replay of
  the outage reproduced four rapid failures. A delayed fifth request
  recovered verified bytes. A separate test resumed an interrupted
  download from byte 153. Checking dates and timeout bounds.
- **19 Dec, macOS cache.** A temporary cache patch passed offline
  checks for verified archive reuse and corrupt inputs. Holding it
  back. GitHub scopes caches from pull requests to each PR, and
  the macOS workflow does not run on pushes to main. Storing a
  separate 80 MB archive per PR would do little for initial builds.
- **19 Dec, [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98) updated.**
  Both main and the first patch left 8,192 audible frames queued
  if the final read returned EOF after Listen Off. At `d943467`
  the monitor consumes pending silence before joining the decoders.
  Off and mute each passed with and without a superseding stale
  tune. Both playback controls kept all 8,192 frames.
- **19 Dec, combined receiver trial.** Added the latest WSJT-X
  queue, identity, retune and encoding changes to the temporary
  CLI integration. Passed 53 CLI and 83 core tests, five replay
  checks and three SoapySDR discovery tests. The old script caught
  an extra line for incomplete JS8. Required exactly the new
  warning for partial and low-confidence cases. All other cases
  kept their original diagnostics. Filtered output still preserved
  four UDP decodes and two Close packets. Six stalled probes
  stopped in under 29 ms. No combined branch was published.
- **19 Dec, build host.** A SIGTERM interrupted the first short
  Morse run during its release SoapySDR check. Restarted the
  complete matrix from the same commit.
- **19 Dec, second IC-705 pass.** Reproduced an out-of-band dial
  acceptance on #52, a malformed frame shifting a later answer and a
  late ACK incorrectly confirming a write. The local revision passed
  131,140 frequency comparisons, 30 partial-frame splits and 600
  timing and framing checks on one CPU. A separate review found
  that a fractional millisecond can become an unlimited Windows
  serial write. Added a guard and cross-checked the CI-V and serial
  modules for Windows MSVC. No physical radio or Windows run.
  Full verification is pending before updating the existing PR.
- **19 Dec, enabling UDP.** With sharing first disabled, enabling it
  mid-session previously announced only a Heartbeat. The proposed
  correction restored both quiet receivers and kept the first live
  FT4 Decode on the right ID. Five loopback cases passed 25 times,
  including replay, reverse order and a stale receiver.
- **19 Dec, packaging.** The mirror test recovered a transfer after
  four HTTP 503 responses at 30.62 seconds, validated the bytes and
  reused them offline. Exercised 5,013 headers on two Python versions.
  The latest hosted run of #69 got past the WS download but lost
  the Tauri source archive to a separate HTTP/2 cancellation. Reran
  the affected AppImage job and started a focused reproduction.
  All ten hosted checks passed for #113.
- **19 Dec, CLI audio.** The new command exported 15 seconds of mono
  float WAV from the FT8 fixture. A local test initially reused the
  old CLI after a test-only source restore preserved its timestamp.
  Confirmed the stale help text, cleaned just that isolated CLI
  package and reran the checks. All eleven export tests passed.
- **19 Dec, [#115](https://github.com/EdmundLimBoEn/tdigi/pull/115).**
  A two-slice plan switching to one kept announcing an obsolete
  receiver. The fix retires it only after a successful retune and
  keeps the preceding decode. Rejected changes and gaps leave IDs
  alone. A temporary combination with #69 and #89 passed 17 tests
  after correcting the separate settings behavior on #69.
- **19 Dec, [#116](https://github.com/EdmundLimBoEn/tdigi/pull/116).**
  Use only clean replay EOF to finish short, well-delimited Morse.
  The 36 and 42 WPM misses shared a 15-sample shift. Kept the
  conservative timing test and the normal live threshold. The
  complete rerun passed after the earlier host interruption.
- **19 Dec, WAV export.** Checked the sample count, header and
  output tones for all six modes in both IQ formats. Resampled
  the exported demonstration audio to 12 kHz for jt9, which
  recovered both expected FT8 messages and rejected the opposite
  sideband. A late destination file survived intact. Interrupted,
  shortened and growing inputs left no temporary files.
- **19 Dec, replay audio errors.** Reproduced a missing close
  error in the core session, a successful finish despite a failed
  desktop device, and an empty status after replay. Pending tests
  check that reporting the failure preserves the decoded text.
- **19 Dec, [#117](https://github.com/EdmundLimBoEn/tdigi/pull/117).**
  Resolve IPv4-mapped addresses before validating and opening WSJT-X
  sockets. The unspecified form now fails and IPv4 multicast uses
  the configured TTL. Keep the saved host spelling intact.
- **19 Dec, packaging follow-up.** All ten hosted jobs passed
  on #112, #113 and #114. New AppImage runs for #69 and #116
  encountered repeated HTTP 503s on different WS inputs. Holding
  further AppImage attempts until another successful download.
  The Tauri stream test reproduced curl exit 92 with a real TLS
  loopback peer. Switching to HTTP/1.1 on the second attempt
  recovered the correct archive and license. Corrupt bytes and
  404s still failed. No checks or lockfiles were weakened.
- **19 Dec, [#118](https://github.com/EdmundLimBoEn/tdigi/pull/118).**
  After immediate failover, allow one delayed attempt on each
  transiently unavailable source within a shared two-minute limit.
  Keep length and digest checks mandatory. Persistent outages still
  fail. All ten hosted jobs passed on #98. The AppImage download on
  #117 returned four 503s in under two seconds, as on #69 and #116.
- **19 Dec, final audio.** The desktop worker retained the CW decode
  through four replays and displayed each of two injected close
  failures. Each subsequent successful recording cleared the error.
  All 84 monitored replays on one CPU passed.
- **19 Dec, receiver attribution.** Two local Kiwi connections returned
  the same FT4 message on different dials. The optional CLI fields
  identified the two receivers and frequencies with and without DX
  data. Mixed FT8 and FT4 replay matched all four expected messages.
  The original output remained byte-identical with the option off.
- **19 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) updated.**
  Pushed `43dc631` after all four local suites passed. Validate the
  IC-705 receive bands and DATA modes, discard the connection after a
  malformed matching reply and bound partial writes. Reject late
  acknowledgments even if the underlying call returns success. The
  isolated CI-V transport and tests passed a Windows MSVC compile
  check. Hardware, native Windows behavior and radio firmware remain
  unverified. This is a control adapter with a documented Rust example.
- **19 Dec, rigctld.** A mixed mode reply supplied a 15,000 Hz filter
  width on the next frequency read instead of 145,000,000 Hz. A bare
  status keyword was accepted as a VFO. The proposed fix passed 888
  loopback replies and the real Hamlib dummy. A scratch combination
  with #53 and #90 passed all 14 receiver tests.
- **19 Dec, QRZ exports.** Both offline regressions reproduced missing
  confirmations. Exercised 864 ADIF combinations and reloaded the
  saved results. A local 251-row sync confirmed that the live ID list
  still takes priority over stale data in an export.
- **19 Dec, multicast.** Changing client ID and TTL together sent each
  old Close at the new TTL in all 16 trials. Recording TTL when
  preparing each datagram fixed both directions. Inspected the
  socket settings and redirected every write to a loopback listener.
- **19 Dec, offline listening.** #119 exports one channel at desktop
  defaults. A numerical check measured all 12 signal peaks and less than
  1% unwanted sideband. Simultaneous exports, cancellation, failed writes
  and length changes left competing files intact. Same-length edits can
  escape detection. Real receiver audio and other operating systems remain
  untested.
- **19 Dec, UDP compatibility.** A real socket error showed that #89
  could send a Decode after its initial Heartbeat failed. Both new
  regressions and 80 concurrent trial groups passed on its local
  follow-up. A disposable copy combining that fix with #69, #114,
  #115 and the proposed Status and Close fixes passed 31 sender
  tests and strict desktop Clippy. This included failures of the
  first Heartbeat and next Status on one receiver and a listener
  change during startup. No combined branch was published.
- **19 Dec, WSJT-X IDs.** #120 counts Unicode scalar values after
  trimming in both preferences and the station loader. Combining
  marks count separately. A supplementary character no longer
  consumes two of the 32 positions in the form. Packet checks used
  local sockets. No visual design or wording changes.
- **19 Dec, KiwiSDR clock review.** A simulated midstream input rate
  change can shift interpolation by a fraction of a sample. The
  [KiwiSDR](https://github.com/jks-prv/KiwiSDR/blob/3b570602a14161188f8c85eede62ab2a70e7ad66/rx/rx_sound.cpp#L243-L245)
  and [Web-888](https://github.com/RaspSDR/server/blob/6445a00742e35935a4b2e43453b5a1e3afc7699e/rx/rx_sound.cpp#L165-L175)
  implementations announce the rate during setup. Neither specifies
  a new rate boundary after IQ begins. Deferred a resampler change
  until there is a supported example.
- **19 Dec, header boundaries.** Both readers accepted 128 of 1,088
  misplaced ADIF headers after the first repair. The omitted fields
  were QRZ confirmation status and date. Both readers now reject all
  1,088 and accept five valid controls. Tested the 16 logbook changes
  together in a disposable copy. All 24 core, nine desktop and seven
  CLI tests passed along with strict Clippy. Two desktop credential
  tests remain opt-in. Tested 864 QRZ combinations and 1,000 standard
  QSL combinations without a real account.
- **19 Dec, receiver discovery.** The CLI listed five drivers and
  scanned 19 virtual receivers. A process trace showed that listing
  loaded no Soapy modules. All 42 malformed or ambiguous selections
  left devices closed. Two valid probes opened and closed only their
  selected receivers without starting a stream.
- **19 Dec, hosted checks.** Apple Silicon on #52 stopped at the same
  KiwiSDR test handshake as #87 and #101. The peer received an empty
  message while waiting for SET AR OK. Checking the timing against
  #61 before considering further fixture changes.
- **19 Dec, overlapping receivers.** #121 accepts the first confident
  match after a doubtful one. A subscriber may already have received the
  earlier version. Grouping still uses time, frequency and text, with
  the same bounded history. Two different IQ levels selected the
  scripted decoder outputs, without contacting a public receiver.
- **19 Dec, shutdown checks.** #61’s test peer confused a normal Close
  with an empty setup command on macOS. The regression failed against
  main and passed 200 times on one CPU with the correction. A separate
  #98 follow-up passed 25 loaded rounds across the last read, the
  decoder wait and the speaker drain. These changes still need their
  independent workspace checks.
- **19 Dec, audio integration.** Combined #68, #73, the revised #98,
  sink failure recovery and EOF diagnostics in a disposable source copy.
  All 43 Rust tests, 29 JS tests and strict Clippy passed. Two new trials
  covered muting during the last PCM write and losing a device in the
  drain. Integration needs one interruptible finish for the tail and a
  device check after shutdown. Three hardware tests remain opt-in.
- **19 Dec, packaging.** #118 passed all ten hosted checks. Its
  successful AppImage build and the later #52 packaging success provided
  evidence of download recovery. Reran the failed builds on #69, #116
  and #117. Left the independent KiwiSDR test failures visible.
- **19 Dec, rigctld recovery.** #122 discards a connection carrying a
  status after a partial data reply. The 888-case trial kept both valid
  successes and 97 clean rejections on their original sockets. All 789
  malformed replies forced a reconnect. Combined with #53 and #90 in a
  disposable source copy. The guarded PTT client is separate in #92.
- **19 Dec, CW warnings.** A strong C hid the later uncertain E in a
  synthetic CQ TEST recording. Stretching its mark from 1 dit to 1.65
  changed the measured confidence from 0.92 to 0.39. The grouped line
  now follows the lowest measured character confidence, preserving
  the text, display rules and original records.
- **19 Dec, reconnects.** Ran the real desktop controller with a quiet
  primary KiwiSDR and a loopback receiver sending C, reconnecting and
  sending Q. The old feed displayed and highlighted a false CQ in six
  real-time trials. The new feed respects the RF epochs from the
  controller snapshot. Kept this independent from the confidence fix.
- **19 Dec, first-heard filter.** Two local KiwiSDR receivers produced
  eight messages. Five met the grid or DXCC condition on both runs.
  Real mixed FT8 and FT4 replay matched main with the filter off. Kept
  desktop behavior for doubtful FT8 and FT4 rows. A doubtful message
  can claim a location before a clearer one.
- **19 Dec, JS8 band settings.** A saved wideband plan sent JS8 rows
  to jt9 and lost the distinction between speeds. With the proposed fix,
  the real JS8 helpers decoded all four speeds from a minute of synthetic
  IQ. Each station produced the complete two-frame message at its own
  dial. All 22 slots completed with zero drops, failures or clipping.
  Tested a shared dial separately at startup on a loopback rtl_tcp
  receiver. Default bands and KiwiSDR presets are unchanged.
- **19 Dec, WSJT-X interoperability.** #123 rejects a time offset if
  the receiver's float conversion would produce infinity. The original
  parser and encoder each disagreed with Qt on 14,726 inputs in a
  32,768-packet trial. The accepted values keep their original bits.
  Used Qt on Linux with synthetic packets and no external listener.
- **19 Dec, WSJT-X announcements.** Revised #89 after a real local
  socket error showed that a planned Heartbeat could allow Status and
  Decode through even when the initial send failed. The listener now
  gets the retried Heartbeat first. Independent IDs remain usable.
  Passed all 11 sender tests and 80 loaded repetitions of three checks.
- **19 Dec, replay input.** Reproduced two losses at a damaged IQ pair.
  The reader discards earlier good samples in its last read, and a hard
  error skips complete slots held in the USB filter. A trial for #80
  recovered four messages from 15 seconds with real jt9. A recording
  one sample short yielded only the first FT4 message. Checking the
  reader separately with truncation and malformed pairs.
- **19 Dec, mono capture.** An attenuated FT4 fixture disappeared at a
  WAV peak of six counts. Compensating for the removed sideband restored
  it at 12 counts. Unconditional doubling clipped 22,499 samples on a
  bounded two-tone input. Capping gain per slot avoided this clipping.
  Testing more levels before proposing the change.
- **19 Dec, Kiwi fixture.** Updated #61 with a regression for a
  reasonless WebSocket Close. The fixture had treated it as an empty
  setup command. It now accepts the disconnect while still rejecting
  wrong commands. All ten multi-receiver tests and 200 loaded socket
  trials passed. The Apple Silicon failures on #52, #87 and #101 show
  an empty command but lack the frame type. No production change.
- **19 Dec, final Listen commands.** Updated #98 to handle Off and
  mute during a final read or while decoders and playback are finishing.
  Verified the same outcome with a failed read and with clean EOF.
  Passed 75 more checks on one CPU. The last applied revision travels
  to the audio worker once, when capture hands over the final drain.
- **19 Dec, hosted results.** All ten checks passed on #69 and
  #116 through #123. The earlier Apple Silicon failures on #52, #87
  and #101 are still visible. The fixture correction stays on #61.
- **19 Dec, damaged IQ files.** Keep the first file error until replay
  stops. An incomplete pair, a missing sample and a bad float can all
  leave good samples earlier in the same read. One reader change covers
  those cases. The 512-file sweep returned all 8,096,657 valid pairs,
  then stopped at 256 nonfinite values, 208 partial samples and 48
  whole-sample truncations. With the session drain, WAV export and
  clock checks in a local copy, 18 additional CLI trials kept every
  complete FT8 slot and reported the original error.
- **19 Dec, audio level checks.** At 17 stepped input levels the installed
  jt9 decoded the test FT4 call at seven levels before and eleven after
  the proposed mono correction. The ordinary IQ path matched all
  17,034,000 PCM samples and clipping counts from main. The threshold
  is specific to this recording and decoder.
- **19 Dec, [#124](https://github.com/EdmundLimBoEn/tdigi/pull/124).**
  Handle curl 16 and 92 after the AppImage stream cancellation on #69.
  Five TLS scenarios and 13 injected cases passed under Python 3.12
  and 3.14. No workflow or lock changes. The real upstream and
  complete AppImage build remain for hosted checks.
- **19 Dec, receive boundaries.** On a loopback rtl_tcp disconnect
  with a stray final byte, main discarded 12,320 complete pairs and
  delivered one of four expected FT8 and FT4 messages. The isolated
  fix delivered all four and the original error. A timeout returned
  the two complete pairs before the stall and never joined late bytes
  onto the broken sample. Startup and initial retune reads remain strict.
  A temporary combination with #59, #65, #79, #80, #101, #119 and the
  pending file and mono changes passed 28 source and session checks,
  both end-to-end trials and strict core and CLI Clippy.
- **19 Dec, CLI compatibility.** Rechecked 25 command tests, 11 audio
  exports and five replays in the combined CLI copy. A first-heard
  filter printed two messages while the WSJT-X listener still got all
  four. Slice identity and JS8 diagnostics survived. Strict Clippy
  passed. The combination checks made no changes to the PR branches.
- **19 Dec, [#125](https://github.com/EdmundLimBoEn/tdigi/pull/125).**
  A final audio failure was lost in both the worker and the desktop.
  Keep the first failure for active playback and avoid stale reports
  after Stop or a newer request. Four one-second CW replays delivered
  the expected H and 48,000 frames each with a scripted sink. Combine
  #73’s tail playback with one finish call and the device error check.
  Physical speaker output remains untested.
- **19 Dec, source error review.** A simulated IC-7760 reported a 1 Hz
  dial change at the end of a full FT4 slot. The first #80 extension
  still submitted that waveform. A typed tuning or clock failure now
  prevents a final drain. Six serial and mono trials passed, including
  a clean dial followed by audio loss. The correction needs a fresh
  workspace run before pushing.
- **19 Dec, live decoder lookup.** A CW-only start left #108’s first
  FT8 lookup inside the controller and TX configuration locks. The new
  test blocked on the prior #108 head. Running lookup during
  capture preparation let Stop return before the helper was released.
  Checking cancellation and changed decoder paths with #112.
- **19 Dec, [#126](https://github.com/EdmundLimBoEn/tdigi/pull/126).**
  The broadcaster had marked a planned Status as sent even if encoding
  or the socket failed. Loopback showed two Decodes arriving without
  a Status for a receiver one byte over the datagram limit. The updated
  sender counts both drops, retries Status and keeps other IDs active.
  Delivery beyond local socket acceptance remains unverified.
- **19 Dec, combined tests.** In a temporary copy with #52, #83,
  #106 and the pending #80 correction, 37 focused tests passed. Of 20
  simulated serial trials only matching USB and USB DATA3 produced
  the complete 90,000-frame waveform. A dial mismatch, LSB, malformed
  reply or loss of control blocked delivery. No physical rig was used.
  A second scratch copy combined #108’s revised lookup with #112.
  All 48 blocked-helper trials reached Idle before releasing the helper.
  Seven desktop and four core tests passed in that combination.
- **19 Dec, rtl_tcp setup.** Across 15 Ctrl-C trials the prior #59 head
  sent 46 configuration commands after cancellation. The revision sent
  none. Three delayed writes of 1.8 seconds each previously let all
  seven commands through. The new budget stopped after three. These
  were private loopback trials. Already accepted commands remain in
  effect. Full verification is pending.
- **19 Dec, [#127](https://github.com/EdmundLimBoEn/tdigi/pull/127).**
  With UDP initially off, the old sender missed the receiver state and
  could mark a live FT4 decode as off-air. Enabling sharing now announces
  quiet receivers in session order and skips stale slices. A listener
  received both dials before the first decode and preserved the FT4 ID.
  Five loopback cases passed 25 times on one CPU. No historical contacts
  are sent. The bounded queue can still saturate.
- **19 Dec, hosted checks.** All ten passed on #61 and #124. The
  existing failures on #52, #87 and #101 share the separate KiwiSDR
  fixture issue. The AppImage builds on #98 and #125 were still running.
- **19 Dec, receiver boundaries.** A combined KiwiSDR backoff and a
  1 Hz tuning change bypassed the first #80 guard. The new check gives
  the tuning fault priority. Twelve malformed or changed clock and dial
  cases passed. Two loopback tests also passed ten repetitions. A scratch
  combination of the updated #59 and #80 with #57, #65, #79, #86, #101,
  #119 and three pending receive fixes passed 39 focused tests, the
  incomplete-read and late-byte trials, 15 interrupted setups, the
  command deadline test, six serial scenarios and strict Clippy.
  With #57 and #86, the stalled-input test must use the shared failure
  cell. A separate ALSA restart simulation confirmed #86 kept resumed
  samples off the old clock in all eight trials.
- **19 Dec, retuning speakers.** An interrupted callback could play a
  fresh frame before prefill. A second retune could discard all 240 new
  frames along with 320 old ones. Both races reproduced in the actual
  consumer code. Debug and optimized checks each preserved 554,400
  stereo pairs over 240 retunes after the fix. Physical audio is untested.
- **19 Dec, KiwiSDR profiles.** Two spellings of one IP address could
  request additional receiver slots without consent. Twenty-four saved
  profile checks now distinguish shared hosts from exact password
  endpoints. Separately, a wide 30 m primary was checked at 12 kHz
  when another receiver was configured. Both 20,250 and 24,000 Hz
  failed before the first connection. Testing the narrow-server case.
- **19 Dec, closing Settings.** A single KiwiSDR selection could trigger
  the first JS8 helper check while the controller and TX configuration
  were locked. The old #70 applied the selection even though the window
  was closing. The new test cancels it and keeps the revision unchanged.
  Verifying the desktop command with both guards in place.
- **19 Dec, desktop close and KiwiSDR negotiation.** Tested the guarded
  close command under Xvfb with a stalled helper. The prior #70 took
  5.007 s and committed the cancelled settings. All ten revised trials
  kept revision zero and reaped the helper. Closing returned in 28–46 µs,
  excluding startup and cleanup. Separately, both receivers connected
  when the primary offered 20,250 or 24,000 Hz. An initial 12 kHz offer
  rejected the wide passband while CW kept running. Six trials of all
  four rate scenarios passed.
- **19 Dec, combining receive plans.** With #78, #81 and #99 together,
  hiding FT4 on the second receiver produced two FT8 plans on 20, 40
  and 160 m. The extra receiver's original FT4 dial was lost before
  the new band was resolved. Checking independent CLI behavior and
  working-frequency overrides. The primary rate correction also means
  the #99 preview test should accept +4 kHz at 24 kHz and continue to
  reject it on a 12 kHz extra receiver.
- **19 Dec, #128.** Verified 8,096,657 valid pairs, nonfinite values in
  either component, odd-byte and whole-sample truncation, cancellation
  and later growth. A paused CLI replay now fails on a whole-sample
  short read in both formats. Same-length edits can still go undetected.
  The latest #98 and #125 revisions also passed all ten hosted jobs.
- **19 Dec, combined KiwiSDR trial.** A regression preview failed before
  checking companions on the target band. After checking, all ten
  previews matched, including two custom working frequencies. Across
  ten combined branches, 61 core and 17 CLI tests passed, as did
  strict CLI Clippy, four rate trials and 24 slot-consent checks. The
  trial used a temporary source export. Its combined history is not
  part of any PR.
- **19 Dec, [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80) updated.**
  Pushed `9e9aa69` after fresh checks. Finish the previously captured
  part of a slot on a read failure only when the timestamps and dial
  are still valid. Checked the IC-7760 boundary with simulated CI-V,
  KiwiSDR with twelve invalid metadata combinations and the original
  real FT8 and FT4 recordings. Unfinished slots stay silent.
- **19 Dec, CLI band selection.** The earlier #81 connected an extra
  receiver six times unnecessarily. A first pass let a disabled FT8
  dial displace a valid FT4 companion at 7.083 MHz. Each of the three
  builds was checked against 13 two-server trials. The correction
  skipped the six connections and retained that companion. With #78
  in the temporary combination, all 18 live loopback trials passed,
  including previously hidden preset receivers. Nineteen combined
  CLI tests, strict Clippy and the four rate trials passed as well.
- **19 Dec, [#108](https://github.com/EdmundLimBoEn/tdigi/pull/108) updated.**
  Pushed `b77b45a`. Capture now does the first jt9 lookup after a
  CW-only start. The controller and transmit configuration locks are
  available for Stop while checking the decoder. All 48 interrupted
  trials kept the 14.050 MHz center. #112 handles prompt teardown
  during a running helper probe.
- **19 Dec, Stop during preparation.** Reusing a core controller let an
  old audio request survive Stop and re-enable before it obtained a
  permit. The test captured the cancelled audio on main. With a
  generation check, 2,048 requests held at the rate and stop-handle
  callbacks were rejected. The 256 fresh requests delivered exactly
  30,720 samples. These were in-memory loopback checks. The desktop
  currently creates a controller for each job.
- **19 Dec, status recovery.** Reproduced old Arm replies overriding
  Stop and failed polls hiding the release warning through the desktop
  handlers with simulated IPC. The revised status ordering passed
  all 33 JavaScript tests. Testing the serialized release flag, worker
  cleanup and late audio error path independently. No RF tests.
- **19 Dec, [#129](https://github.com/EdmundLimBoEn/tdigi/pull/129) opened.**
  Marked mono input now uses up to twice the gain before a slot is
  rounded, limited by its peak. Real jt9 recovered the quiet FT4 CQ
  at 1/48 scale and all 102 comparison IQ slot timestamps matched.
  The full checks passed. No hardware gain calibration was attempted.
- **19 Dec, hosted checks.** #126 and #127 passed all ten checks.
  On #108 at `b77b45a` the Apple Silicon job stopped after 298 passes
  on a disconnected channel in the unchanged IC-7760 simulator test.
  On Linux a 180 ms scheduling delay at thread creation reproduced
  the same file, line and error in 12 of 12 trials. All 12 with #56
  applied in a temporary copy passed under the same delay. The macOS
  scheduler was not observed directly. Keeping #108 independent.
- **19 Dec, Stop and status tests.** An Arm request waiting for
  configuration could accept consent after Stop returned. Moving
  the counter read before locking rejected it in all 256 trials and
  preserved a fresh Arm. No unintended transmission was demonstrated.
  The desktop session suite passed 120 times across two cancellation
  orders and cleanup failures. Simulated late audio errors failed only
  the affected request in 200 trials. Two overlapping desktop replies
  also needed ordering by the last successful status. All 35 JavaScript
  checks passed. These changes still await full verification.
- **19 Dec, release watchdog.** A 380 ms loopback acknowledgment missed
  a 250 ms watchdog yet returned success. The fix reports a watchdog
  fault after confirming shutdown. The same delay during audio close
  alone still succeeds. All seven delay and failure combinations
  passed five times. No RF, physical devices or real transmitter used.
- **19 Dec, [#130](https://github.com/EdmundLimBoEn/tdigi/pull/130) opened.**
  Return complete IQ pairs once before reporting a failed read.
  A stalled peer could not splice late bytes into the same stream.
  The first retained read still needs to succeed before confirming
  startup or a retune. Keep the progress count with #59's deadlines.
- **19 Dec, transmit integration.** Combined the pending Stop, audio,
  cleanup, status and watchdog changes with #56 and #108 in a
  disposable source copy. All 29 core and 19 desktop transmit checks,
  35 JavaScript tests and strict Clippy passed. Repeated the 2,048
  pending request cases and the seven release trials. Put the generation
  increment before the PTT call in the shared release function and
  keep the serialized flag checks together after the successful retry.
- **19 Dec, [#59](https://github.com/EdmundLimBoEn/tdigi/pull/59) updated to `30dde2d`.**
  A Stop during a configuration write could leave later commands running.
  Added a shared write deadline and cancellation checks. The CLI sent
  no further commands in 15 interrupted loopback setups. A slow peer
  exhausted the budget after three of seven writes. A command already
  accepted by the operating system can still take effect. Full local
  checks passed. Preserve #130's byte counts when combining the changes.
- **19 Dec, KiwiSDR profile checks.** An antenna-only edit changed
  receiver tuning on all 12 test profiles containing an explicit second
  receiver. Guarding the single-receiver upgrade preserved all 12 plans
  and passed all 23 settings tests. Previously lost settings cannot be
  recovered from the altered file. Full checks are queued.
- **19 Dec, radio replies.** The IC-7760 simulator returned a stale
  7.074 MHz reading after a malformed reply and a move to 14.074 MHz.
  All seven regressions, 29 focused tests and 3,849 malformed data
  cases now pass. A separate trial reproduced a fallback PTT OFF
  acknowledgment hiding a rejected mode change. Treat the two issues
  independently. No hardware was used.
- **19 Dec, hosted checks.** #80 and #128 each passed all ten checks.
  The previously recorded Apple Silicon result for #108 is unchanged.
- **19 Dec, [#131](https://github.com/EdmundLimBoEn/tdigi/pull/131) opened.**
  Stop invalidates requests already preparing an audio sink, even if the
  same controller is immediately enabled again. Verified both preparation
  callbacks, overlapping requests and repeated Stop cycles. Full local
  checks passed. This covers the reusable core API. The desktop creates
  a new controller for each job. No hardware was used.
- **19 Dec, [#132](https://github.com/EdmundLimBoEn/tdigi/pull/132) opened.**
  The smoke script now follows Cargo's executable path. The full Xvfb
  run passed without an app override, including all three mutation
  checks, live FT4 and FT8, settings, retuning and shutdown. All four
  Rust suites and 29 JavaScript tests passed. The host denied GPU
  access, so accelerated graphics remain unverified.
- **19 Dec, audio readiness.** A blocked input took five seconds to
  report a capture error on Ctrl-C. All 16 CLI startup trials now stopped
  normally in 49–58 ms. The first fix still held a silent serial port for
  two seconds. Checking the startup token around CI-V transfers brought
  that down to 50–53 ms in 16 trials. A native call can still outlive
  the wait. When the ALSA configuration reader itself was stalled, the
  CLI reported cancellation in 48 ms and process shutdown waited for the
  reader. With #57, #64, #80 and #86 in a temporary copy, 32 tests,
  strict Clippy, stalled-input and clock-gap checks passed.
- **19 Dec, CI-V integration.** With the pending radio and startup
  fixes plus #52, #80, #83 and #106, 67 tests and strict Clippy passed
  in a temporary copy. All 96 OFF and 3,849 malformed payload cases
  passed. Without #106, leaving the stream open after three bytes
  can panic the existing simulator. One low-priority USB trial under
  load ended with a capture error before the mode change. Both a
  slower synthetic producer and the original producer at normal
  priority passed all 12 scenarios. Real hardware remains untested.
- **19 Dec, [#133](https://github.com/EdmundLimBoEn/tdigi/pull/133) opened.**
  An Arm command blocked on settings could survive Stop. Both desktop
  commands now read the Stop counter before taking the configuration
  lock. The original test reproduced stale arming. All 256 corrected
  trials and full local checks passed. No unintended transmission was
  observed. #131 handles requests already in the core transmitter.
- **19 Dec, hosted checks.** #129 and #130 passed all ten checks.
- **19 Dec, address collision.** A CI-V radio and controller at the
  same address let a simulated write satisfy a dial read. The
  original session sent 1,259 invalid requests and misread 252
  dials in 65,536 endpoint trials. With the pending address check,
  62,750 valid pairs passed and all 2,786 invalid pairs failed
  before transport access. A pseudo-terminal confirmed that the
  real CLI stopped addressing E0. Repeating the sweep with #52,
  #80, #83, #106 and the pending radio patches passed, along with
  80 focused tests, strict core Clippy and the OFF and malformed
  reply trials.
- **19 Dec, [#134](https://github.com/EdmundLimBoEn/tdigi/pull/134) opened.**
  Recheck the playback generation before consuming a sample and after
  taking the queue snapshot. One interleaving played a fresh frame
  early. A second discarded the first 240 frames at the new frequency.
  Both regressions and the five-rate stereo comparison passed along
  with the full local checks. No physical speaker was involved.
- **19 Dec, hosted results.** All ten checks passed on #59 at `30dde2d`.
- **19 Dec, desktop IC-7760.** With a simulated serial port and a
  virtual ALSA input, source selection failed on ten preset dials
  across Main and Sub. Both off-preset trials worked. Restricting
  audio band plans to the radio's actual dial passed all 12, including
  the saved FT8, FT4 and CW modes and the selected channel.
- **19 Dec, KiwiSDR settings.** [#135](https://github.com/EdmundLimBoEn/tdigi/pull/135) limits the automatic FT8 upgrade to a single receiver. The original migration moved a 14.074 MHz primary and a 14.030 MHz companion to 14.0785 and 14.0593 MHz. All 12 offline antenna changes now preserved both dials, modes, offsets and secondary names. Already overwritten values cannot be recovered.
- **19 Dec, device selection.** A rescan changed the chosen SoapySDR receiver in 72 of 96 permutations. Removing one audio input in 96 trials with identical labels substituted the default every time. The candidate preserved all 96 Soapy selections and required an explicit choice for every removed audio input. The 38 JavaScript tests passed. In a separate IC-7760 trial a blocked ALSA reader led to a late serial request and a saved receiver. The picker deadline returned in 5.003 s and issued no late request. Direct controller cancellation took 43–45 ms. A blocked driver can retain one worker, and the desktop configuration lock can still delay window close on main.
- **19 Dec, input formats.** Seven of ten virtual ALSA PCM formats passed inspection but failed to open. The proposed dispatch passed all ten and rejected unsupported DSD before use. Reversed-channel trials verified 48,000 stereo frames including padded 24-bit data. Full verification and combined audio checks remain.
- **19 Dec, decoder boundaries.** An RTTY read error or gap shortened a complete `CQ TEST 73` to `CQ TEST 7`. Checking the filter drain in #80. The separate PSK31 end-of-file case stays open. Across 384 alignments, deciding 12 samples early recovered all complete endings but also accepted every one-sample-short control. Some recordings were identical at the sample level, so there is no safe threshold change from this evidence.
- **19 Dec, closing the picker.** [#70](https://github.com/EdmundLimBoEn/tdigi/pull/70) at `956444b` now releases the transmit configuration lock while an idle picker reservation protects selection. Close previously waited 5.007 s and applied the receiver. Ten real Tauri command trials under Xvfb returned from the guarded close call in 28–46 µs, kept revision zero and reaped the helper. Timing excludes app startup and worker cleanup. No WebView or radio was used. Hosted checks passed 10/10 for #131, #132 and #133.
- **19 Dec, RTTY.** Reproduced the final character loss at five alignments spanning 12, 24 and 48 kHz. At 12 kHz the filter held 475 samples. Draining before a gap or hard error recovered the final `3` in all five cases. A recording cut 300 samples short still ended at `7`. Resumed text had a fresh clock and shift state. At capacity, a contiguous tail now joins the newest queued block without removing an older block. A separate 48-sample segment stayed separate and counted as one drop. Thirteen distinct focused tests passed. Full verification remains before updating #80.
- **19 Dec, imported modes.** Working-frequency rows for JS8, RTTY, PSK31 and Olivia currently inherit the jt9 decoder. Checking all JS8 speeds and hidden profiles. Holding the other modes because the monitored desktop can panic while delivering their first live text. #32 and #44 address that separate issue.
- **19 Dec, award indexing.** [#136](https://github.com/EdmundLimBoEn/tdigi/pull/136) stores each distinct band and mode label once. A mixed-case store exposed a mismatch with direct lookup. After correcting it, all 7,260 comparisons passed. For 12,000 combinations across 100,000 contacts, peak requested heap fell from 1.90 to 0.81 MB and build allocations fell from 400,042 to 58. Deliberately unique labels slowed builds and lookups, though build, query and drop together still took less time.
- **19 Dec, compatibility trial.** Made a disposable source copy for checking the interaction of 133 independent changes, including candidates still awaiting full verification. No Git history is involved in the comparison. The baseline is `7a47238`. Reconcile the overlapping tests, CLI option handling, CI-V bus, audio queues and cancellation paths there. The review table continues to count only independently verified PRs.
- **19 Dec, stale IC-7760 replies.** [#137](https://github.com/EdmundLimBoEn/tdigi/pull/137) checks the payload before releasing the driver’s exchange lock. A malformed reply once left a real 7.074 MHz answer waiting for the next read even after a change to 14.074 MHz. Seven failing simulator regressions now pass. Unverified release remains an error. Physical equipment and transverters remain untested.
- **19 Dec, shared-dial JS8.** The four JS8 speeds decoded the same known message at 650, 1,250, 1,800 and 2,400 Hz on one 14.078 MHz dial. All 22 slots ran without drops or failures. The trial used recorded signals and the real helper programs.
- **19 Dec, combined audio.** The disposable joint audio build passed 33 core tests, three CLI tests and strict Clippy. Ten virtual ALSA PCM formats produced the expected 48,000 stereo frames, including nonzero 24-bit padding. DSD was rejected. Real devices remain unverified.
- **19–20 Dec, interruption and restart.** An agent reported a usage limit at 19:32 UTC. Work resumed at 00:05 UTC. The four interrupted verification sessions no longer had exit records. Restarted all four on unchanged commits. The hosted checks for #70 and #134 through #137 each passed 10/10.
- **20 Dec, combined IC-7760 selection.** Checked the idle transmit reservation and picker timeout together using Tauri, Xvfb, a private D-Bus, a blocked ALSA configuration pipe and a pseudo-terminal. In six trials the picker returned cancellation in 38–47 ms after the close request. No late serial command or save. With the driver available all 12 virtual receiver selections passed. The combined copy passed 28 desktop tests, 56 core tests and strict desktop Clippy.
- **20 Dec, #80 and #74.** A KiwiSDR message carrying both a backoff and a changed tuning offset lost the backoff on the first error. The #80 candidate now skips the untrusted samples and exposes the receiver notice through the error source. Twenty focused tests passed, followed by 30 repetitions of both protocol tests. In the combined source copy, daily limits and operator kicks paired with invalid clocks both stopped after one connection, without exposing the address or operator text. When combining #80 and #83, use `CaptureInvalidated::new` on all live dial and mode errors. For #91, pass the fixture sample rate to the RTTY gap test.
- **20 Dec, combined CLI.** The disposable copy built with strict workspace Clippy including SoapySDR. Nine malformed invocations and nine offline replays passed. Local display filters preserved 17 replay decodes on UDP. A two-receiver run displayed one first-heard entry while both client IDs delivered three raw decodes and two Close packets. The copy exercises code only. Combine each CLI option's usage documentation and string inventory separately.
- **20 Dec, ordering checks.** An idle status read during Arm can arrive after a successful command. Both reply orders failed the original display trial. The candidate sequences snapshots under the session lock and preserves the Stop barrier. All 36 desktop JavaScript tests passed. A separate queued WSJT-X destination change can lose quiet receivers before a worker starts. Reproducing that case against #69.
- **20 Dec, [#138](https://github.com/EdmundLimBoEn/tdigi/pull/138) opened.** Compare the PTT confirmation time to the same deadline used by the watchdog. Holding the transmit lock during release used to hide a missed deadline. Seven simulated release and audio cases passed five times each. An unconfirmed output still takes precedence. This checks software acknowledgments only.
- **20 Dec, [#139](https://github.com/EdmundLimBoEn/tdigi/pull/139) opened.** A 14.074 MHz FT8 selection also tried to listen for FT4 at a 6 kHz offset. The fixed band plan uses the enabled, visible modes at the actual dial for IC-7760 audio. Tested selection, save and reload with a simulated serial port and virtual ALSA input. The off-preset fallback remains unchanged. Physical audio and CI-V remain unverified.
- **20 Dec, WSJT-X queue.** The initial #69 follow-up kept a quiet FT8 receiver ahead of FT4 but sent a stale or duplicate first Status after 84 of 120 switches. Applying the queued updates together fixed all 120. Retain only the receiver identity from a discarded Decode when it is the first event for a slice. A later disable now counts that dropped message just once. All 21 direct sender checks passed, including 12,960 decodes across 7,776 station and session sequences. Full verification remains before updating #69.
- **20 Dec, transmit display.** For nine Rust session tests and 36 desktop JavaScript tests the new snapshot order kept later state visible. An additional 1,080 permutations passed. The desktop now reads the release warning from the session directly in this candidate.
- **20 Dec, [#140](https://github.com/EdmundLimBoEn/tdigi/pull/140) opened.** Check the CPAL error flag after the controller releases PTT and closes the audio stream. A late error previously led to a false success. A second waveform through the same simulated controller still completed. Used loopback and a private ALSA null device. An interrupted stream with unknown buffer contents is a separate case.
- **20 Dec, [#141](https://github.com/EdmundLimBoEn/tdigi/pull/141) opened.** A CI-V dial write could pass for a read answer when the radio used the controller’s ID. Validate distinct unicast endpoints before opening the port or sending a command. RTS and DTR releases remain independent. The joint CI-V review confirmed the guard in #52’s shared bus, including the fallback OFF path. No physical device was used.
- **20 Dec, #133 follow-up.** The installed Tauri 2.13.0 script retries a failed command response through another transport. An Arm accepted before Stop could then run again. With the original command handlers under Xvfb all 64 retries re-armed the test session. Binding the request to the session number visible before confirmation rejected all 64 and all 320 stale or malformed Send trials. Fresh consent still worked. The synthetic controller had no PTT provider. The browser-side test used the installed Tauri scripts and a simulated transport. This is a candidate pending the full local checks.
- **20 Dec, interrupted output.** A CPAL stream can close with an unknown amount of audio still buffered. A later Stop retries PTT but cannot establish when that audio finished. Preserve the block on re-arming. Investigate the status and recovery options separately from #140.
- **20 Dec, Apple Silicon on #138.** The job stopped after 300 passes at `source/multi_kiwi/tests.rs:149`. The expected setup command was `SET AR OK in=12000 out=48000` and the received string was empty, as on #52, #87 and #101. The log does not identify the WebSocket frame. An isolated copy of #138 with just #61's fixture passed all ten multi-receiver tests and both new watchdog tests on Linux. The distinction between empty text and Close passed 40 more times on one CPU. Kept the hosted failure visible and the two PRs independent.
- **20 Dec, consent and cancellation.** The #133 follow-up passed all 13 desktop session tests, 30 JavaScript tests and 256 more settings-lock trials. The IPC script retained exact decimal request numbers across seven starting values. A separate audio check is looking at Stop before the first waveform frame reaches a callback. Once any frame could be in the hardware buffer, closing the stream alone does not confirm that output stopped.
- **20 Dec, Stop before playback.** Confirmed the distinction in a private simulator with #140's final error check. After closure and successful PTT release, Stop can clear the audio fault if no waveform frame ever reached the callback. In 20 runs of four cases each, only the zero-frame case could enable a new transmission. The rest stayed blocked. Across 60,000 independent callback races all 35,497 classified as never started produced silence. Full local checks are next.
- **20 Dec, preview bandwidth.** #99's original preview test relied on validation treating every primary as 12 kHz when extra receivers were present. With the separate bandwidth change, +4,000 Hz is valid on a 24 kHz primary. The revised eight tests passed both independently and together. Six more paired rate and offset trials checked the two dials, rejection of invalid offsets and private output. A stalled preview was reaped at ten seconds. The changes are queued for full verification.
- **20 Dec, [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80) updated.** `8633093` recovers the complete RTTY character at five clip boundaries. A truncated recording still stops at `7`. The new work preserves queued audio and nested receiver notices. Monitored live text remains limited by the existing event queue. When combining with #32 or #44, revisit the RF-context guard once that queue accepts tagged text.
- **20 Dec, IC-7760 restart.** Caught a regression before opening the startup PR. In all four changed-frequency tests the cancelled request's 14.074 MHz reply verified a new 7.074 MHz connection. A worker now finishes just its outstanding command. A retry waits for that port to clear. All 16 changed and unchanged trials passed, including immediate retries. Stop still returned in about 50 ms. Restart verification now includes a stalled audio worker and 450 repeated startup tests. Repeating the full checks on this version before publication.
- **20 Dec, [#142](https://github.com/EdmundLimBoEn/tdigi/pull/142) opened.** Track OFF replies on fallback and handle drop. If the exchange cannot be tracked, require resynchronization even after a partial write. This keeps the release deadline. A late response leaves physical state unknown, and a fresh caller budget still permits an OFF attempt. Checked 96 simulated exchanges, 20 enforced deadlines and a separate 96 cases combined with #106’s parser fix. No hardware or RF.
- **20 Dec, [#143](https://github.com/EdmundLimBoEn/tdigi/pull/143) opened.** Seven of ten enumerated PCM formats could pass inspection and then fail on open. Common dispatch now covers PCM inspection and capture. Checked both channels and the clock across 48,000 virtual 24-bit stereo frames. A physical 64-bit integer source, hardware and other operating systems remain untested.
- **20 Dec, startup and retry.** Four late replies beyond the old CI-V deadline could still satisfy a waiting retry. The revised startup guard fails all four retries without sending another request. Six stalled-input retries waited to read the dial until the old input closed. All 16 Ctrl-C tests returned in 50–54 ms, with a silent port held by its worker until its two-second deadline. ALSA blocked on its own configuration can delay process exit after cancellation. Checking equivalent device names and overlapping picker probes before publication.
- **20 Dec, KiwiSDR consent.** Short numeric addresses such as 127.1 could bypass the shared-slot check. Tested 51 profile cases on both versions with sockets disabled. The numeric parser agreed with the Linux numeric-only resolver for all 35,203 generated inputs, including 10,738 valid forms. No DNS or receiver traffic.
- **20 Dec, hosted checks.** All ten checks passed on #139, #140 and #141. Apple silicon on #138 encountered the existing empty KiwiSDR fixture message. The isolated #138 and #61 combination passed the focused suite and 40 single-CPU repetitions. The failure log did not identify the WebSocket frame type.
- **20 Dec, receiver selection.** [#144](https://github.com/EdmundLimBoEn/tdigi/pull/144) covers input selection, port open and dial read with one five-second deadline. A late driver return cannot start a new stage. One stuck native call can prevent another probe until it returns. A pseudo-terminal, an ALSA FIFO and the desktop controller reproduced the original late write and verified the retry path. No hardware involved.
- **20 Dec, desktop Stop.** Updated [#133](https://github.com/EdmundLimBoEn/tdigi/pull/133) to `24e2f00`. Tauri can retry the original Arm using a second transport. Each request now carries the number shown before the operator gave consent. Stop and every accepted Arm advance it. The real commands under Xvfb, Tauri fallback, and 256 settings races all passed, including counters above JavaScript’s exact integer range. No hardware or RF.
- **20 Dec, transmit cleanup.** [#145](https://github.com/EdmundLimBoEn/tdigi/pull/145) separates a transmission’s result from the release warning. A successful automatic retry no longer changes a worker failure to Stopped. Tested both receiver-loss orderings, panic, late release and Stop during retry on loopback and simulated IC-7760. The app still blocks another job while release is uncertain.
- **20 Dec, combined check.** Reconciled the overlapping code from 133 independent branches in a disposable export. A primary Kiwi can negotiate 24 kHz while an extra stays at 12 kHz. Corrected the preview test that assumed 12 kHz for both. All 713 debug tests, 598 release tests outside the desktop, 101 desktop release tests, 723 with SoapySDR, 59 JavaScript tests and five strict Clippy runs passed. This included the earlier revisions of several active changes. Nine malformed CLI requests, nine replay variations and 17 loopback UDP decodes also passed. The export has no Git history and is never the base of a PR.
- **20 Dec, alternate device names.** Switching between default and a case variant of alsa:default previously bypassed startup coordination in six of six attempts. All six retries now wait for the old probe before a serial query. Six inspections then returned 48 kHz stereo. Windows COM aliases exercised on Linux still need Windows hardware verification.
- **20 Dec, scale labels.** Two desktop regressions exposed ambiguous JS8 speeds and Olivia variants on a shared dial. All 45 successive selection checks passed with the proposed labels, plus the three focused cases on a temporary combination with #39. No marker position or zoom changes.
- **20 Dec, decoder UTC.** The public jt9 parser panicked at the upper date boundary. Printing a decoded record panicked at the lower boundary. Three of four new tests failed on main. Checked conversions now guard the parser and both decoder backends. The public API sweep passed 28,790 FT8 and FT4 cases at 2,879 minute offsets. It preserved 23,034 UTC values and rejected the remaining 5,756 cleanly. Manual records still print the original offset when required.
- **20 Dec, ADIF profiles.** One valid Olivia profile prevented a mixed log from saving. Validated the 20 [ADIF 3.1.6 submode names](https://www.adif.org/316/ADIF_316.htm#Submode_Enumeration) with exceptional separators against their parent modes to avoid crediting an FT8 contact as Olivia. The offline disk trial covered seven QRZ confirmations, repeated imports, source removal and 3,940 malformed inputs. Rejected saves preserved the original bytes. In #136’s index, keep the profile and parent loop when assigning numeric mode keys.
- **20 Dec, Qt client IDs.** The earlier #120 checks missed [Qt’s UTF-8 conversion of the client ID](https://github.com/WSJTX/wsjtx/blob/ccdfaf3c1c109010d15399674ce278167cfde848/Network/NetworkMessage.cpp#L125-L128). Qt removed six leading byte-order marks, leaving one ID empty. Rust and JavaScript now trim leading marks together. All 2,264 inputs agreed and Qt preserved 2,622 base and secondary IDs. Full checks on the revision are queued.
- **20 Dec, transmit warnings.** A separate draft distinguishes uncertain audio output from PTT release. Held for revision. A status-only warning could disappear during a failed refresh. Its extra cleanup lock also conflicts with the concurrent Stop cases in #145. A closed stream cannot prove that previously submitted frames have drained.
- **20 Dec, transmit playback.** #146 separates Stop before any waveform frame from a Stop during playback. An ALSA null output and four controller boundary cases confirmed that even the first zero-valued frame still requires drainage. In #140 keep the late callback check together with #146’s shared state constructor. No real audio or PTT was used.
- **20 Dec, IC-705.** The [operating manual](https://www.icomfrance.com/uploads/files/produit/not-IC-705_ENG_Basic_3-en.pdf#page=38) specifies FIL1 for WFM. The current #52 head accepted four invalid reads and four invalid writes. The local revision passed all 20,480 mode, filter and VFO cases and another 131,140 frequency checks. Hardware remains unverified.
- **20 Dec, #69.** Updated to `3f3c39b`. A quiet receiver could lose the base ID during a listener switch. The first repair retained the receiver but gave a stale or duplicate Status in 84 of 120 cases. All now passed, including a Decode arriving before its first SliceState and repeated switches while a dropped Decode was still waiting. The 12,960-decode station-order trial passed again. #127 still owns reconstruction when sharing begins from a disabled session.
- **20 Dec, #147.** Stop now releases the caller even if an audio input or IC-7760 driver blocks. An outstanding CI-V query can still run to its deadline. Waiting retries must never trust that query as their own dial check. Verified with two ALSA fixtures, repeated serial restarts and input aliases. A permanently blocked native call can still hold its device. The COM spelling checks ran on Linux. No physical radio, sound card or Windows test.
- **20 Dec, fixed-width fields.** The jt9 and JS8 trial caught exponent notation in the time column and a space that silently shortened −12 dB to −1 dB or 1,500 Hz to 150 Hz. Four new tests failed before the respective fixes. The public API trial classified 164,700 candidates. The shared routine recovered 110,999 integer reports and frequencies and rejected 555,030 damaged rows. All numeric values matched the original on 101 actual candidates and 12,000 records from Fortran. Full checks are queued.
- **20 Dec, transmit controls.** The status recovery draft still allowed Arm on a failed status read and opened the confirmation prompt during Stop. Reproduced three cases using the IPC button handlers, including a repeated Stop. All 16 button cases, 37 JavaScript tests and 1,080 reordered replies passed after the correction. When combining with #133, retain both the request epoch and the sequence of observed states.
- **20 Dec, #148.** Added shortened and legacy numeric IPv4 forms after `127.1` and `127.0.0.1` still counted as separate hosts. Kept password matching exact. The consent check also covers expanded IPv6 and IPv4-mapped spellings. DNS aliases remain outside this offline check.
- **20 Dec, [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99) updated.** At `223157e` the eight preview tests work with either version of the receiver bandwidth checks. A 24 kHz primary and a 12 kHz extra have different usable offsets. All preview subprocesses now have a deadline, including invalid profiles.
- **20 Dec, release ordering.** A successful cleanup could permit Arm while an earlier Stop was still waiting for a reply. An extra reference now keeps the job active until every release returns. The revision for #145 passed 17 targeted tests, 2,040 repeats and 96 combinations of three Stop requests and worker cleanup.
- **20 Dec, output warnings.** Removed the extra cleanup lock. The audio-only warning now remains visible in Settings and survives a failed refresh. WebKitGTK under Xvfb checked the warning and retry at three scroll positions and three sizes down to 480 × 520. Both Rust regressions passed 80 times on one CPU. Audio devices and the IPC responses were simulated.
- **20 Dec, stream flags.** [The upstream binding change](https://github.com/kevinmehall/rust-soapysdr/pull/44) remains open. The pinned Rust API still returns only the count and timestamp. A valid short block alone cannot establish a gap.
- **20 Dec, combined checks.** The second disposable run passed 721 debug tests, 600 release tests outside the desktop, 105 desktop release tests, 731 release tests with SoapySDR, 64 JavaScript tests and five strict Clippy runs. For the next pass, added the decoder, award, Qt, IC-705 WFM and transmit revisions to this copy. These results supplement each branch’s separate checks.
- **20 Dec, receiver rescan.** A same-serial Blog V4 Lite inherited a Blog V4 choice. In a separate restart test RX 1 reset to RX 0, and a missing IC-7760 audio input fell back to System default. All three errors required clicking Select source. Holding the rescan change for first-scan and model checks.
- **20 Dec, receiver state.** Moving an already retuned generic SoapySDR source into a new session can discard its decoding pause. Investigating this public API path with a local receiver. An ordinary initial rtl_tcp connection must still decode.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) updated.** `92d5a83` enforces FIL1 for wide FM on both VFOs. The 20,480-case wire test includes 80 valid settings. No invalid selection sent a command. The 131,140 frequency cases passed again. All 40 focused protocol tests passed. A normal rejection of a secondary VFO command still permits a selected VFO read. Testing was simulated throughout.
- **20 Dec, receiver picker.** The new code kept the intended channel in 432 model and serial combinations and 90 audio trials. The virtual SoapySDR device confirmed the model supplied to Settings. With WebKitGTK under Xvfb the form retained the requested receiver through 16 reorderings. The replacement model and missing input both required explicit choices. All 42 JavaScript tests passed on the new version. Repeating the workspace suites before opening this PR.
- **20 Dec, reusing receivers.** Before the proposed fix, a new session on an already retuned rtl_tcp source decoded a Morse H at an unconfirmed frequency. The new test decoded H on fresh connections only, including 20 repeats on one CPU. The virtual generic SoapySDR receiver still allowed listening and paused labelled decoding. The same test with verified RTL-SDR tuning continued decoding. This affects a library caller passing an existing receiver into a session.
- **20 Dec, [#149](https://github.com/EdmundLimBoEn/tdigi/pull/149).** Saved working frequencies previously sent JS8 to jt9. Normal, Fast, Turbo and Slow now select the JS8 decoder and have distinct slice names even at one dial. Real JS8 helpers decoded the four simultaneous synthetic stations. A loopback rtl_tcp run sent the expected tuner commands and left the profile intact. This leaves the default plan and separate KiwiSDR presets unchanged. When integrating the scale labels, keep the decoder’s speed as well as the unique slice name.
- **20 Dec, [#145](https://github.com/EdmundLimBoEn/tdigi/pull/145) updated.** An operator could arm again while an earlier Stop was still waiting for release. At `c5f8d27` each outstanding attempt keeps the job alive. The last failure still requires another Stop. Exercised three overlapping Stops and worker cleanup in all six return orders with all 16 result combinations. All 96 trials passed. The 17 session tests also passed 120 times, half on a single CPU. These trials used simulated outputs only.
- **20 Dec, overlap review through #149.** Checked all 4,753 pairs of published code PRs and compared each published branch with the other 17 open PRs at `7a47238`. The [file conflict list](#file-conflicts-in-the-published-branches) records the 66 conflicting pairs. Four involved only documentation. #112 and #45 each change decoder discovery. The #26 and #29 files listed there already needed manual work against main. Hosted checks all passed for #146, #147, #148 and the revised #69.
- **20 Dec, [#150](https://github.com/EdmundLimBoEn/tdigi/pull/150).** A rescan no longer silently selects another receiver or a default audio input. A unique driver, serial and model match keeps the channel, including the first scan after startup. Ambiguous and missing choices need a new selection. Tested with virtual SoapySDR, simulated audio inputs and the real Settings form under WebKitGTK. No physical device was used.
- **20 Dec, [#149](https://github.com/EdmundLimBoEn/tdigi/pull/149) Apple Silicon.** The profile tests passed. The KiwiSDR mock saw an empty string at setup line 149. Holding the fifth connection just after identification reproduced that failure on Linux in three of three runs. Each raw frame was a reasonless WebSocket Close. With #61’s fixture the same three trials passed. The primary connection kept decoding, with retry delays of 150, 300, 400 and 400 ms. The hosted log alone does not identify the raw frame. All hosted checks passed on the revised #99.
- **20 Dec, low sample rates.** AM and narrow FM defaults could exceed the usable band at supported rates. The desktop candidate passed 1,133,838 choices across all 63,761 supported rates and three tuning capabilities. The real controller and planner accepted all 1,383 sampled requests. On the matching #119 revision, 74 valid WAV exports recovered the 1 kHz signal and 116 invalid requests created no output.
- **20 Dec, local QRZ data.** A timestamp file replaced by a pipe blocked opening QRZ settings. The #101 revision uses the same regular file check and caps this read at 64 bytes. A separate failure after clearing cached QRZ contacts and before completing a credential change can cost the operator that cache. Restoring it blindly could associate another account’s contacts with the new identity or overwrite an import. Deferred recovery pending a way to verify ownership across keychain failures.
- **20 Dec, [#151](https://github.com/EdmundLimBoEn/tdigi/pull/151).** A local timestamp near year 0000 or 9999 could panic in a decoder or while printing a result. Checked UTC conversion now protects both helper launch paths and the public jt9 parser. A manually constructed decode can still display its original offset. Checked all 2,879 whole-minute offsets in the supported range.
- **20 Dec, spot age.** PSK Reporter could send data more than 900 seconds old after a delay, suppress fresher observations of the same call or export a future slot. An initial fix could wait too long after UTC corrected silently. With both corrections the three scenarios passed 12 times each on one CPU. The independent IPFIX reader recovered all 1,536 eligible observations in order from 47 loopback packets while the other 512 expired.
- **20 Dec, Listen passbands.** The lower RF limit and default width fixes need to work together. Separately enforcing a positive lower limit made a narrower WFM filter unreachable on a 100 kHz recording and left an invalid edit in a queued Off request. Testing one desktop change for mode choices, manual edits, clicks and keyboard entry. Reusing the existing messages. Also checking exact low-frequency offsets in #119.
- **20 Dec, [#120](https://github.com/EdmundLimBoEn/tdigi/pull/120) updated.** An ID that started with a byte-order mark could arrive as a different ID or an empty string. The form and Rust now remove leading marks consistently. At `40be4f9` Qt 6.4.2 preserved all 2,622 tested IDs. Internal and trailing marks remain intact. All ten hosted checks passed for the latest IC-705 and transmit cleanup heads on #52 and #145.
- **20 Dec, [#152](https://github.com/EdmundLimBoEn/tdigi/pull/152).** A wider primary receiver was being validated at 12 kHz whenever an extra receiver was present. Read the primary’s saved sample rate, keep the default for extras and recheck the negotiated rates. Verified both sockets and the expected tuning commands at 12,000, 20,250 and 24,000 Hz. No public receiver contacted.
- **20 Dec, review guide through #152.** Checked 5,050 pairs of published code branches. The two additional conflicts since #149 are both documentation edits. #151 and #105 add decoder messages at the same place. #152 and #74 update the WebSDR guide. No new source overlap with the 17 earlier PRs.
- **20 Dec, Listen verification.** At three sizes, WebKitGTK accepted all 60 requests, including 21 Off actions. Across 204,204 clicks, 3,264 drags and 2,856 typed frequencies, the 7,009 sampled form requests passed Rust validation and planning, including 576 simulated retunes. The #119 revision rejected all 16 invalid low-frequency WAV cases without creating a file. Before the guard, 14 produced output. The 16 valid neighbors retained their expected tones.
- **20 Dec, combined checks.** The third disposable run passed 740 debug tests, 616 release tests outside the desktop, 108 desktop release tests, 750 release tests with SoapySDR, 73 JavaScript tests and five strict Clippy runs. Added the updated Listen controls, WAV limits, spot age and QRZ reader to that copy. All 84 JavaScript checks passed, including the separate transmit event ordering test.
- **20 Dec, [#151](https://github.com/EdmundLimBoEn/tdigi/pull/151) Apple Silicon.** The new decoder checks passed. The run finished with 302 passed and one failure in the unchanged Kiwi reconnect test. The server read an empty string instead of `SET AR OK in=12000 out=48000` during setup, the same symptom as #149. The log cannot distinguish an empty text message from a reasonless Close. Keep [#61](https://github.com/EdmundLimBoEn/tdigi/pull/61) separate.
- **20 Dec, [#153](https://github.com/EdmundLimBoEn/tdigi/pull/153).** A delayed Arm reply could hide a more recent Stop. A failed refresh could also leave Arm enabled. Session observations now carry their order and release state. A failed in-window Stop keeps the warning until a successful retry. Keep #133’s backend request check when combining them. Tested simulated IPC and controllers, without RF.
- **20 Dec, retry and diagnostic checks.** A send failure at the 900-second limit exposed a second PSK Reporter loss. Before the correction only W3ABC reached the loopback receiver. At `d35ad03` the packet also carried the two fresh replacements without changing queue order. Verified nine spots in five timing packets and all 1,536 eligible reports under load. In the CLI status candidate, quoted JSON credentials reached the terminal. Six loopback trials at `9cdf0ed` confirmed three redactions and preserved three ordinary warnings.
- **20 Dec, [#154](https://github.com/EdmundLimBoEn/tdigi/pull/154).** A confirmed PTT release can still leave audio running. The controller now distinguishes an audio-only failure. A simultaneous PTT failure takes priority. The main window and Settings show the warning and still permit Stop. Keep #153’s request order and #145’s terminal status when integrating. A separate cleanup mutex introduced a lock cycle in a disposable comparison and was dropped. The renderer used simulated IPC and no hardware.
- **20 Dec, [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101) updated.** The same file check now protects the desktop QRZ last-sync reader. A writerless timestamp blocked for five seconds under the old guard. The revised code rejected it promptly, limited the eight-megabyte test file to a 64-byte read and preserved valid timestamps at the boundary. No online accounts or real credentials were used.
- **20 Dec, CLI line output.** The first draft panicked writing to a closed pipe and lost the final text on a failed write. `10753c6` passed eight closed and full output cases, four Ctrl-C trials and a corrupt-input replay. Ten configs gave the same 18 lines as desktop reports from the disposable combined copy. Grouping is opt-in for replay. Live reception needs a separate rule for flushing text during quiet periods.
- **20 Dec, smoke cleanup.** All desktop assertions passed on the combined copy, then the private document portal was still mounted when cleanup ran. All three existing smoke traps attempted early removal under a delayed D-Bus shutdown. The candidate passed 27 trials with real private portal sessions, missing and stuck mounts, forced deletion failures and status preservation. Retesting with the complete application.
- **20 Dec, [#155](https://github.com/EdmundLimBoEn/tdigi/pull/155).** Exponents, malformed padding or a lost final digit could produce believable but incorrect timing, SNR or frequency. Both decoder readers now share the field rules. Checked the installed and packaged jt9, JS8 at four speeds and real Fortran output. Third-party helpers that emit a different format may now fail the slot. Keep #67’s separate control-byte checks.
- **20 Dec, [#156](https://github.com/EdmundLimBoEn/tdigi/pull/156).** Mode selection uses the available bandwidth and positive RF limits. A 12 kHz recording now accepts AM at ±4,600 Hz. A 15 kHz recording accepts NFM at ±5,550 Hz. An invalid manual edit stays out of the next Off request. Real WebKitGTK used simulated IPC. The paired #119 CLI check keeps the user’s exact signed offset.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) follow-up.** A duplicate TCP acknowledgement hid a rejected split change and a pseudo-terminal supplied a stale 7.074 MHz reading. The first fix waited for unfinished idle frames and blocked a valid exchange. The revision drains only available bytes and rejects ambiguous overlaps. A Stop during the final input check initially allowed the simulator to key. Moving permit validation after that read prevented it. `1432799` passed 58 focused tests, 400 repeated cases, 30 split points and 23,970 frame partitions. The simulator received OFF in all four failed-input cases. The driver correctly reported unconfirmed release. Full independent checks are next.
- **20 Dec, combined replay and smoke.** After the cleanup fix both private Xvfb runs completed without leaving a smoke directory. The full run yielded 53 JSON reports and 38 screenshots. Verified a packaged desktop FT8 decode from a loopback KiwiSDR, three independent IPFIX captures, two isolated keyring cases, seven decoder and Hamlib dummy cases and three ALSA null tests. With the overlapping CI-V, spot-age and text output changes reconciled in a disposable copy, 97 core, 35 CLI and three release replay cases passed, along with all eight output failures and the 18-line desktop comparison.
- **20 Dec, [#119](https://github.com/EdmundLimBoEn/tdigi/pull/119) updated.** `75c93bb` adapts AM and NFM defaults to narrow recordings while preserving the exact requested offset. A nonpositive dial or guarded lower RF edge used to create a file in 14 of 16 cases. All 16 now fail without output and all 16 valid neighbors retain the intended audio. Checked the 190 rate and offset combinations again. A real LSB export at 2,801 Hz yielded the expected 2 kHz tone from an 801 Hz input. The corresponding desktop change is #156.
- **20 Dec, QRZ offline checks.** The old Save, Delete and Sync paths lost confirmations or replaced a non-file timestamp in 19 of 31 temporary filesystem cases. The proposed change passed all 31, including a path change during download. This does not make two files and a keychain atomic. The [QRZ protocol](https://docs.qrz.com/development/logbook-api/#status-action) also distinguishes an invalid key during STATUS from a failed FETCH. Testing that advice separately.
- **20 Dec, SoapySDR follow-up.** The [pinned stream API](https://docs.rs/soapysdr/0.5.1/soapysdr/struct.RxStream.html) still hides positive-read flags. [Upstream #44](https://github.com/kevinmehall/rust-soapysdr/pull/44) remains open. No layout assumptions or guessed gaps. A separate fixture is checking the five-second deadline when every sample gets discarded during startup or retuning.
- **20 Dec, hosted checks.** All ten checks passed on #120 and #153.
- **20 Dec, [#157](https://github.com/EdmundLimBoEn/tdigi/pull/157).** Transferring a generic SoapySDR or rtl_tcp source to a new session used to lose its unverified retune state. Keep frequency-labeled decoders paused while leaving the listener available. Initial rtl_tcp connections still decode. Checked the loopback case 20 more times on one CPU. The virtual driver released every activation and stream in the 72-case matrix. Custom source wrappers must forward the new method if they support unconfirmed retunes.
- **20 Dec, SoapySDR settling.** With one sample per 50 ms at 240 kS/s, startup would discard IQ for 3 h 20 min. The bounded test receiver resumes after six seconds. Main accepted that startup and two late retunes. At `93c068d`, the native contract and 12 extra trials passed. Slow trickles timed out after 5.03–5.21 seconds including setup. Faster recovery delivered index zero at the exact new center, and cancellation and late native errors remained distinct. A driver can still block inside a native call.
- **20 Dec, QRZ status.** A failed STATUS response showed a service error. The [QRZ status documentation](https://docs.qrz.com/development/logbook-api/#status-action) identifies a failed key check. The candidate at `b94e489` gives the existing key advice only at STATUS, leaving both FETCH errors unchanged. Offline checks covered 10,000 mutated inputs, 10,240 encodings and ten settings messages. No real key or remote logbook was used.
- **20 Dec, blocked pipes.** Handling a closed reader still left the CLI stuck on an open, full pipe through two interrupts. In the revised prototype all ten interrupt trials exited before the reader drained. A further nine cases exercised resumption, reader closure and Stop at the first output, startup diagnostic and final statistics line. After a write stalls through cancellation, skip further output and let the process exit.
- **20 Dec, CLI spectrum.** Two local KiwiSDRs produced the expected peaks at 14,075,500 Hz and 7,072,500 Hz in four interrupted sessions. `aea241c` also passed 50 tone cases and a mirror-frequency tie. The FT8 fixture produced the original two messages and one new 120-row summary on stderr.
- **20 Dec, Kiwi settings.** Custom cuts can put a generated dial entirely outside the commanded IQ filter. Separately, a hidden JS8Call focus still tries to start helpers. A 30 m experiment showed that removing focus can move the center by 5 kHz and introduce a second decoder. Preserve the selected tuning reference while fixing unnecessary probes.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) updated.** `1432799` separates queued traffic from new commands. The previous head returned a stale 7.074 MHz for a 14.074 MHz request, accepted a duplicate ACK for a rejected split change and lost a rejection after a stray preamble. The first fix could wait on an unfinished frame. The final version passed 30 TCP split points and rechecks the IC-7760 transmit permit after the last drain. Passed 58 focused tests, 400 repetitions, 20,480 mode and 131,140 frequency comparisons, the workspace and release checks. CI-V has no transaction ID. A delayed response arriving after the empty-buffer check remains indistinguishable from a new one.
- **20 Dec, hosted checks and overlap.** All ten checks passed on #101, #154 and #156. Of 5,565 branch pairs through #157, 76 have textual conflicts and seven of those involve only documentation. Keep the source’s unverified-retune flag when combining #157 with #70’s cancellation and #129’s mono input handling. Against the 17 pre-existing PRs the only new file conflict remains #112 with #45.
- **20 Dec, [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81) updated.** `c1dcc24` checks whether a companion still fits the selected band before keeping another Kiwi connection. A first draft let disabled FT8 displace a visible custom FT4 dial. The final 13-case loopback check kept that dial and avoided six unintended connections. The current loader still resolves the saved plan before CLI exclusions. A follow-up checks that timing with a missing JS8 helper.
- **20 Dec, custom Kiwi filters.** The original CLI requested 14,078,500 Hz even with cuts of 0 to 4,000 Hz. A loopback receiver applying those cuts lost 96.866 dB of a synthetic FT8 signal. The manual control and revised automatic preset at 14,073,500 Hz decoded `CQ K1ABC FN42` with real jt9. All six regressions, 22 tuning trials and 55,104 plans checked against integer search passed. A hidden JS8 dial still affects placement unless its frequency row is disabled. No public receiver or physical test.
- **20 Dec, PSK Reporter timing.** [#158](https://github.com/EdmundLimBoEn/tdigi/pull/158) checks observation time before transmission as well as monotonic queue residence. A fresh observation for the same call can replace one that will expire before the next send. The four regressions passed 48 times on a single CPU. No packets went to the public service.
- **20 Dec, combined verification.** A disposable source copy passed 762 debug tests, 636 release tests without the desktop, 110 with the custom desktop protocol, 772 with SoapySDR, 83 JavaScript tests and five strict Clippy checks. This exercise included the latest IC-705 and CLI band changes. All review branches still start at main. In separate trials, hidden Kiwi JS8 modes continued to trigger optional helper checks, and a blocked CLI output pipe could drop a valid decode on a later failure. Both need further verification before publication.
- **20 Dec, saved receiver overrides.** With a broken optional JS8 helper, the original CLI failed all 14 local KiwiSDR cases even when the operator had disabled JS8. The standalone fix passed 37 focused tests and 28 loopback cases. The two-receiver checks preserved the 30 m tuning focus and verified that the saved profile bytes, inode and timestamps were unchanged.
- **20 Dec, ADIF locations.** The previous import accepted 48 contradictory updates. With `79e95a1`, all 48 and 24 QRZ conflicts preserved the saved award data. A grid sweep accepted 1,188 valid locators, rejected 5,637 malformed ones and caught 996 conflicting orderings. A valid subsquare can replace a malformed legacy suffix.
- **20 Dec, portable call signs and awards.** At `260cbd7` the country lookup matched 528,557 independent checks against the bundled CTY data. An exact full call takes priority over the version without a portable suffix. A separate CLI correction keeps the JS8 sender consistent across DX and award fields. The test message named W1AW but its verified sender was OR4TN/P in Antarctica. All 11 helper, 12 loopback and 240 file-swap checks passed.
- **20 Dec, CLI output and combined tests.** The first interruptible writer lost a valid first decode if a later slot failed. Separating session cancellation from operator interruption kept the first decode and returned the decoder failure in four blocked-reader trials. A disposable combined copy passed 220 focused checks and strict workspace Clippy. It also passed 42 JS8 visibility cases, 22 filter plans, spectrum and grouped-text trials, and slow, closed and failing output tests.
- **20 Dec, SoapySDR gap.** A driver that first reported an overflow after 5.1 seconds still slipped past the startup deadline. The expanded contract reproduced the fault, then passed with `08f3047`. All 12 retune, cancellation, recovery and disconnect trials passed again. No physical receiver was used.
- **20 Dec, [#159](https://github.com/EdmundLimBoEn/tdigi/pull/159).** A successful run ended in an error when its private document portal had not finished unmounting. The new trap waits for the mount, preserves existing failures and reports stalled cleanup. The standalone release desktop generated 53 JSON reports, 38 screenshots and three loopback IPFIX packets. Its temporary directory was empty afterward. Nonfatal EGL warnings concerned GPU access. The AppImage trap ran in isolation.
- **20 Dec, [#78](https://github.com/EdmundLimBoEn/tdigi/pull/78) updated.** Keeping a hidden JS8Call focus used to require both optional helpers. The latest version preserves the focus and only checks for the helpers when needed. On 30 m, both receivers kept their centers at 10,134,500 Hz with FT8 at 10,136,000 Hz. Showing the mode again still required the helpers. All 29 settings tests passed. No physical receiver was used.
- **20 Dec, hosted checks.** All ten checks passed on the current heads of #52, #81 and #158. The physical IC-705 checks remain open.
- **20 Dec, changing sample rates.** A loopback KiwiSDR configured at 24 kHz negotiated 12 kHz. The CLI retained wide offsets and rejected the resulting plan. In a combined two-receiver test it retried that same plan while the other receiver kept decoding. This also occurs with standard cuts. Investigating a separate correction for generated presets.
- **20 Dec, CLI output and follow-up trials.** [#160](https://github.com/EdmundLimBoEn/tdigi/pull/160) also guards against unchecked printing with two Clippy lints. The queued CLI status change kept fatal replay errors on one line and redacted receiver names without losing their index in six loopback trials and 15 malformed-label cases. The JS8 fragment test passed eight times under single-CPU contention during a Listen retune. The QRZ cache change passed 31 storage and notification checks. The Olivia import cases now include ADIF 3.1.8 OFDM profiles.
- **20 Dec, slow receiver startup.** [#161](https://github.com/EdmundLimBoEn/tdigi/pull/161) stopped slow sample trickles in 5.014–5.045 seconds on its last additional run. A native call that ignores the poll budget must still return. Both normal and interactive recovery started at sample 240,000 without shifting the RF center. No physical RTL device was used.
- **20 Dec, negotiated KiwiSDR bandwidth.** A local WebSocket returned 12 kHz for a 24 kHz profile. Main rejected FT4. Replanning at 10,139,500 Hz restored the FT8 call and both FT4 messages from synthetic IQ using the real `jt9`. Ctrl-C ended with four slots, zero drops and zero clipped samples. A connection loss preserved the messages and correctly reported the disconnect. Ten additional CLI cases passed. Keep requested-plan validation before connecting, including the requirement for an enabled requested slice. This single-receiver change leaves multi-receiver reconnect behavior for separate verification.
- **20 Dec, [#159 Linux check](https://github.com/EdmundLimBoEn/tdigi/actions/runs/50594755974/job/156116206906).** The hosted run stopped before smoke testing at the settings stale-writer test. A simulated writer relied on closing the file. With a duplicated descriptor, all 30 controls hit the same busy-lock error on the next valid save. Using the application’s explicit unlock guard passed all 120 paired runs under load. Separately, 100 matched Linux fork trials confirmed the lock lifetime. No descriptor trace was available from that runner. Requested one unchanged-head native Linux rerun to reach smoke testing. The settings correction is queued independently.
- **20 Dec, receiver activity.** A local receiver replayed its first nonempty frame every 250 ms. Main needed Ctrl-C after 24 seconds. Ignoring immediate repeats expired the source at 20.008 seconds and empty headers expired at 20.015 seconds. Three new retune tests failed on main. All 90 repetitions passed with queued IQ and control messages read before sending SET. A marked packet still in transit can arrive too late to distinguish on this protocol.
- **20 Dec, old WSJT-X client IDs.** [#162](https://github.com/EdmundLimBoEn/tdigi/pull/162) covers increases and decreases in multicast TTL with two active IDs, an idle session and a cold socket. The local tests verify kernel settings and encoded messages. They cannot verify external multicast routing.
- **20 Dec, CLI receiver visibility.** [#163](https://github.com/EdmundLimBoEn/tdigi/pull/163) keeps existing stdout and DX columns intact. The additional status omits WebSDR URLs, including in final counters. A disposable combined CLI also retained all three real decoder messages during a 24 to 12 kHz rate change and timed out after 20 seconds when 79 duplicate frames arrived.
- **20 Dec, multi-receiver presets.** The original 80 m preset connected at 12 kHz after requesting 24 kHz. It tuned 3,574,000 Hz, leaving the FT4 dial 1 kHz below the filter. The reconnect repeated that choice while CW stayed connected. A wider actual rate could also omit a valid FT4 channel. I will extend the unpublished negotiated-rate fix to cover both paths and preserve explicit receiver layouts.
- **20 Dec, reconnect display.** A loopback receiver changed from 12 to 24 kHz while the consumer was busy. The last 12 kHz spectrum arrived under the new Connected status. A separate canvas test found two old rows after a reconnect. Testing ordered status and spectrum delivery and clearing history for just the reconnected receiver.
- **20 Dec, desktop Stop.** With stderr full, a synthetic desktop diagnostic held the settings and session lock. Closing the pipe instead panicked and poisoned the lock. A bounded diagnostic writer is under test. [#160](https://github.com/EdmundLimBoEn/tdigi/pull/160) covers the CLI, and its ten hosted checks passed.
- **20 Dec, profile-specific logbook entries.** [#164](https://github.com/EdmundLimBoEn/tdigi/pull/164) rejects incompatible mode and submode pairs before updating a stored contact. WSJT-X type 5 keeps the parent mode and type 12 records the profile. Retain both lookups when integrating the index optimization in #136.
- **20 Dec, live 80 m reproduction.** At the correct 12 kHz setting the real `jt9` decoded both FT4 signals and FT8. With the same three synthetic signals and a 24 kHz requested rate, main missed the 600 Hz `CQ K2ABC FN31` because its dial was outside the filter. All three slots completed, with no dropped slots or digital events. The reconnect display correction passed 30 repeated socket trials and five canvas comparisons.
- **20 Dec, KiwiSDR filter placement.** [#165](https://github.com/EdmundLimBoEn/tdigi/pull/165) covers custom filter edges and leaves explicit layouts intact. In the separate negotiated-rate trial, the 80 m receiver moved to 3,572,000 Hz and real `jt9` recovered the 600 Hz call and both companion messages. A forced reconnect changed only that receiver. [#159](https://github.com/EdmundLimBoEn/tdigi/pull/159) passed native Linux on its unchanged-head rerun, including the smoke check. All ten hosted checks passed on #159 and #161.
- **20 Dec, desktop warnings.** With stderr blocked, the live FT4 callback kept Stop waiting for the pipe to drain. The new writer left Stop free to return in 30 microseconds. Two local WebSockets reached Idle after a failed slot and a valid CQ while stderr was still full. Replay also delivered the next CQ with either a full or closed pipe. A full queue can lose warnings, so the separate failure counts remain important.
- **20 Dec, combined verification.** A disposable combination of the current review candidates passed 787 debug workspace tests, 656 release tests outside the desktop, 115 custom-protocol desktop tests, 797 full release tests with SoapySDR and 84 JavaScript tests. The strict Clippy checks passed. No branches were merged. The newer KiwiSDR negotiation and desktop warning changes are being tested separately. The existing mock shutdown race from #61 also reproduced locally on a standalone rate-test branch.
- **20 Dec, settings lock.** [#166](https://github.com/EdmundLimBoEn/tdigi/pull/166) uses the production unlock guard in the simulated writer. A Linux trace showed two extra busy-lock errors after close in the original test. With the guard, the next writer acquired the lock even with a child holding its inherited descriptor. The exact overlap on the original hosted run remains unknown.
- **20 Dec, additional KiwiSDR cases.** The combined CLI handled the 30 m width change with #152 and recovered three signals on 80 m. The standalone change still needs to preserve a hidden secondary focus and keep active dials inside custom cuts during a bandwidth change. Holding it for those cases. A controlled fifth connection sent a WebSocket Close in six trials. The original mock read empty text three times. The #61 fixture ended cleanly all three times.
- **20 Dec, CLI JS8 opt-out.** [#167](https://github.com/EdmundLimBoEn/tdigi/pull/167) keeps FT8 at 10,136,000 Hz without a JS8 helper when JS8 is disabled for one session. A test with JS8 enabled still required the helpers. The combined source copy also passed the cancellation case from #70. The separate UTC sweep matched all 23,040 FT4 packets generated with Qt 6.4.2. Dropping milliseconds failed at slot 1 and keeping local time failed at slot 0.
- **20 Dec, replay text.** [#168](https://github.com/EdmundLimBoEn/tdigi/pull/168) adds `--text-lines` to replay. The eight-slice recording kept its digital decodes and grouped each text stream separately. A broken output pipe closed the session cleanly. Live text remains unbuffered so a quiet station cannot leave a line waiting indefinitely.
- **20 Dec, award locations.** [#169](https://github.com/EdmundLimBoEn/tdigi/pull/169) rejects contradictory grids, states or CQ zones on a duplicate contact in one source. A more precise compatible locator can still confirm a contact. Corrected exports with a conflicting location now need reconciliation before import.
- **20 Dec, rate and filter checks.** The standalone KiwiSDR CLI now keeps a hidden receiver focus and respects fixed ±4,500 Hz cuts. Both failures reproduced on the earlier implementation. The updated version passed 52 loopback cases. Real `jt9` recovered the 600 Hz FT4 call on 80 m and all three signals on 30 m. A separate combined source copy passed 108 focused Rust and 84 JavaScript tests, plus the JS8, custom cut and negotiated rate trials. No receiver credentials or public connections were used.
- **20 Dec, QRZ writes.** [#170](https://github.com/EdmundLimBoEn/tdigi/pull/170) checks the timestamp destination before Save, Delete or Sync changes confirmations. A bad path during a download also prevented replacement. A second fix ensures the desktop sees the new timestamp when notified. Separate failures of the final rename, deletion or keychain operation can still interrupt the update.
- **20 Dec, CLI spectrum.** [#171](https://github.com/EdmundLimBoEn/tdigi/pull/171) reports the strongest observed bin independently for each receiver. It kept 14,075,500 and 7,072,500 Hz distinct through Ctrl-C. A peak can be DC or noise. The measurement is not calibrated power.
- **20 Dec, WSJT-X disconnects.** A receiver that stopped sending IQ left its dial active on the desktop UDP feed. The correction passed 4,096 loopback schedules and 110,592 packet checks. A disposable combination with #55, #69 and #89 passed 104 focused Rust and 84 JavaScript tests. Each receiver retains its own last Decode before Close.
- **20 Dec, optional modes.** A wider negotiated KiwiSDR rate allowed a disabled 30 m FT4 frequency to displace a working JS8 channel. It could also make a previously optional `jt9` executable mandatory. Both issues reproduced on single and secondary receivers in the pending patch. The revised candidate passed 62 local receiver cases. I’m keeping desktop multi-receiver planning separate until saved visibility, secondary receiver state and transmit selection agree.
- **20 Dec, desktop diagnostics.** [#172](https://github.com/EdmundLimBoEn/tdigi/pull/172) isolates the warning stream from the desktop controller lock. Status and Stop remain usable if the diagnostic reader goes away. A blocked native write may retain the one writer thread until exit. All ten hosted checks have passed on #166 and #167.
- **20 Dec, desktop transmit permission.** The controller accepted FT8 on a second receiver while the primary FT4 receiver was offline. The original check also allowed Arm before the first captured audio. Requiring a matching active slice and binding Send to the same mode, dial, settings, session and RF epoch passed 16 tests. Ten two-socket trials admitted only FT4 while the primary was connected and neither mode during the outage. No transmitter, audio output or external receiver was used.
- **20 Dec, combined two-receiver check.** With the CLI and desktop changes together, the desktop sent Close for the disconnected FT4 client and kept the FT8 dial on its original ID. FT4 regained the original ID on reconnect. The combined source copy passed 122 focused Rust and 84 JavaScript tests. The separate permission change above is being checked with Stop during discovery and permission requests.
- **20 Dec, confirmed IQ.** The 30 m loopback server refused a second tuning request after confirming IQ. When widening added no active mode, both previously failing cases now used just one SET. The six focused regressions, all 64 WebSocket cases, two 80 m trials and two 30 m trials passed. Hiding a focus still preserves its tuning, even if a narrower filter leaves no visible companion.
- **20 Dec, receiver permission with Stop.** The temporary combined source passed 32 desktop tests with the existing Stop and cleanup fixes. The dual-socket FT4 and FT8 permission trial also passed there. Separately, a server alternating two old IQ packets held the CLI open past its 20-second timeout. Testing sequence handling across a wrap and a replayed pair.
- **20 Dec, JS8 assembly.** [#173](https://github.com/EdmundLimBoEn/tdigi/pull/173) drains queued slots before reporting a partial, including when the new tuning can no longer deliver a slot. A fake helper held decoding while the capture worker crossed three gaps. This also exposed why a Listen retune needs to signal the same boundary. No RF equipment was used.
- **20 Dec, per-receiver UDP.** [#174](https://github.com/EdmundLimBoEn/tdigi/pull/174) waits for earlier decodes to drain before closing the missing receiver. On main the lost FT4 dial still sent four Status packets in 550 ms. The correction also passed on a temporary combination with #55, #69 and #89. Separately, an IC-705 simulation returned success on `FA 00` followed by `FB`. Checking only completed frames missed an oversized version. The earlier byte check passed 40 TCP and pseudo-terminal cases, 47 focused tests and the 23,970-partition simulation.
- **20 Dec, waterfall provenance.** [#175](https://github.com/EdmundLimBoEn/tdigi/pull/175) orders connection status and spectrum delivery for each receiver and clears its earlier waterfall on a new attempt. The check covered identical bins and an unchanged sample rate as well as a rate change. A legacy snapshot without an attempt number can still miss a short disconnect at the same rate.
- **20 Dec, Unix decoder lifetime.** [#176](https://github.com/EdmundLimBoEn/tdigi/pull/176) stopped a retained writer from stranding two reader threads per failed slot. The wrapper and surviving writers were local processes. Windows uses its existing path. In a separate desktop test, the main build kept transmission permission across primary IQ loss and recovery. In six two-socket trials the candidate revoked the original permission while preserving it across a secondary outage.
- **20 Dec, review index.** Compared all 7,750 pairs of published code changes through #176 and checked them against the 17 earlier PRs. Git reported 137 pairs with conflicts, including 11 affecting only documentation. The table above lists the files. The pending #169 follow-up avoids a conflict with #43. No branches were merged.
- **20 Dec, executable fixtures.** Ubuntu on [#176](https://github.com/EdmundLimBoEn/tdigi/pull/176) returned `Text file busy` before the drain test ran. A fork deliberately held a close-on-exec writer in 50 Linux trials. All 50 script launches failed until the fork exited, and all 50 equivalent shell commands worked. Testing a direct command in this test plus a separate shared fixture writer for cases that need executable paths.
- **20 Dec, capture loss.** Empty blocks and an out-of-span retune both defeated the first admission guard. The corrected guard passed the three single-CPU scenarios three times and six desktop reconnection cycles. A throwaway source copy with the pending mode, capture and IC-705 changes passed 190 focused Rust and 85 JavaScript tests, strict Clippy and three two-socket trials. Secondary loss kept FT4 eligible. Primary loss cancelled the queued token permanently. Only a new request could proceed after recovery. FT8 retained its UDP identity.
- **20 Dec, script fixture trial.** With a 64 KiB script blocked on a 4 KiB pipe, the test runner held the writable descriptor in 25 of 25 original cases and zero of 25 cases with a separate writer. Tested executable permissions, special characters in paths and literal arguments. Twenty-four parallel suites passed all 576 checks. The desktop and CLI tests also exercised executable discovery and JS8 rejection. The command limits apply only to the test fixture scripts.
- **20 Dec, [#52 at bb6eafa](https://github.com/EdmundLimBoEn/tdigi/pull/52).** An oversized ACK or rejection can no longer disappear into the parser overflow path. The bus checks the first byte after an addressed status before discarding excess data. Ordinary rejections remain usable. Malformed status requires a reconnect and leaves the effect of the last command unknown. All 398 local debug and 406 full release tests passed. No real USB port or radio was used.
- **20 Dec, loss during key preparation.** In the pending controller change the scheduled job passed the cancellation check, then lost capture while waiting for the rig. Both the simulated CI-V timer and the rigctld dial check still produced an ON command before OFF. Added tests for loss during the final exchange and held back this PR for driver-level checks.
- **20 Dec, [#177](https://github.com/EdmundLimBoEn/tdigi/pull/177).** A second receiver carrying FT8 could authorize a transmission on the primary FT4 dial. The new checks bind Arm and Send to the same capturing primary slice. Each Send attempt consumes consent. The 16 focused tests and the live controller trial used no physical transmitter. Revoking an already scheduled job on a gap is separate.
- **20 Dec, late capture loss.** The revised rigctld path rechecks the permission after connecting. The IC-7760 checks it after configuring the timer. Both regressions now see only OFF, with no simulated audio. The focused checks passed 44 core tests and ten desktop tests. I will also exercise cancellation after the socket opens. A released capture cannot stop an ON command already sent.
- **20 Dec, [#178](https://github.com/EdmundLimBoEn/tdigi/pull/178).** An empty frequency marker could confirm a tune before any new samples arrived. Repeated old frames could keep it connected. Three local WebSocket streams on main required forced cancellation after 24 seconds. All three revised streams hit the existing inactivity limit. A counter reset on an established stream may require reconnection. In a separate rigctld trial, delaying the PTT connection by 150 ms let capture disappear before the write. The earlier guard still sent ON in 12 of 12 attempts. The revised one sent zero in 12 attempts.
- **20 Dec, [#169 at 0053609](https://github.com/EdmundLimBoEn/tdigi/pull/169).** Left a helper alone that #43 removes. The active QRZ and ADIF import paths still diagnose conflicting contact locations. Both patch orders and the full local checks passed.
- **20 Dec, lookup memory.** A 32,807-byte DAT with 4,096 aliases retained 17,797,152 bytes by copying the same long name and prefix on every alias. A candidate using one header per referenced country retained 491,938 bytes. The full bundled table fell from 5,572,881 to 2,559,980 retained bytes. A standalone Linux allocator probe matched 29,564 calls against the bundled table and a DAT/CSV pair. I will check malformed aliases and how to prevent excessive expansion in the independent CLI import.
- **20 Dec, country data and receiver profiles.** Compared 1,055,880 country lookups and 24,041 parser inputs with the original implementation. Tested the CLI country pair with two simulated receivers and the real decoder. Deleting the files after connection did not change any of the three decoded stations. A disposable source copy with the related changes passed 91 focused Rust tests and strict Clippy. Plan preview opened neither award nor country files.
- **20 Dec, failed band change.** After a failed SoapySDR retune from 20 m to 40 m, either editing an antenna or revoking PSK Reporter saved the failed 40 m request. A candidate now keeps 20 m on disk until the operator applies a receiver change. All 23 picker tests and four extra migration and contention cases passed. I also checked the built desktop help and four package descriptions against its actual Arm and Stop controls.
- **20 Dec, FM audio.** The first filter trial matched all six PCM recordings byte for byte, including their tails. Wider input blocks used less CPU. One-sample reads took nearly twice as long. I am testing a separate short-read path before deciding whether to keep the change.
- **20 Dec, [#176 at 5848df3](https://github.com/EdmundLimBoEn/tdigi/pull/176).** The output-limit regression now invokes the shell without creating another temporary executable. Forty focused suites and all local checks passed. A separate timeout in the first debug run reproduced when each disk sync took 400 ms. [#111](https://github.com/EdmundLimBoEn/tdigi/pull/111) addresses the settings test. No changes to it on this branch.
- **20 Dec, [#179](https://github.com/EdmundLimBoEn/tdigi/pull/179).** Recalculate CLI KiwiSDR presets at connection and reconnect. With the narrower passband, moving from 3,574,000 Hz to 3,572,000 Hz recovered a missing 80 m FT4 call while the second receiver kept decoding CW. Tested the single and multiple receiver paths on loopback. #152 still covers the initial rate check for a wide multi-receiver primary. The desktop multi-receiver path needs a separate check.
- **20 Dec, [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180).** A queued transmission now loses permission on a detected primary gap, RF change, disconnect or Stop. A recovered receiver needs a new job. A silent KiwiSDR can take 20 seconds to time out. An ON command already sent cannot be recalled. Keep [#177](https://github.com/EdmundLimBoEn/tdigi/pull/177) for initial authorization, including a fresh Send after reconnect.
- **20 Dec, [#181](https://github.com/EdmundLimBoEn/tdigi/pull/181).** A concurrent child process can briefly inherit a test runner’s writable script descriptor. A single test helper now keeps that descriptor in the writer process. Use the helper for new Unix executable fixtures too. No new sleeps, retries or production changes.
- **20 Dec, KiwiSDR status and CLI reporting.** Two loopback receivers demonstrated that the desktop kept the saved 12 kHz rate even when the primary negotiated 20.25 or 24 kHz. A local candidate passed the same four connection states with both dials, both revisions and the profile bytes unchanged. Replanning desktop slices as in #179 still needs agreement between feed admission, actual slice state and primary transmit eligibility. That work stays separate. The first CLI reporting trial found an old slot could still queue a spot and reporting stayed enabled after capture stopped when output was blocked. The new regression holds the consumer while capture crosses a gap and disconnects. No public reports were sent.
- **20 Dec, profile errors.** A single station typo reproduced a private YAML excerpt in ordinary CLI output. All 90 malformed live and replay inputs exposed synthetic profile content. The independent parser change exposed none, preserved ten controls and kept location, gain, SWL and version hints. Desktop startup, import, reload and old JSON migration showed no marked values in serialized errors.
- **20 Dec, CLI reporting safeguards.** The first closed-output test produced a panic and one local UDP packet after the output reader closed. Testing a revision that admits a spot only after writing the decode and revokes permission on a write error. The CLI option excludes IC-7760 audio because the main branch cannot confirm the sideband from dial readback. No public reports.
- **20 Dec, [#182](https://github.com/EdmundLimBoEn/tdigi/pull/182).** JS8 and Olivia profiles on a shared frequency now have distinct labels. The renderer kept all 1,387 layouts that already fit in place and brought 3,385 more inside the right edge. The remaining 228 groups exceed the entire available width. All four scale tests also passed in a temporary combination with #39.
- **20 Dec, [#183](https://github.com/EdmundLimBoEn/tdigi/pull/183).** Read queued frames and refusal notices before issuing a new tune. Duplicate sequence numbers cannot supply the confirmation. A fresh, advancing flagged frame already in flight at SET remains ambiguous. The unrelated desktop opt-out test timed out once. Independent delayed disk and clock probes both reproduced the same failure on this head. See [#111](https://github.com/EdmundLimBoEn/tdigi/pull/111).
- **20 Dec, closed stdout.** The revised reporting candidate exited 1 on the broken pipe without a panic or a datagram. With a working reader the same simulated KiwiSDR and real jt9 produced three verified loopback spots after explicit confirmation. The same saved permission alone produced three decodes and zero packets. All 75 negative cases stopped before a connection, IQ open or file change. One ordinary YAML error in the no-flag control still requires the independent profile diagnostics fix.
- **20 Dec, desktop KiwiSDR planning.** Keep [#179](https://github.com/EdmundLimBoEn/tdigi/pull/179) scoped to CLI sessions. Desktop single-receiver startup already recalculates the plan. Multi-receiver desktop reconnections would also need to publish the full active slice list in order with each attempt. The feed filters by current dial and transmit uses the primary capture. Changing the decoder alone would leave the displayed and permitted dials out of sync. The separate desktop readout change preserves the requested plan.
- **20 Dec, [#184](https://github.com/EdmundLimBoEn/tdigi/pull/184).** The bundled table now keeps one country header per referenced record. Allocation count dropped from 149,930 to 31,682. The large alias fixture fell from 17,797,152 to 491,938 retained bytes. All 11,446 malformed results matched the previous parser. Preserve per-alias overrides and portable exact lookups when integrating the separate prefix change.
- **20 Dec, combined privacy and reporting check.** A disposable CLI build combined the profile, reporting and display changes. The 75 invalid or missing-permission controls passed, including the previously exposed no-flag profile typo. A closed pipe produced no packet. With CQ-only, own-call labels, slice information, status and spectrum enabled, three slots decoded with no drops and two CQ messages were printed. Only the two displayed messages went to a private loopback collector with explicit consent. Without consent, the same two printed and none were sent. Preserve the successful-output check when integrating these options.
- **20 Dec, [#185](https://github.com/EdmundLimBoEn/tdigi/pull/185).** Compared 23,040 packets from Qt against both WSJT-X schemas. Changing to integer seconds failed at slot 1. Using local time failed at slot 0. All 21 focused protocol tests passed after restoring the encoder.
- **20 Dec, [#186](https://github.com/EdmundLimBoEn/tdigi/pull/186).** Preserve the last saved plan through preferences and privacy changes while a failed retune waits for a retry. Replayed four disk-backed cases, including a competing file writer during opt-out. On conflict no other writer's bytes changed and the local reporter remained off.
- **20 Dec, ADIF headers and audio IDs.** The QRZ page splitter could strip duplicate header fields before the file reader saw them. It accepted 768 cases that file import rejected. Both readers now agree on all 768 failures and 768 distinct-name controls. In the playback discovery trial all 28 enabled and headless checks passed with hardware access blocked. The input query in [#64](https://github.com/EdmundLimBoEn/tdigi/pull/64) rejected a listed ALSA card ID and accepted a playback-only hint. Testing the same ID and direction safeguard on that branch while retaining numeric aliases from saved profiles.
- **20 Dec, [#187](https://github.com/EdmundLimBoEn/tdigi/pull/187).** Added per-session Big CTY pairs to the CLI. Shared validation fixed a byte order mark mismatch after desktop restart. Input limits cover 5,000,000 bytes per file and 512 bytes per trimmed DAT header, so a new import with a longer header will fail. Quiet CW and both active digital slices stayed connected after the temporary files were removed.
- **20 Dec, combined desktop exercise.** A disposable source copy including #186, the country lookup updates and the shared audio filter passed 835 debug, 695 non-desktop release, 124 desktop release, 845 release with Soapy and 85 JavaScript tests. The Xvfb smoke run exercised saved settings, mixed live FT8/FT4, FT4 alone, repainting, loopback reporting and closing during reception. No real hardware or public spots. The combined build lived outside Git.
- **20 Dec, branch checks.** Of 9,180 pairs through #187, 186 showed textual conflicts. Thirteen involved only docs. #112 with #45 remains the only new file conflict against the original PRs. On #184, Apple Silicon passed 300 core tests and failed the unchanged KiwiSDR setup assertion at line 149. Keep the close-frame handling in #61. No retry or test suppression.
- **20 Dec, [#188](https://github.com/EdmundLimBoEn/tdigi/pull/188).** A `FAIL` in the QRZ `STATUS` response now uses the existing invalid-key advice. Both `FETCH` passes retain their service-error handling. No real credentials or server calls. The UI kept server-provided text private and restored the Sync button.
- **20 Dec, audio device selection.** In a disposable combined tree, four feature combinations passed 212 CLI checks and 88 virtual ALSA trials. One input or output matched each selected ID, with no hardware access. System calls from the console thread in #160 were separated from device calls. Boxing the two receive commands in that tree kept strict Clippy green after the additional options. With both audio features, 54 CLI checks, 31 device trials and the paced CI-V match and 1 Hz mismatch also passed.
- **20 Dec, imports and offline inspection.** All three decimal [ADIF band names](https://www.adif.org/318/ADIF_318.htm#Band_Enumeration) reached the parser and then failed award normalization. Keep this fix specific to explicit band names. Frequency-only inference still lacks some bands, and #46 already covers range endpoints. The working-frequency CLI matched all 29 accepted profiles and rejected 22 invalid ones without touching the originals. Keep the stricter handling of quoted booleans in #100.
- **20 Dec, [#189](https://github.com/EdmundLimBoEn/tdigi/pull/189).** Two simulated receivers negotiated rates independently. The primary readout stayed at 20,250 Hz through a secondary reconnect, then followed the primary to 24,000 Hz and 12,000 Hz. Dials, settings revisions and profile bytes stayed fixed. No real receiver used.
- **20 Dec, [#190](https://github.com/EdmundLimBoEn/tdigi/pull/190).** Shared the YAML error handling across the version probe, current and legacy settings. A malformed value could include station data in CLI and desktop errors. All 90 CLI cases stopped leaking the test marker. Parsing still reports locations where available. Runtime diagnostics are a separate concern.
- **20 Dec, Decode text.** On 1,560 Qt packets TDIGI could write controls which its own Decode parser then refused. The shared text check now rejects all 780 distinct bad encoder inputs with the right field names. Another 48 printable Unicode packets retained exact wire bytes. Qt itself permits the controls. Logged ADIF still accepts line breaks.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) follow-up.** A matching data frame one byte over the 4,096-byte cap could disappear and leave a later 7.074 MHz reading or PTT state in its place. The two regressions now pass in a local revision. Another 64 checks used fragmented TCP and pseudo-terminal input. Valid answers after unrelated oversized data remain usable. No hardware tested.
- **20 Dec, transmit cancellation.** Testing the cancellation token relationship from #180 with #145 showed that a worker could leave an inactive session displaying Preparing after receiver loss. A local revision now preserves Stopped when cleanup succeeds. If a waveform frame was already submitted without a confirmed drain, Stop can still block rearming and normal window close. Keep the output lockout in force while investigating receiver shutdown.
- **20 Dec, live CLI reporting.** #191 requires fresh confirmation of the saved call and exact locator on every invocation. A delayed callback cannot reassign an old decode to a new RF epoch. A broken output pipe returns an error and sends no spots. Trials used a local clone of the reporter endpoint and a simulated receiver. KiwiSDR signals a new tuning boundary without repeating the numeric dial. Its location still depends on the operator. Keep #160’s interruptible terminal writes and #179’s negotiated centers when combining the changes.
- **20 Dec, CLI audio device selection.** Updated #64 at `249e50c`. Listing and opening now agree on capture aliases. Playback-only ALSA entries cannot silently select another device. The simulated CI-V check rejected a 1 Hz mismatch. An unpaced null device overran capture, while a paced stereo input completed normally. No physical hardware was accessed.
- **20 Dec, overlap through #191.** Of 9,730 pairs, 211 had file conflicts and 13 involved only documentation. When combining #191 with #44, run the capture-state callback before taking the live delivery mutex, and retain #44’s exhaustive matching and error returns. The other new file conflict against earlier PRs is #112 with #45. These are comparisons of branch contents. No PRs were merged.
- **20 Dec, [#192](https://github.com/EdmundLimBoEn/tdigi/pull/192).** Clearing QRZ could rewrite a logbook with only the second of two ADIF lists. The reader rejects duplicate decoded names before a save. It still accepts the same contact in two distinct lists. Existing files with duplicate keys need manual repair.
- **20 Dec, integration trials.** A temporary export of #191 with #44 passed five queue and eight reporting tests. The CLI capture observer runs before the queue lock. Checking the exact order of end-of-stream reporting and buffered USB audio after reviewing #80. Also reproduced two cases where Stop during decoder search still led to another platform lookup or a missing-decoder error. Each fixed case passed 25 repetitions.
- **20 Dec, reporting boundary and WebSDR privacy.** A 15-second synthetic FT8 input submitted all 180,000 samples in the last slot before the capture callback reported disconnection. Checking the ordering fix with the three expected decodes and a private UDP listener. An unrelated local TLS test reproduced a certificate diagnostic containing both endpoint names. The certificate remains rejected and the revised message uses the existing hostname advice.
- **20 Dec, [#193](https://github.com/EdmundLimBoEn/tdigi/pull/193).** Without a separator, a confirmation for W1AW could move to 9V1ABC. A second header could also erase contact fields. The import and QRZ page readers now check boundaries, including QRZ status and dates. The 2,560 record cases distinguish repeats in one contact from valid fields in different contacts. No live account was used.
- **20 Dec, combined verification.** A disposable copy covering the proposed profile, CLI, receiver and reporting changes passed 855 debug tests, 714 non-desktop release tests, 125 desktop release tests and 865 release tests with SoapySDR. All 88 JavaScript tests, strict Clippy, package descriptions and the additional simulated band trial passed. The PRs remain independent.
- **20 Dec, [#145](https://github.com/EdmundLimBoEn/tdigi/pull/145) updated at `fe7c3e0`.** All three receiver-first regressions failed before the change. With #180 in a temporary source copy, four cancellation orderings left a stale phase. The correction passed 35 focused combined checks and strict desktop Clippy. The independent PR still distinguishes failures from explicit Stop and retains unconfirmed release warnings.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) updated at `1292ab9`.** The shared CI-V bus checks a matching frame before the parser discards an oversized payload. An unrelated oversize frame still permits a valid reply. Both previously failing frequency and transmit-status tests now pass. All 64 TCP and pseudo-terminal trials passed. The framing and transport tests also compiled for Windows MSVC on Linux. Hardware, RF and native Windows operation remain untested.
- **20 Dec, reporting and receiver tests.** In a disposable combination of #80 and #191, gap, error and end all allowed the last slot into a worker before the reporter learned of capture loss. The corrected trial reported the boundary first in all three paths and preserved the same three local messages at the original RF epoch. All 12 combined reporting tests passed. Three simulated KiwiSDR receivers produced the expected 14 status updates in each of three runs. The trial now expects receiver numbers in place of URL placeholders.
- **20 Dec, overlap through #193.** The 142 code PRs have 10,011 possible pairs. Git reported conflicts in 212, including 13 with only documentation conflicts. The additional conflict compared to #191 was between two QRZ test insertions. Both tests passed together in the local combined run.
- **20 Dec, packaged desktop trial.** The combined source copy also passed `scripts/smoke-ui.sh` with a temporary home, isolated settings, locally generated FT8 and FT4 signals and loopback reporting. The real window switched bands while receiving, changed the listening filter, and closed during capture. The spectrum delivered 7.79 frames per second with one skipped frame and zero skipped draws over five seconds. The graphics library warned that it could not open `/dev/dri/card1`. This test confirms the software-rendered path on this host. No physical receiver was involved.
- **20 Dec, desktop country data.** On main, four FT8 and FT4 decodes used the bundled United States entry while the award query used imported data. The mismatch repeated after restart. All eight comparisons now agree. A one-entity saved pair exposed a second problem. Applying the import checks at startup kept the incomplete file on disk and selected bundled data for both views. The same six tests passed with the queued award and JS8 changes.
- **20 Dec, Listen commands.** A stale waterfall click or an RF change could discard a pending Off or zero-volume edit before it reached Rust. Main failed 20 of the 28 new tests. The first candidate discarded unrelated volume edits and missed a rejected band change. After correction, 34 ordering checks, 9,604 four-action sequences and all 57 desktop tests passed. A separate combined run passed 116 JavaScript tests. The #98 guard still matters after the backend accepts a request.
- **20 Dec, combined CLI checks.** The temporary receiver status test expected only the new receiver label and missed the existing live clock reminder. Keep both lines. A separate combined preview accepted a CW-only plan with explicit FT8 or FT4 reporting. Check the remaining slices before printing the plan, with no reporter or receiver opened. These interactions occur when combining branches. Neither is a failure in an independent PR.
- **20 Dec, [#194](https://github.com/EdmundLimBoEn/tdigi/pull/194).** A failed release could keep the receiver running, while a delayed Stop could act on a new job. The matching receiver now reaches Idle even when output shutdown fails. In a separate playback trial, a submitted frame with no confirmed drain kept the audio warning and blocked restart. No physical hardware was accessed.
- **20 Dec, combined reporting trials.** With the preview check in place, 60 CLI unit tests, 11 previews and strict Clippy passed. Six live loopback runs each decoded the same three slots without drops or clipping. Both local WSJT-X identities received the expected dials and all three messages reached the listener in every run. With fresh consent, a private IPFIX collector received three spots without a filter, two with CQ only and one with first-heard DXCC. Without consent the collector received zero in all three cases. The test binary contained only the loopback destination.
- **20 Dec, band command guide.** The manual described the example tuning values as defaults. Dropping any one of rate, center or offset from a direct manual request failed before opening a socket. Five real CLI trials checked the six rtl_tcp setup commands for direct tuning, a saved receiver and default or overridden preset rates. The help and guide now distinguish the two paths in the local #81 update.
- **20 Dec, [#112](https://github.com/EdmundLimBoEn/tdigi/pull/112) follow-up.** Stop could cross the end of PATH into platform discovery or arrive with the last empty search result. Both cases now return cancellation. At `f450800` seven desktop and three core discovery checks passed along with the full matrix. A blocked filesystem call still needs to return.
- **20 Dec, CLI country data.** Eight replays of the same FT8 and FT4 recording used a version-1 profile, a synthetic 300-entity table and an ADIF file. All three slots decoded on every run. The bundled table produced one first-heard DXCC entity. A local exact call for K1ABC produced a second one. Grid, own-call, dial and signal fields agreed with the recording. Without a DXCC field the QSO credited K1ABC’s imported entity. An explicit code credited the other entity instead. The profile, log and table stayed unchanged.
- **20 Dec, [#195](https://github.com/EdmundLimBoEn/tdigi/pull/195).** Manual imports now recognize `APP_QRZLOG_STATUS=C`. A date alone cannot confirm a contact. A later unconfirmed manual entry leaves an earlier confirmation intact. Use the current confirmed-ID list for live sync, including cases where the file disagrees. When combining with #193, treat the status field as contact data at record boundaries.
- **20 Dec, delayed reports.** A fractional send interval in #158 exposed a missing sender at UTC age 901 seconds. Keeping the fraction fixed that test, but a later send failure still lost a duplicate collected before the failure. The new candidate checks at actual export, with one newer observation retained per queued sender and no extension of the original queue lifetime.
- **20 Dec, #191 verification.** The first debug run at `6543299` hit the same empty handshake assertion on line 149 of the multi-Kiwi mock as the Apple failures. Both multi-Kiwi files match main. The release suites passed. Repeating the complete debug checks on this exact branch while leaving #61 separate.
- **20 Dec, delayed report verification.** At `f246c4d` the independent parser matched 13 reports in six boundary packets and 1,536 eligible senders in 47 full-queue datagrams. The five timing cases passed 16 times each on a single CPU. An additional sweep exercised 95,256 combinations of duplicate order, delays and clock changes. The full workspace update for #158 is queued.
- **20 Dec, integration checks through #195.** Current IC-705 and transmission outcome updates passed their hosted jobs. Of 10,296 temporary branch comparisons, 213 produced file conflicts. #194 shares Stop handling with #154. The combined copy kept both the output-specific warning and the receiver session check.
- **20 Dec, #191 updated at `6543299`.** All release checks and the complete repeat of the debug checks passed. The first debug run hit the multi-Kiwi shutdown fixture at line 149, tracked in #61. The capture observer now runs before the last 180,000 FT8 samples enter the decoder at EOF. Local delivery retained all three messages. In a separate copy with #44, all five worker delivery and nine reporter checks passed with strict Clippy. No reports went to the public service.
- **20 Dec, #196 at `53d3abd`.** The CLI now identifies receivers without printing their URLs. Tests covered URL paths, queries, fragments, control characters, server notices and TLS failures. The receiver still got the intended path and the redirect listener got no requests. The separate configuration diagnostic changes remain in #190.
- **20 Dec, combined build after #196.** In the temporary export, 894 debug tests passed, plus 742 release tests outside the desktop, 136 release desktop tests, 904 with SoapySDR and 116 Node tests. Strict Clippy passed across the feature matrix, as did the desktop help and native band-change checks. This run included the pending Listen and country-table fixes. The later changes to #81, #158, output selection and reporter test coverage are queued for the next export.
- **20 Dec, #197 at `f0ff052`.** Processing available samples together lowered CPU time in every one of 60 paired AM and FM comparisons. Single-sample input was slower on the first draft. The short loop fixed that regression. All 64 squelch outputs matched across block sizes. These are synthetic Linux measurements on the i7-10510U. No gain is claimed for USB.
- **20 Dec, #52 follow-up in progress.** A simulator put an incomplete CI-V header ahead of a rejected split command and an ACK. On `1292ab9` that looked successful. A second malformed input let a later TX indication replace a receive indication. Both tests now reproduce locally. Checking address and subcommand matches through the frame length limit.
- **20 Dec, device IDs and test fixtures.** The CLI could inspect a named ALSA output that the desktop failed to open. With shared device selection, Listen and the unkeyed transmit sink both opened the listed null devices and rejected missing and input-only names in 25 trials. No physical output was opened. Depth, clock and award CLI tests each passed ten concurrent runs with short-lived fixture writers. A real JS8 decoder recovered the complete reference message in four speeds after a simulated CW retune without jt9.
- **20 Dec, #198 at `f7465f8`.** A NUL in the client ID passed the writer and failed the reader. Both now enforce the same rule on Decode fields. Exact byte checks covered two schemas, FT8 and FT4 symbols, printable Unicode, and every C0, DEL and C1 control. When combining with #123, keep both the timing and text checks.
- **20 Dec, packaging and cancellation.** The combined Linux desktop passed the UI smoke script, including mixed and FT4-only reception, loopback spots, settings and window close. A filter drag raised peak audio from 0.0420 to 0.2657. The host could not open one graphics device, but the display tests completed.
- **20 Dec, #52 with #147.** In the disposable combined build, I cancelled at the last empty-buffer check before each IC-7760 startup command. All ten interrupted cases still wrote one command. I added the cancellation check to the shared transaction's pre-send callback in this trial only. The 10 cases and the normal start all passed, followed by 85 related tests and strict core Clippy. This is an integration requirement. The independent #147 branch has no queued-byte drain.
- **20 Dec, parser and device verification.** All 52 focused CI-V tests, 280 extra truncated-frame trials and the earlier serial and TCP exercises passed at `d75a646`. With named ALSA fallback restricted, 64 input inspections and 64 output inspections passed across 16 virtual device sets. A second trial found a positional alias failed when two hints shared an ID and the opposite direction appeared first. Both new regressions reproduced that failure.
- **20 Dec, conflicts through #198.** Of 10,731 published code pairs, 219 conflict, including 15 confined to documentation. The updated #191 no longer has a textual conflict with #44. #112 still affects #45. No branches were combined.
- **20 Dec, ALSA aliases.** Resolving the ID before choosing a direction passed both duplicate-hint regressions, 128 virtual input and output checks, and paced capture. A separate #147 startup trial found all 12 retries through alternate spellings queried the dial while the previous opener was still blocked. I will test a shared reservation for aliases that CPAL resolves to the same input.
- **20 Dec, #199 at `7391c8d`.** An older click could discard a queued request for silence. Keep the latest explicit Off or mute for the current session, receiver and VFO and retry it once against the current plan. A terminal error remains visible. #98 covers the separate race after the command reaches the audio worker.
- **20 Dec, #158 at `f246c4d`.** A fractional send deadline and a later failed-send trial both exposed fresh duplicates lost when an earlier spot expired. Keep one newer observation per sender and recheck at actual export. This preserves queue order and the original 15-minute residence limit. All five senders survived retry. No public service was contacted.
- **20 Dec, #81 at `c759bb3`.** The help and radio guide now distinguish direct rtl_tcp tuning from a band preset. The 40 m live preset selects 7.010 MHz. The 7.050 MHz value belongs to the recorded example. The default preset rate is 2,048,000 samples/s, and saved rates survive band selection.
- **20 Dec, virtual ALSA and serial startup.** The combined input selector and startup guard sent four fresh dial queries too early when the short card name opened device 1. Repeating all four Stop and restart orders with a shared reservation delayed every query until the cancelled driver returned. The positional and explicit names for device 1 still waited for one another. Device 0 could start independently. This behavior needs the integration step above. The independent #147 follows CPAL’s original default of device 0.
- **20 Dec, CLI diagnostic trial.** In a disposable combination, malformed Kiwi addresses lost their fixed advice in the generic profile error. Keeping just that fixed advice restored the address hint. The tests also covered desktop PTT JSON, private slice names and receipt of all 2,400 samples from two loopback receivers. Sixteen targeted tests and strict core and CLI Clippy passed.
- **20 Dec, Apple Silicon on #158.** The KiwiSDR mock stopped at the next setup command. The other 303 enabled tests passed. A disposable copy of `f246c4d` with #61’s test file passed 28 reporter and multi-receiver tests on Linux. The Close regression passed another 40 times on one CPU. No hosted result was replaced.
- **20 Dec, CLI clock trial.** Ctrl-C left the system clock probe running beyond its timeout in the initial implementation. With cancellation wired through, all 30 interrupted processes exited within 23 ms with no output and no leftover helper. The 60 probe cases and ten parallel-test repetitions also passed.
- **20 Dec, #64 at `0176ff0`.** A missing named ALSA input previously opened device 0. Exact names now stay exact. Positional aliases use the listed ID and select a capture entry even when the first match is playback only. For a handwritten ID that depended on the fallback, copy the full ID from `--list-audio-inputs`.
- **20 Dec, #200 at `76fc7f5`.** Decodes and awards used different country data after an import. The receiver now takes a snapshot of the current table before looking up a new contact. A failed import leaves the old table active. Existing decode rows keep their original country data. The temporary combination with #84, #93, #101, #109, #184 and #187 passed six replay and import checks.
- **20 Dec, ADIF bands.** An explicit `1.25m` contact rejected an entire mixed import. Separately, Logged ADIF omitted `BAND` for 21 of the 33 standard bands. The candidate passed 165 full round trips and 99 checks outside those ranges. Applying #46’s diff in a disposable copy and removing the band field recovered the same 165 labels from frequency alone. #46’s parser work remains separate.
- **20 Dec, CLI grid checks.** Five mixed FT8 and FT4 replays with jt9 yielded 20 expected DXCC and grid results. A missing grid on 2 m made the 2 m square status unknown without affecting 6 m. Unknown senders and JS8 remain distinct from confirmed grids. The second FT8 signal was 1 kHz above the ADIF 40 m band edge and correctly returned an unknown band.
- **20 Dec, #147 at `dcfe7be`.** The IC-7760 queried a fresh dial too early in 12 of 12 retries through alternate names for the same ALSA input. With a shared reservation, all 12 waited until the cancelled driver returned and caught the mismatch. Stop returned in 46–49 ms. No physical hardware was used. See the input startup notes for combining #64’s named-device behavior with this change.
- **20 Dec, overlap through #200.** Checked 11,026 published code pairs. Git reported 222 conflicts, 15 confined to documentation. #200 touches the import order in #84, the sender lookup in #93 and the country file checks in #187. Use one validated table for new desktop decodes and award requests, keep the QRZ and award locks out of reception and retain historical rows. #112 with #45 remains the only new file conflict against the 17 earlier PRs.
- **20 Dec, [#201](https://github.com/EdmundLimBoEn/tdigi/pull/201) at `ecc5dc2`.** The README and launcher still called the desktop receive-only. The revised guides distinguish a saved profile from permission for a single transmission and explain the current Arm and Stop controls. The desktop has no Send control. Linux help now reads the Cargo description. No controls, transmission behavior, installers or releases changed.
- **20 Dec, CW under load.** The release suite in a disposable source copy passed 617 core tests and failed `paused_live_cw_consumer_does_not_stall_ft8` with 253 of 260 characters accounted for. Twelve one-CPU trials by themselves passed. In a copy of main I held the decoder after it took block 31. The source issued the rest of the input followed by 45 gaps. It evicted 41 audio blocks before CW could decode them. The callback received 41 characters and the event queue counted 212 drops, reproducing 253 exactly. Both FT8 batches arrived. This is separate from #54, where the test deliberately stalls the worker.
- **20 Dec, combined CLI checks.** All 105 focused CLI, desktop and core checks passed in a disposable copy with the clock, country, ADIF and award changes. Five mixed-mode runs using the real jt9 decoder confirmed the 6 m, 2 m and 40 m boundaries. All 30 interrupted clock probes returned within 36 ms. A separate compile check found an import used by #173 and removed by #181. A checked-in JS8 fixture restored compilation without a runtime script writer.
- **20 Dec, follow-up on the CW load failure.** The instrumented main test also lost 44 blocks when delayed after block 28, accounting for 228 characters. Pacing the source against actual audio pickup kept all 260 in four schedules. It still stalled the CW event consumer and counted 227 dropped events in each schedule. The production queues are unchanged.
- **20 Dec, JS8 fixture check.** The branch alone and a temporary copy with #181 both passed 12 focused tests. Two unoptimized processes pinned to one CPU with a busy peer exceeded the stress harness’s 100-second limit. Optimizing just the core at level 1 let all eight trials finish in 32.66 seconds. The test’s own deadline was unchanged.
- **20 Dec, picker cancellation in a disposable combination.** Under #52, #144 and #147, two probes that were cancelled while waiting for a reservation still reached the driver entry points. A third wrote a dial request after cancellation at the final idle check. The three probes passed after sharing the token and deadline as described above. All 51 related checks and strict Clippy passed. The tests stopped before any native device access.
- **20 Dec, settings checks.** The loader handled 86 malformed or nested profiles without aborting or stalling. Separate checks found a replay preview accepted a date outside the UTC output range, two different antenna power requests produced identical previews, and a 17-byte station call could pass Apply and then prevent desktop KiwiSDR startup. I am checking all three paths.
- **20 Dec, hosted checks through #201.** #147 at `dcfe7be` had 309 passing core checks on Apple Silicon and the same empty KiwiSDR setup command as #87. I applied only the #61 fixture in a disposable copy of that revision. All 21 audio startup and multi-receiver tests passed on Linux. The Close regression passed 40 more times on a single CPU. Neither branch was changed.
- **20 Dec, #202 at `4316989`.** The CLI lists playback IDs and can inspect a specific format. The desktop and CLI now agree on exact ALSA names and positional aliases, including duplicate IDs with opposite directions. Exact names no longer fall back to device 0. Use the full listed ID if a handwritten name relied on that guess. The #64 input change remains separate.
- **20 Dec, #203 at `dcdd705`.** A Morse C after a band change was stamped 12:00:00.495 UTC despite a 13:00 capture origin. One clock in the continuous decoder now follows each verified capture. The offline check advanced and reversed the clock without changing the system time. Continuous text uses the same clock. Monitored text delivery is a separate concern.
- **20 Dec, #52 at `3e0aaa3`.** A lost frame terminator could conceal a rejection or a different PTT state. The bus now recognizes an embedded matching reply, even past the size limit, and requires a fresh connection. Of 280 further simulated exchanges, all passed. The new `ic705-read` example issues only mode and frequency reads. It passed 24 pseudo-terminal cases. System-call tracing showed 27 bad invocations did not open the port. One valid silent connection timed out as expected. The USB SEND precaution and the untested physical steps are in [the radio guide on #52](https://github.com/EdmundLimBoEn/tdigi/blob/3e0aaa36d29612c67bc7dd55db452ddbfee752d3/docs/RADIOS.md).
- **20 Dec, overlap through #203.** The 152 code PRs have 11,476 pairs. Git found 231 pairs with conflicts, 17 confined to documentation. #112 against #45 remains the only new file conflict against the 17 older PRs. Retain both audio input and output lookups for #64 and #202. When combining #203 and #129, keep the continuous decoder’s per-capture clock alongside mono slot handling.
- **20 Dec, offline preview.** The new RTL preview matched all 30 sets of tune and bias tee commands observed on loopback. None of the previews connected. With the replay validation change, exactly 192 valid start times reached a missing file and 192 invalid times failed before opening it. In a temporary copy with both changes, the previews agreed on all 384 cases. The checks covered flags, legacy YAML and versioned profiles.
- **20 Dec, #204 at `66665aa`.** The CLI can inspect the saved IARU region before receiver setup. The table separates enabled frequencies from decoder visibility. All 51 profile cases passed. Six traced examples, including a symlink and a writerless pipe, neither connected to a receiver nor launched a decoder. The inspection path leaves the profile unchanged.
- **20 Dec, clock and audio trials.** In a temporary copy with #80, appending a single pair past the end of year 9999 cut 180,000 valid samples to 163,840. The #65 candidate retained both FT4 WAVs and then reported the UTC error. A one-pair-short control delivered just the first slot. In 16 ALSA checks for #68, blocked finishes reported the missing acknowledgement in 1,100–1,104 ms. Direct drop stayed bounded and all late owners exited after the test opened the pipe. Public PR heads still await full verification.
- **20 Dec, rigctld test fixture.** A 75 ms pause before using a 50 ms release deadline left the original server waiting in `accept` on three consecutive runs. Both original assertions had passed. Separate checks for an already-expired permit and an open silent peer passed in 50 ordinary and 100 contended suite runs. No physical transmitter was involved.
- **20 Dec, #205 at `d0849c6`.** Blocking the CW decoder after block 31 reproduced the missing seven characters. The original fixture lost 41 audio blocks while trying to measure event loss. The new fixture waits for audio pickup while keeping the consumer paused. Both FT8 batches arrived, with 227 CW event drops and zero audio drops. Production queues are unchanged.
- **20 Dec, #206 at `c4dbf1e`.** A `1.25m` contact could reject a mixed import. The award store now accepts the three decimal band names, and Logged ADIF and desktop award lookups use all 33 ADIF 3.1.8 bands. The standalone frequency-only importer keeps its original 12 ranges. Adding #46 in a disposable copy recovered all 165 bands after removing their explicit `BAND` fields.
- **20 Dec, controller and wire checks.** The IC-7760 simulator on #204 can miss the audio start during watchdog startup. I am checking whether this also allows a late PTT request. A separate IC-705 trial sent the short mode command on both VFOs using all ten modes. Ten passes over TCP and pseudo-terminals verified 800 exact requests and 104,680 local rejections. In a WSJT-X trial, Qt 6.4.2 read all 8,192 contact packets with callsigns and grids free of pasted padding. No external radio or logbook was involved.
- **20 Dec, #173 at `73538b4`.** A checked-in executable replaces a runtime test writer that also depended on a removed import in #181. The gap regression passed eight times under contention. The temporary #173 and #181 combination passed its 12 focused checks and eight repetitions at optimization level 1.
- **20 Dec, transmit timing.** On #204, delaying watchdog creation by 180 ms reproduced the IC-7760 simulator failure 12 times. In an isolated copy with #56 all 12 passed. The production controller also tried to key after the allowed start in 12 of 12 trials. A new guard prevented all 12 late attempts, retained all 120 samples on the timely controls and blocked a late simulated RTS or DTR assertion. This does not interrupt a native call already in progress.
- **20 Dec, integration checks.** A separate Linux test assembly of #54, #56, #61, #87, #108, #138, #147, #149, #151, #158 and #184 passed the release SoapySDR tests, 24 delayed IC-7760 simulations, 40 loaded Kiwi retries and four loaded FT8 checks. The Apple Silicon failures remain open on their separate PRs. The broader temporary combination passed 913 debug tests, 755 release tests outside desktop, 139 desktop release tests, 923 release tests with SoapySDR, 117 desktop JavaScript tests and strict Clippy.
- **20 Dec, #207 at `f229145`.** CLI reception now accepts `js8fast`, `js8turbo`, `js8slow` and `olivia16` exclusions. In two selective replay trials the decoder received only the requested Turbo or Fast slot. The family switches still remove all variants. Extra Kiwi plans were checked offline. Integration with #179 needs to preserve filtering after rate negotiation.
- **20 Dec, #208 at `ba0935e`.** Check the My Call value that the desktop actually sends to KiwiSDR. Correcting an invalid imported identity now restores the receiver without restarting. The existing callsign fallback was also exercised. CLI identities are unchanged.
- **20 Dec, transmit and audio trials.** In the private rigctld trial a slow frequency reply or return from connect still allowed a late `T 1` on main in 24 of 24 cases. The revised controller allowed zero, kept every OFF and delivered all 120 samples on each timely control. A disposable combination of the recent IC-705, IC-7760, transmit, Kiwi, logging and audio changes passed 124 core cases, 55 desktop cases, four UTC boundary checks and strict Clippy. The earlier 913-test combination also passed the Linux desktop smoke run, including loopback reporting, a live band change, listening filter changes and closing during reception. The graphics driver printed a permission warning and the display tests completed.
- **20 Dec, receiver status and planning.** The first receiver readback option exposed a private marker in nine of 14 stderr probes. Numbering the slices and restricting errors to known advice passed all 14, plus 266 malformed invocations and 134 arbitrary slice labels. Raw decode stdout remains unchanged. A separate same-dial reconnect can briefly show a new Kiwi connection as capturing with data from the previous attempt. The feed can check the attempt. Desktop changes to the actual set of slices still need the effective plan and transmit permission to change together. I am keeping full desktop replanning on hold.
- **20 Dec, tuning.** For a 24 kS/s USB receiver at 14,170,000 Hz, the selected center left zero headroom. A valid center 5 kHz from the passband midpoint had 4,500 Hz on the nearer edge. Checking stepped ranges against an exhaustive search. A separate public Kiwi planning call overflowed on an invalid frequency override. Normal settings loading already checks that row.
- **20 Dec, [#65](https://github.com/EdmundLimBoEn/tdigi/pull/65) replay boundaries.** Pushed `56efb38` after all local suites passed. The CLI and profile loaders now agree on 192 valid and 192 out-of-range inputs before opening files. With #80 in an isolated copy, both final FT4 messages reached the callback before a growing file crossed the UTC limit. The same inputs with #99 yielded matching preview results. No system clock changes.
- **20 Dec, settings revocation recheck.** The first release desktop run on the transmit timing branch timed out waiting for the reopened profile. Its focused test passed under tracing and on 12 ordinary runs. The trace included a real clock-status query. A deliberately stalled `busctl` reproduced the timeout on main three times. The same three trials with [#111](https://github.com/EdmundLimBoEn/tdigi/pull/111) and the transmit changes passed without launching a clock query and checked the saved antenna and consent after reload. This reproduces a cause of the timeout. The original run had no timing trace.
- **20 Dec, CLI and receiver checks.** On #207, localizing the mode filter reduced the number of conflicts with 59 overlapping Astra PRs from 35 blocks across 15 PRs to seven blocks across six. The revised branch passed the same 64 combinations and awaits the full suite. The earlier Apple Silicon job failed during artifact upload. The Listen tuning candidate now matches an exhaustive scan of 121,475,563 choices over 7,200 plans. A separate planner validation fix rejected 1,159 invalid inputs and kept the exact first dial on 504 valid plans. Real desktop snapshots passed ten reconnect sequences, 810 phase combinations and four same-mode overlaps in the feed.
- **20 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) at `e838d4b`.** The IC-705 now accepts the short `26` command when both optional fields are absent. The command selects the mode’s default filter with DATA off. Readback still requires all three fields. Ten serial and TCP passes covered every mode on both VFOs, including radio rejections. The original read-only example passed again. This remains simulator coverage.
- **20 Dec, QRZ and live status.** A malformed QRZ key containing a NUL reached the local HTTP fixture and could trigger deletion of a previously cached contact. The revised check preserved the key and cached entry on all 38 invalid replacements in a simulated service. Both isolated Linux credential checks and 1,213,057 validator cases passed. An unexpected credential store failure on a valid-looking replacement remains a separate risk.
- **20 Dec, integration check.** In the disposable source copy, 124 selected Rust tests and strict workspace Clippy passed. The combined CLI reported all 14 expected changes from three local receivers, both with and without slice status. The first harness expected the old URL placeholder. Updating it to require the new stable receiver ID retained all privacy checks and passed. Six refusal cases, 14 address and input checks, and 266 invocation errors also passed.
- **20 Dec, open follow-ups.** A panicking observation callback on #191 stalled both decoder workers. Cancellation before scoped joins passed capture, gap and end cases. I am checking receiver failures during blocked output separately. On 80 m an excluded FT4 companion can crowd an enabled JS8 signal out of a saved 12 kHz preset. Re-selecting the same band in the combined CLI recovers both active signals.
- **20 Dec, [#99](https://github.com/EdmundLimBoEn/tdigi/pull/99) at `7f15776`.** The original preview hid differences between antenna power on and off and between 100 and 125 MHz converters. The preview now distinguishes RF center, requested tuner frequency and bias tee state. Thirty previews opened zero sockets. The live CLI then sent the predicted commands in all 30 loopback trials. A comparison with #65 passed another 384 offset-date cases.
- **20 Dec, [#209](https://github.com/EdmundLimBoEn/tdigi/pull/209).** A slow watchdog launch or delayed rigctld dial check could assert PTT after the 100 ms start allowance. Rechecking before keying prevented all 36 late requests in private trials. The IC-7760 simulator also verified both RTS and DTR after a late timer reply. All release paths keep their own deadlines. The full local matrix passed on the same commit after investigating the settings timeout above. An operation already issued to a driver can still finish late. No RF or hardware.
- **20 Dec, CLI rechecks.** With #63 and the previous #191 in a temporary copy, a panicking receiver stopped its workers but reporting remained enabled while terminal output was stalled. The revision revoked permission before output resumed. It passed all 11 reporting tests with #63, a separate double panic, and 24 runs on a single busy CPU. A private CLI build sent three local spots only with fresh permission and none by default or after a broken pipe. No public receiver or collection service was used. A separate JS8 replay combined three speeds at the same dial. Detailed CLI output retained the complete and partial messages without the rejected payload or either raw token.
- **20 Dec, speaker acknowledgement.** Updated #68 at `903c711`. The previous bounded wait could report success while the owner was still in `pipe_write`. The revised finish requires a shutdown acknowledgement, including on repeat calls. All 12 focused audio checks passed. The private ALSA test confirmed the distinction between a bounded wait and a stopped owner, including under single-CPU contention. A stuck driver may retain its thread. #125 carries the error to the desktop. The combined drain trial also checked #73, #125 and #134.
- **20 Dec, CLI exclusions.** Updated [#207](https://github.com/EdmundLimBoEn/tdigi/pull/207) on `67adec4`. Six other patches still need reconciliation, down from 15. Conflicting sections fell from 35 to seven. Keep the shared visibility check when combining #167 and #207. The build, all four local test runs and strict Clippy passed. The previous Apple Silicon job passed its tests and failed to resolve the artifact host during upload.
- **25 Dec, resumption.** A usage limit interrupted the run on 20 Dec. Main is still `7a47238`. Rechecked the open list and the changes to #207 and #210, including 157 pairs within the run and 175 against other PRs. #210 covers quoted settings booleans. Its test case remains separate. Restarted the four interrupted local suites from the beginning. The previous Arm follow-up rejected 128 delayed requests after a new receiver started and accepted all 128 current requests through Tauri. Pending changes stay local until verification finishes.
- **26 Dec, combined check.** The [95-patch trial](#95-changes-checked-together) passed with 581 debug tests and 95 JavaScript tests. The smaller trial with the new #133 and #194 and published #145 confirmed that a receiver reaches Idle while simulated CAT release is unconfirmed. Restart remained blocked until a later Stop verified the IC-7760 was receiving again. Restoring the early error return left capture running.
- **26 Dec, band plans.** On #149, every loader rejected all six saved RTTY, PSK31 and Olivia test plans. With explicit profile handling, all 18 combinations passed. One recording delivered `CQ TEST 73` at four different dials under both the explicit and saved plans. A JS8 test script received only five of 30 tuner command bytes in one read. Reading the entire sequence in fragments worked. The four real JS8 speeds and both negative IQ controls passed.
- **26 Dec, input and tuning.** A blocked input could hide a clock interruption behind a disconnect error or return audio during Stop. The three Linux races failed on #86 and passed after the correction, including 50 repetitions. A private ALSA stream reported a 1.85 s interruption and tolerated a 250 ms pause. The first full tuning run hit the unchanged KiwiSDR mock failure. With #61 in a separate copy, ten focused tests and all 40 runs on a busy CPU passed.
- **26 Dec, [#211](https://github.com/EdmundLimBoEn/tdigi/pull/211).** The last 10 ms of a complete FT slot could still be in the USB filter when a Listen retune replaced it. Four of five new controls failed on main. With the fix, real jt9 recovered both missing FT4 messages at 14,050,500 Hz and the original RF epochs. Verified paused and unverified capture, in-span changes, FT8 and one missing IQ pair. No hardware was involved.
- **26 Dec, clock integration.** The 95-patch copy decoded Morse K at `9999-12-31T22:59:59Z` but panicked on the equivalent `9999-12-31T23:59:59+01:00` start. In a separate copy with #65 and the file-reader conflicts resolved, both forms decoded K at 23:00:00.045 UTC. Both previews, 12 focused Rust tests and strict core and CLI Clippy passed.
- **26 Dec, [#212](https://github.com/EdmundLimBoEn/tdigi/pull/212).** The opt-in `--decode-info` suffix identifies marked decodes and distinguishes live and replay sources. JS8 records include speed, profile, completion and frame count. Simulated Normal, Fast and Slow helpers on one dial produced the two expected messages and one diagnostic. The rejected payload stayed private. Eight live loopback cases also checked a 1,500 Hz tone. Default output remains unchanged.
- **26 Dec, [#191](https://github.com/EdmundLimBoEn/tdigi/pull/191) at `0146583`.** An observation failure could hang a scoped worker. A receiver failure could keep reporting enabled behind a slow output callback. The correction cancels the workers and revokes reporting before waiting for output. Verified both panics separately and together, plus 24 runs on a busy CPU. A loopback-only collector received three spots with fresh consent and none by default or on a broken pipe. No public connections.
- **26 Dec, [#213](https://github.com/EdmundLimBoEn/tdigi/pull/213).** Listen could retune a USB channel to the usable passband edge even when 4,500 Hz of clearance was available. Adding the missing candidates recovered margin in 900 simulated plans and broke 29 ties according to the existing preference. The first release suite failed in the unchanged multi-Kiwi mock. Its ten checks and 40 contended repetitions passed with #61 in a separate export. The full suite subsequently passed on the independent planner branch.
- **26 Dec, audio and serial checks.** Combined the updated #57 and #86 sources in a temporary export. All 13 focused audio tests passed. Linux ALSA detected a 1.85-second interruption, accepted a 250 ms pause and returned on Ctrl-C during a stall. The stereo test caught a deliberately split shutdown owner and passed 100 times on one CPU with the shared owner. For #52 a final queued acknowledgement could consume the idle budget and still permit a command. The proposed fix passed 56 radio tests. Loopback TCP and pseudo-terminals saw 20 timely requests and no command bytes after 40 late reads or polls and 40 retries. Hardware remains unverified. The three changes still need their separate full suites.
- **26 Dec, 95-change release trial.** The same pinned sources passed all three optimized Linux suites. The review guide lists the exact commits and test totals. This independent comparison excludes branches with textual conflicts and keeps each PR on main.
- **26 Dec, [#167](https://github.com/EdmundLimBoEn/tdigi/pull/167) at `700ebbe`.** Six of twelve planning cases lost a visible JS8 companion when a disabled FT4 slice took its place. The 12 kS/s plan now keeps FT8 at 3.573 MHz and JS8 at 3.578 MHz. Checked saved and session exclusions, both receiver positions and 42 CLI cases. A disabled invalid legacy offset is now rejected consistently with an explicit slice.
- **26 Dec, [#133](https://github.com/EdmundLimBoEn/tdigi/pull/133) at `afc6771`.** Stop and Arm requests now check both the receiver session and the ordering of transmit commands. An unchanged settings revision could allow an old Arm request to reach a replacement receiver. Confirmed the defect and the correction through Tauri handlers in a private desktop session. All 31 JavaScript checks also passed.
- **26 Dec, CLI integration.** A second source-only trial with 33 changes exposed an exit-status conflict. With #119 and #160 alone, interrupting a WAV conversion deleted the temporary file and exited successfully. An incomplete export should be an error. Ordinary Ctrl-C during reception should still exit successfully. The first trial reproduced this with 13 other export tests passing. No branches were merged.
- **26 Dec, first corrections.** The same CLI pair passed all 14 WAV and two output tests after giving abandoned exports an interrupted I/O error. In a separate loopback trial, coalescing a gap behind a late FT8 result could admit the late spot and lose the new one. Retaining the relevant state before its queued batch admitted only the new spot. All 27 reporter, live delivery and KiwiSDR tests passed.
- **26 Dec, [#214](https://github.com/EdmundLimBoEn/tdigi/pull/214).** The monitor now shows the original speaker failure once per resumed RF epoch. A rejected band change uses its own event so the listen status stays accurate. Verified actual PCM after a fresh Listen request using a simulated replacement sink. Hardware playback remains untested.
- **26 Dec, [#86](https://github.com/EdmundLimBoEn/tdigi/pull/86) at `755de7f`.** A callback failure could disappear behind a generic disconnect, and a reader blocked before Stop could still return samples. All three outcomes now follow the first failure or cancellation. Verified the CLI against CPAL, a private ALSA input and a simulated IC-7760, including a 250 ms pause and a 1.85 s interruption.
- **26 Dec, WAV finalization.** Paused Linux file sync after all 192,068 bytes were on disk. Six interruptions per build left no file and returned status 1. Six successful conversions per build preserved all bytes, and six simulated live receiver stops per build returned status 0. Verified the standalone change and the two-PR source copy. The broader 33-change check is running.
- **26 Dec, KiwiSDR reporting.** A simulated 3,000-sample gap left the socket connected. The desktop sent a delayed FT4 spot from the earlier capture. The candidate kept all three decodes locally and sent only the two fresh calls to a private collector in four desktop and six core trials. A second regression covered late batches between two VFO updates. All 32 focused tests passed, plus 24 single-CPU repetitions with full queues.
- **26 Dec, source integration.** The revised capture, audio, transmit and receiver changes passed 104 CLI, 98 core, 60 desktop and 118 JavaScript checks in a disposable combined copy. Both strict Clippy runs passed. In seven loopback sessions Ctrl-C preserved one CW character, returned success on Stop and preserved failure after disconnect even with a full stderr pipe. Draining the pipe recovered the expected spectrum peak at bin 1,235.
- **26 Dec, [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81) follow-up.** A 40 m override could change which KiwiSDR sockets opened for a 20 m preset. Generated secondary receivers should look for visible companions on the requested band. Explicit FT4-only lists stay inactive when FT4 is disabled. Confirmed the old behavior on two servers. The candidate passed all 14 new and 15 earlier WebSocket trials and the ten-band rtl_tcp check.
- **26 Dec, hosted checks.** All ten jobs passed on #133 at `afc6771`. The log-only #51 head `a787f8e` passed 298 Apple Silicon tests and failed the same KiwiSDR mock as #87, #138, #147, #149, #151, #158 and #184. An empty frame reached the rate acknowledgement assertion during shutdown. #61 handles that fixture. Requested one retry of the failed Arch job on #167 after the upstream Qt WebSockets repository returned HTTP 403. No CI edits.
- **26 Dec, IC-705 bus deadline.** Updated [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) to `79ef2223`. A slow final idle check could previously send a command after its deadline. TCP and serial pseudo-terminals accepted 20 timely commands and emitted no bytes after 40 deadlines or on 40 retries. Repeated 800 short mode requests and rejected 104,680 malformed requests before I/O. All four local test configurations and five Clippy invocations passed. No hardware was attached.
- **26 Dec, wideband profiles.** Updated [#149](https://github.com/EdmundLimBoEn/tdigi/pull/149) to `2c2c650f`. The same jt9 mapping error affected four text profiles. The exhaustive mode match now covers these alongside JS8. Synthetic 24 kHz IQ produced the four expected messages in both explicit and band replays. A loopback receiver accepted the four-speed JS8 plan and six tuner commands. No physical receiver was used. The temporary 23-branch integration exposed a compile failure between #81 and #207 despite clean file application. Checking the shared mode conversion next.
- **26 Dec, combined receive trials.** After combining the KiwiSDR gap handling with the CLI, desktop, spectrum and transmit changes in a disposable copy, 150 focused Rust tests, 118 JavaScript tests and strict Clippy passed. So did 32 preset connection trials, 18 WAV and interrupt cases and seven blocked-output shutdown checks. Across four desktop runs, a 3,000-sample gap and a reconnect produced three capture epochs. All three decodes remained local. Only the two current calls reached the loopback PSK Reporter. No public reporting service was contacted.
- **26 Dec, integration findings.** The same temporary build showed a remaining interaction. Reselecting 80 m changed the center of a secondary receiver with hidden JS8 from 3,576,500 to 3,572,000 Hz. That unexpectedly admitted FT4 at 12 kHz. Fourteen of 23 band-override checks failed while all 18 checks without an override passed. Treating a hidden tuning reference separately from the enabled decoders needs another check across #78, #81, #167 and #179.
- **26 Dec, receiver shutdown.** Updated [#194](https://github.com/EdmundLimBoEn/tdigi/pull/194) to `cf408bf0`. The loopback test now uses a live rtl_tcp connection and the simulated radio directly. A busy control port prevented release confirmation twice. Reception still stopped. Restart remained blocked until a later Stop TX verified release. Restoring the early return broke the test. All local configurations passed, as did 26 Rust and eight JavaScript tests with #133 and #145 in a disposable copy.
- **26 Dec, 02:09 UTC hosted checks.** All ten jobs on #167 passed at `700ebbe4` after one rerun of the Arch build. The upstream Qt WebSockets download had returned HTTP 403. The updated #86 and new #214 also passed, as did #133. The eight remaining failed code branches in this snapshot have the KiwiSDR or IC-7760 simulator failures described above.
- **26 Dec, 02:33 UTC hosted checks.** All ten checks passed on the updated #52 and #149. The log-only run at `96c3dee4` reproduced the same empty KiwiSDR setup message at line 149 as six code heads. It did not change any source files. #61 covers the simulator shutdown race separately. No CI changes or retries.
- **26 Dec, combined verification.** The [33-change copy](#33-more-changes-checked-together) passed all local configurations with the local WAV correction. A second, 23-branch copy exposed a change in the type of a decoder gate. After adapting the two test lines in that disposable copy, 149 focused Rust tests and 30 JavaScript tests passed. The new [combination notes](#combinations-that-applied-cleanly-but-failed-checks) call out the clean diffs that still require attention.
- **26 Dec, band selection.** Keeping the original secondary dial in the combined receiver plan passed 41 of 41 checks. In the independent #81 trial, three targeted tests failed before the additional fix. The revised plan passed nine CLI tests, four band tests and 32 private KiwiSDR trials including a custom JS8 frequency, empty companion set and explicit single-mode opt-out. Initial settings import and negotiated rate changes remain separate.
- **26 Dec, [#215](https://github.com/EdmundLimBoEn/tdigi/pull/215).** Whitespace around a valid grid could change its exported length. Both logged-contact messages now agree on the trimmed identifier. Qt previously found 4,095 incorrect records in each format. All packets passed both on this branch and in a temporary combination with the relevant changes from #62, #164 and #206. No live logging service was used.
- **26 Dec, [#57](https://github.com/EdmundLimBoEn/tdigi/pull/57) at `ba875b3a`.** Tested the shared stereo capture owner through the real channel constructor. Only closing the final channel requested shutdown. Reran the simulated IC-7760 and local ALSA FIFO cases. A separate combination with #86 passed all 13 audio tests and detected the interrupted clock. A stuck driver may outlive the caller. No physical hardware was used.
- **26 Dec, local check regression.** A first version of the optional branch check compiled a valid pair and left Cargo reporting success on the caller’s unchanged syntax error. A separate target still failed. A new regression now checks a deliberately broken caller before and after the successful snapshot. Isolating both Cargo output directories preserved the error. The updated radio and CLI combination checks are running in an isolated cache.
- **26 Dec, [#119](https://github.com/EdmundLimBoEn/tdigi/pull/119) at `d8352bff`.** Interrupting an export just before publication had returned success with #160. The export now reports interrupted I/O. Repeated the real CLI tests on its own and with #160. Twelve interrupts left no files and returned failure, 12 successful exports matched byte for byte and 12 live receiver cancellations still succeeded. All local configurations passed.
- **26 Dec, transmit dial checks in progress.** The Hamlib 4.5.5 dummy continued to report split off and 14,074,000 Hz with an active 1,500 Hz transmit offset. The [Hamlib protocol](https://manpages.debian.org/trixie/libhamlib-utils/rigctld.1.en.html) exposes activation and offset separately. On the IC-7760, the [basic manual, p. 3-2](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_Basic_1.pdf#page=27) says Main transmits outside split even when Sub is selected. The [advanced manual, p. 2-8](https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_Advanced_0.pdf#page=18) describes a transmit shift that leaves the displayed frequency unchanged. Testing the two backends separately with local simulations. No physical tests.
- **26 Dec, decoder and CAT diagnostics in progress.** A wrapper that deleted its JS8 input file hid the process exit code, a malformed frame and a completion-count error in three separate CLI runs. A separate helper could pass the version check but silently lose the message. Hamlib’s dummy accepted 17 unknown mode names without switching modes. These findings have independent reproducers.
- **26 Dec, [#98](https://github.com/EdmundLimBoEn/tdigi/pull/98) at `7d5b1fba`.** Listen Off and mute now silence queued playback during the decoder wait, including after a gap or failed audio write. The test checks silence before releasing the held decoder. The source error and the original audio diagnostic both survived. All local configurations passed. The test gate needs a two-line adjustment with #54 as documented in the PR. No physical speaker was used.
- **26 Dec, test host.** Two local runs ended on SIGTERM during release verification. Restarted both full matrices at the same revisions with one Cargo build job per checkout. The initiating process was not identified. The affected process group showed no out-of-memory kills.
- **26 Dec, [#207](https://github.com/EdmundLimBoEn/tdigi/pull/207) at `1280352d`.** Moved the exclusion decision to the core settings predicate and ran replay through the CLI executable. That eliminated three compile failures with other independent changes. The combinations with #81, #160 and #163 passed 13, six and eight targeted tests respectively. The later #81 candidate at `b6a5ed7c` passed all 15 tests and 32 private KiwiSDR trials with this revision.
- **26 Dec, [#216](https://github.com/EdmundLimBoEn/tdigi/pull/216) at `73c4ca44`.** A stale capture badge survived a reconnect on the same dial. Reproduced with the desktop controller’s serialized snapshots. The feed now requires matching receiver, session, slice and connected attempt. Both event orders passed. The trial used a simulated DOM. #174 handles receiver shutdown and #189 reports the negotiated sample rate.
- **26 Dec, independent radio and decoder checks.** Four new IC-7760 tests failed on main, then all 23 CI-V tests and 120 additional simulated CAT, RTS and DTR cases passed. With the shared IC-705 bus, 79 tests passed. In a separate Hamlib trial a locked USB rig acknowledged CW while staying on USB. Readback caught the mismatch. The standalone and combined drivers rejected 511 bad replies apiece and recovered on the next frequency read. Both JS8 changes passed generated-IQ replay. Empty text helpers no longer qualify on a matching banner. A deleted WAV no longer hides the original exit or parser error. Full standalone matrices are queued. No physical radio or public reporting service was used.
- **26 Dec, [#217](https://github.com/EdmundLimBoEn/tdigi/pull/217) at `81cbc5ed`.** A single KiwiSDR connection can span multiple RF epochs. Stamp each slotted decode at capture and keep an updated slice state ahead of the next digital batch. Delaying jt9 across a gap and a reconnect previously produced three spots. The same three local calls now produce two reports. Queue tests passed 24 single-CPU repetitions. The earlier local run ended on SIGTERM. All checks passed at the same commit with one build job. No public spots were sent.
- **26 Dec, overlap through #217.** Checked 13,530 pairs of code PRs. Of the 295 conflicts, 18 involve only documentation. The new conflict with #44 is in the live session queue. Keep its explicit delivery results and error propagation together with the new ordering for each RF epoch. The Arch job on #98 failed to fetch Qt WebSockets from KDE with HTTP 403. Requested one unchanged rerun after the sibling jobs finished. No workflow checks were removed.
- **26 Dec, [#80](https://github.com/EdmundLimBoEn/tdigi/pull/80) at `e0cb3848`.** Replaced two private test dependencies with public session construction and a check of actual RTTY timing and dial. This removed two compile failures in the combination with #70 and #91. Both application orders produced identical files. Eight combined tests and strict Clippy passed. An interrupted release run was followed by a complete pass at the same commit with one build job.
- **26 Dec, radio and queue checks.** An IC-7760 response at address B2 produced an IC-705 label in the example. With an explicit ID query, 58 focused tests and 285 simulated serial cases passed, including custom addresses and 251 nonmatching IDs. Separately combined #44 with #217 and ran nine live queue and gap tests with strict Clippy. The temporary copy kept exhaustive delivery outcomes, error propagation and each batch’s RF context.
- **26 Dec, [#218](https://github.com/EdmundLimBoEn/tdigi/pull/218) at `6b1c8c5d`.** Independent PRs sometimes apply cleanly together but break a test build. The optional checker uses a temporary source tree and compiles all targets with SoapySDR. A first trial could hide a compiler error in the caller’s checkout by sharing its Cargo output. The revised checker isolates its output. Verified both the original failures and the fixed combinations. CI is unchanged.
- **26 Dec, evidence for the next corrections.** Rechecked all 13,695 pairs through #218. The count stayed at 295 conflicts, including 18 limited to documentation. A simulated 12 kHz WAV decoder produced a 12,345 Hz offset that reached the CLI as a valid decode in all six slotted modes. The candidate rejects offsets outside the captured audio band. In a separate import trial, the ADIF reader discarded the SWL flag. Check contact and QRZ reconciliation without counting listening reports as worked contacts.
- **26 Dec, [#219](https://github.com/EdmundLimBoEn/tdigi/pull/219) at `29f0e844`.** Both client error assertions could succeed before the test hung in the server thread. A 75 ms preemption reproduced the hang three times. The revised fixture identifies a missing command in about three seconds, including with a silent peer, and fails if the production read timeout is removed. Repeating all nine enabled cases 50 times normally and 100 times under contention passed. Fourteen checks also passed in combination with #92.
- **26 Dec, [#81](https://github.com/EdmundLimBoEn/tdigi/pull/81) at `b6a5ed7c`.** A valid generated FT8 plan on 20 m could fail because a hidden FT4 slice had no visible companion on the old band. A second test found a JS8 receiver tuning to 3,572,000 Hz instead of 3,576,500 Hz. The CLI now generates the target plan first, excludes hidden companions during placement and retains the tuning reference. Verified the wire commands in 32 KiwiSDR and 11 rtl_tcp scenarios, then repeated them with #207. All 15 tests of the combined CLI passed.
- **26 Dec, 04:29 UTC hosted checks.** The Arch check on #98 passed unchanged. The same KDE download failed on #219 before any crate built. Checking whether the pinned Qt source and version history can be retained safely. The native and packaging requirements remain in force. All 13,861 code pairs were checked through #219. Its only new conflict is with #92, which passed fourteen loopback tests in combination.
- **26 Dec, guarded rigctld transmission.** [#220](https://github.com/EdmundLimBoEn/tdigi/pull/220) requires XIT off or a confirmed zero shift before guarded PTT. An offset, an inconclusive answer or a missed deadline blocks keying while the independent OFF path stays available. This can refuse drivers that cannot establish either safe condition. A loopback proxy intercepted every key command. Physical radio behavior remains unverified.
- **26 Dec, 05:04 UTC hosted checks.** All ten checks passed for #80, #81 and #218. The other nine jobs passed on #219. Requested one unchanged retry for its Arch job after confirming the upstream KDE HTTP 403. A separate source-cache trial restored 6,375 Qt objects. Arch makepkg verified and extracted the archive with Git networking disabled and rejected an altered digest. Eight build-script cases passed, including a cold failure and recovery from a corrupt pack. Full Arch packaging still needs the hosted container.
- **26 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) at `bc7b8baa`.** The IC-705 read example now asks for the transceiver ID before reading either VFO. The verified constructor accepts an A4 model response even at a custom address and sends no VFO query after a wrong, malformed or rejected reply. All 285 serial cases passed. The documented command sent exactly three read requests on a pseudo-terminal. USB instructions now distinguish the host baud example from radio settings. No real radio was attached.
- **26 Dec, [#221](https://github.com/EdmundLimBoEn/tdigi/pull/221) at `d4823d63`.** An FT8 dial at the signed integer maximum panicked in the public planner. A zero sample rate could return a plan. The public Rust entry now checks frequencies, region and rate before placement. All 35 focused tests passed and two runs of an independent caller produced identical results. Profiles with several errors may see a different first diagnostic.
- **26 Dec, [#222](https://github.com/EdmundLimBoEn/tdigi/pull/222) at `61c3668b`.** A matching Sub dial could conceal a different Main frequency or active transmit shift. Four of five new tests failed before the fix. The 23 focused CI-V checks passed after it. A temporary source copy combining the guarded reads with the shared bus and cancellation work passed 79 tests. On the IC-705 the same VFO command means selected VFO. Keep the Main and ΔTX checks specific to the IC-7760. A front-panel change after the reads is still possible.
- **26 Dec, hosted checks and signal tests.** The unchanged Arch retry on #219 passed. The same KDE download returned HTTP 403 on #221. All 14,365 code pairs through #222 were compared. In a separate loopback test, the source clock at 12,300 Hz or 11,700 Hz produced a second copy of a 700 Hz CW message. With band-limited interpolation, all four CLI trials showed only the intended message. Testing gap, error and retune handling before publication.
- **26 Dec, [#223](https://github.com/EdmundLimBoEn/tdigi/pull/223) at `2257123f`.** An embedded NUL reached a loopback request. WebKit converted pasted newlines to spaces, so rejecting controls in the backend alone still allowed some malformed values to clear cached contacts. Six bad pastes and an overlong typed value were rejected on an isolated display. An embedded tab could no longer replace the test credential. Only test keys and a private credential service were used.
- **26 Dec, [#224](https://github.com/EdmundLimBoEn/tdigi/pull/224) at `ec37f86e`.** Two input orders reproduced the duplicate call. The corrected receiver rejected both before IQ arrived. All 32 valid boundary cases reached tuning and 160 invalid cases stopped before tuning. Another 100 handshakes confirmed that the client disconnected. A late invalid update remains a terminal error. This check covers insufficient input bandwidth. The separate interpolation work addresses plausible clocks with a small conversion ratio.
- **26 Dec, [#225](https://github.com/EdmundLimBoEn/tdigi/pull/225) at `9964d1c1`.** Also tried #53, #90 and #122 together with this branch. The combined adapter passed all 61 mode cases, both lock controls and 511 recovery checks. Two delayed replies shared the original 250 ms budget. A readback can only verify what the daemon reports, which can be cached.
- **26 Dec, integration check.** Built the temporary combined tree with the IC-705 identity check, IC-7760 Main and transmit offset guard, #220, #225 and both JS8 helper changes. Passed 978 debug tests, 809 release tests outside the desktop, 147 release desktop tests and 989 release tests with SoapySDR. All 118 Node tests, the separate transmit checks, five strict Clippy runs, 285 IC-705 pseudo-terminal trials and the command help and band checks passed. Verified the source still matched the input copy afterward. Separately, seven QRZ interface checks passed with #223, #88, #169 and #170 together. These experiments used temporary copies without changing any PR.
- **26 Dec, deferred audio drain.** A simulated capture failure discarded the last 600–1,320 available samples in an FT4 trial. A private change recovered `CQ K2ABC FN31` at 1,500 Hz with the real jt9 while still rejecting incomplete slots. Draining alone can delay revocation of a queued transmit request. The buffered audio also needs a reliable dial check. I held the change back and reproduced the permission problem independently on #180 using a virtual ALSA input and a blocked IC-7760 dial query.
- **26 Dec, [#226](https://github.com/EdmundLimBoEn/tdigi/pull/226) at `6f8c9c15`.** KDE returned 403 during several Arch jobs. This change reuses a source pack for the pinned revision and checks it before use. The package recipe still verifies the archive. Truncation, a missing tag and an extra commit all failed local validation. Cold runs need the server. Docker was unavailable locally, so the complete container build and hosted cache transfer need hosted verification.
- **26 Dec, [#227](https://github.com/EdmundLimBoEn/tdigi/pull/227) at `aba36525`.** Apply the offset only to the first enabled file slice after saved and command-line exclusions. Correcting the first dial recovered both FT8 messages while FT4 remained unchanged. Three command trials with #99 and all 11 preview and offset tests passed in a separate source copy.
- **26 Dec, transmit checks across branches.** Held split, frequency, XIT status and XIT offset replies in the combined #92, #180, #209 and #220 source. All 11 cancellation cases sent OFF, never sent ON and wrote zero PCM samples. The five uncancelled controls each wrote 120 samples to a loopback sink and returned to Ready. This exercised a private software server only.
- **26 Dec, JS8 WAV cleanup.** #228 keeps the decoder or parser error when removing the WAV fails. A successful decode still reports a cleanup fault. A separate assembly trial passed 16 unit tests and both JS8 replays. Real helpers decoded the two-slot receive-only message.
- **26 Dec, decoded frequencies.** #229 checks reported signal offsets against the 6 kHz Nyquist frequency of 12 kHz audio. Every profile accepted 5,999 Hz and refused 6,000 Hz or more. Six long malformed responses produced no partial results.
- **26 Dec, Alpine recipe retrieval.** #230 addresses the raw recipe HTTP 503 failures seen on the log and on #222 and #223. A private HTTP service exercised the actual archive writer, with a synthetic package database and verifier. No changes to CI or package verification. Local Docker access was denied.
- **26 Dec, integration through #230.** The three new branches added no textual conflicts in 15,753 code pairs. A separate temporary build of #224 and the native capture update passed 33 focused checks. Holding an FT4 decode while the primary Kiwi clock failed kept the completed pre-error call and the live sibling. Replaying the old event after reconnection added no duplicate to the loopback reporter. The JS8 qualification and CLI trial passed 10 command tests, 23 core tests and two replay tests, including the real reference probe.
- **26 Dec, recovery and AppImage verification.** After the server restarted, I confirmed the same `origin/main`, the open PRs and the pending commits. Restarted all six incomplete matrices from the beginning. On #230 at `9a07cb71`, Alpine’s pinned `abuild` linked local patches and downloads to a random path. Six runs with the real tool on synthetic recipes produced six digests and eight broken links per archive. With a separate working directory, three builds under each Python version agreed byte for byte and retained every file. Bad source bytes stopped each verifier. The full container remains a hosted check.
- **26 Dec, combined radio and JS8 checks.** The temporary radio build passed 114 core and 36 desktop tests, 90 interrupted reads, nine interrupted writes and 285 IC-705 pseudo-terminal cases. It kept the two expected contacts across a primary clock failure and reconnect. The separate JS8 build passed 49 focused core, ten command and two replay checks plus the three real-helper IQ tests. A 6,000 Hz result with a removed WAV reported the signal error.
- **26 Dec, mapped audio.** The separate queue-drain experiment remains deferred. Earlier transmit revocation still leaves dial and reporting freshness unresolved. #29 already isolates a full channel queue, so I did not duplicate that change.
- **26 Dec, combined CLI checks.** On a disposable copy with the radio, JS8, IQ and file replay changes, 26 decoder discovery and spectrum tests, four replay cases, 51 core checks and strict CLI and core Clippy passed. The installed jt9 ran its help command, and both real JS8 helpers passed qualification. A separate 35-case offline spectrum check covered two sample formats, 12 kHz to 2.4 MHz, and malformed input. Both blocked output streams responded to Ctrl-C. The first trial command omitted the expected outcome argument. Supplying it fixed the harness invocation without source changes.
- **26 Dec, [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) at `1b20021c`.** Interruption at any of 30 serial read positions used to break CI-V control at 4,800, 9,600 and 19,200 baud. All 90 reads and nine interrupted writes completed within the original command deadline with exactly one request each for identity, mode and dial. Also rechecked 285 pseudo-terminal cases. The full restarted matrix passed. USB, firmware and physical operation still require hardware.
- **26 Dec, reporting when both output streams block.** A private #191 harness held resolution of one valid spot already written to the console. Disconnect, Ctrl-C, a normal panic and a panic with stderr drained before resolution all discarded it. When the default panic hook itself stalled on stderr, one 192-byte loopback datagram left before unwinding could revoke reporting. No unwritten or post-revocation spot was sent. Changing the process-wide panic hook for this one case carries wider risk. Keeping the limitation documented.
- **26 Dec, CLI cancellation and resampling.** Testing Ctrl-C during each new helper check exposed surviving children and temporary files. The corrected command trials exited 130 after 9 ms for jt9 and 15–25 ms for each JS8 probe, including the WAV step. Both cleaned up and stopped on full output pipes. Closed stderr kept the original failure status. In a separate clock experiment, 39 packets at 12,300 Hz yielded 19,480 output samples before a gap instead of 19,481. Compensated addition recovered the final point there and at three measured fractional rates. All 105 rate cases and 315 changing frames passed again. Repeat the full checks before opening those PRs.
- **26 Dec, integration planning.** The 178 published code PRs through #230 fit into eleven disjoint test sets. Eleven CLI changes each overlap the other ten. The nine groups unaffected by changes to #52, #180 or #230 produced identical paths, file bytes and permissions in both application orders. Formatting and all nine JavaScript runs passed. Started checking the Rust builds of those disposable copies.
- **26 Dec, JS8 qualification** — [#231](https://github.com/EdmundLimBoEn/tdigi/pull/231) verifies the exact text of the known Normal frame before caching success. Eight malformed or incorrect replies were rejected. All six direct trials cleaned up. A combined trial with cancellation and related JS8 fixes passed 39 focused cases and all three real IQ cases. I reran the full matrix from scratch after the server interruption.
- **26 Dec, primary audio failure.** [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180) at `dbeab85f` now revokes queued transmit permission from the input callback. The earlier branch kept permission during all 15 injected faults while the receiver thread was in a dial query. All 40 new fault trials cancelled permission without losing the original diagnostic. Unused stereo channels and healthy controls were unaffected. See #177 for the separate Arm check.
- **26 Dec, combined checks.** Restored missing QRZ validation and the transmit-offset, mode exclusion and band-selection cases in a temporary test copy. All 120 desktop JS tests and 65 targeted Rust cases passed, including guarded PTT on Hamlib’s dummy backend. The eight Linux recipe tests and the Arch cache and branch-check fixtures passed. A fast synthetic KiwiSDR sender overran a live queue by three blocks on the loaded host. The same four signals at receiver cadence returned exactly `CQ TEST` on the intended dial with no image or overload.
- **26 Dec, timeout diagnosis.** A larger combined release run failed one of 658 core tests. Holding the frequency client after sending `f` gave the mock time to close its socket. All five delayed runs on unchanged main reproduced a disconnect where the test expected a timeout. This is the radio query test. #219 exercises the separate PTT path. Testing a silent peer that waits for the client to disconnect, with a bounded wait of its own.
- **26 Dec, hosted and local checks.** #52 at `1b20021c` and #231 at `10c587c3` passed all ten hosted checks. The log-only #51 at `1354ed77` encountered an upstream KDE HTTP 403 on Arch and three partial WS source downloads on macOS. #180 hit HTTP 503 obtaining Alpine sources. Requested one retry of that job without changing its code.
- **26 Dec, settings and decoder checks.** #135 still migrated two custom sample rates on the old FT8 dial. A disk-backed trial showed an antenna edit moving the center by 4.5 kHz and enabling FT4. The stricter candidate preserved explicit profiles in 36 cases with and without JS8. In a separate JS8 direct API test, retrying a failed slot combined `BEFORE` and `AFTER` across the error. The live worker needs to flush earlier frames, while the public single-slot entry point must discard them on error.
- **26 Dec, [#230](https://github.com/EdmundLimBoEn/tdigi/pull/230) at `2da058a2`.** The hosted rebuild exposed different source archives for an identical runtime. Alpine abuild left absolute symlinks to a renamed temporary directory. With the pinned abuild script and BusyBox, the former version produced six digests and eight broken links per archive on the local fixture. Giving each recipe a disposable external source directory yielded identical archives within each Python version, zero broken links and unchanged checksum refusal. Docker was unavailable locally. The full hosted build is pending.
- **26 Dec, [#232](https://github.com/EdmundLimBoEn/tdigi/pull/232).** With 12,300 Hz input and 12 kHz output, one CW call also appeared 300 Hz away. The new filter suppressed the unwanted copy in local trials. The final revision preserved the last scheduled sample across gaps and stream ends. It adds up to 8 ms of lookahead at 12 kHz. Converting a 12,300 Hz stream used about 0.37% of one CPU core. Simulated multi-megahertz rates cost up to 99%. No radio hardware or public receiver was used.
- **26 Dec, overlap through #232.** Of 16,110 code branch pairs, 331 have file conflicts. The new conflict is the clock check in #224. Retain its bandwidth requirement before #232 converts valid input. The combined trial also included #74, #80, #178 and #183. All 49 focused receiver tests and four CLI cases passed.
- **26 Dec, [#233](https://github.com/EdmundLimBoEn/tdigi/pull/233).** The example recording produced 547 bins across 109 complete rows. A full pipe blocked the first implementation. The final command responds to Ctrl-C during either output write. The peak levels use desktop smoothing and have no absolute power calibration.
- **26 Dec, combined verification.** Both orders of the second group of 34 changes produced identical files. All 401 non-desktop and 96 desktop release tests passed. With SoapySDR enabled, 377 core tests passed and `failed_audio_stop_is_not_reset_until_retry_succeeds` stopped at a disconnected channel. Delaying thread creation by 180 ms reproduced the same line and error. This group omits #56. I am exercising the group with that timing fix included. The first group is waiting for the new #118 and #135 revisions.
- **26 Dec, [#234](https://github.com/EdmundLimBoEn/tdigi/pull/234).** ADIF SWL reports stay in the original record sequence for QRZ reconciliation and are excluded when deriving worked or confirmed status. The combined import path with #58, #169 and #193 passed 18 core, five desktop and 29 JavaScript tests. Existing local confirmations lack the provenance needed for automatic repair.
- **26 Dec, verification after #234.** The 182 code branches have 349 conflicting pairs out of 16,471. Of these, 21 conflict only in documentation. The pending JS8 worker fix now separates direct retries as well. A single-slot retry had combined `BEFORE` and `AFTER`. It now emits just `AFTER` with low confidence. The standalone clock command found a working busctl after a broken interpreter on PATH. All 30 interrupt checks reaped the probe.
- **26 Dec, [#235](https://github.com/EdmundLimBoEn/tdigi/pull/235).** `tdigi m1 check-jt9` prints the resolved decoder path after a successful help probe. The original command left a stalled child running on Ctrl-C. The final trial stopped the probe in 9 ms and removed its scratch directory. This checks launch only.
- **26 Dec, [#236](https://github.com/EdmundLimBoEn/tdigi/pull/236).** `tdigi m1 check-js8` checks version, help and WAV support without a receiver or a profile. Interruptions at all three stages reaped the helper. When integrating #231, pass cancellation to its extra text probe as well.
- **26 Dec, overlap through #236.** The 184 code branches have 385 conflicting pairs in 16,836 comparisons. Of those, 27 are documentation only. Both new commands extend the CLI dispatcher. Keep each command’s early exit ahead of receive setup. Three paced replays of the #230 and #232 download failures completed with the revised #118 cap. A stopped transfer was abandoned after 32 seconds. A separate SoapySDR test failed with a directory name ending in `so`. The native loader treated the directory itself as a shared library. All six ordinary directory controls passed across `/tmp` and `/dev/shm`.
- **26 Dec, [#237](https://github.com/EdmundLimBoEn/tdigi/pull/237).** The simulated rigctld server closed its connection after 150 ms even when the client was still waiting to run. This produced a real EOF during a timeout test. The test now confirms the frequency request and keeps the connection open until the client times out. Explicit EOF, missing timeout and missing command controls distinguish the failure modes. The original deadlines remain unchanged.
- **26 Dec, [#135](https://github.com/EdmundLimBoEn/tdigi/pull/135) updated at `c2501136`.** The original desktop picker wrote its single-slice default at 12,000 samples/s. Editing the antenna also moved a single 20,250 or 24,000 samples/s receiver by 4.5 kHz. Across 36 load, edit and save trials with and without JS8 helpers, only the old 12 kHz single-receiver default acquired automatic slices. A deliberately identical profile is indistinguishable. The JS8-only retune and CLI award fixtures also passed a combined four-test check with #231 after both helpers learned to unpack the reference frame.
- **26 Dec, follow-up checks.** Rechecked all 184 branch pairs involving #135 after the update. There are 385 conflicts across 17,020 code pairs, 27 only in documentation. The SoapySDR diagnostic regression failed with a forced `so` suffix and passed with the directory path correction. All twelve native path cases passed. The first CLI mode override moved an untouched 80 m Kiwi from 3,572,000 to 3,576,500 Hz and lost FT4. It also probed already-visible legacy JS8 before reporting missing IQ. Both now have targeted regressions. The corrected implementation is under test.
- **26 Dec, decoder selection.** Restoring one hidden mode in a CLI trial also changed a different 80 m KiwiSDR receiver’s center from 3,572,000 to 3,576,500 Hz, dropping FT4. Asking for an already visible mode could also change the error on legacy profiles. After narrowing the override, four real jt9 replays decoded all ten expected messages. Three JS8 speeds decoded the full fixture and six local WebSocket runs preserved receiver consent, including two same-host swaps. Eleven combined selection tests passed in a disposable copy.
- **26 Dec, parser and helper checks.** The ADIF field-name candidate correctly handled all 1,536 custom name and embedded-tag cases. It preserved entity, log ID and confirmation across 500 valid multiline records and rejected 5,000 malformed line endings. In a separate combined trial with #231 the first-heard and checksum tests initially failed helper qualification. Both now pass with distinct messages for the reference frame and the frames under test. The individual branch passed the same replay cases, three filter unit cases and strict CLI Clippy.
- **26 Dec, shared download budget.** Replaying two slow transfers followed by two HTTP 503 responses exposed a case where a working stream could not finish. A new regression also caught a total request budget increase if all four URLs transferred slowly. Reusing at most one mirror’s unspent allowance preserves the original 840-second stream budget on #118. Both interpreters passed the four offline fetch tests, 39 additional budget cases and 5,013 header checks each. A local curl stall ended after 31 seconds. Full-duration trials are in progress.
- **26 Dec, [#238](https://github.com/EdmundLimBoEn/tdigi/pull/238).** Qt 6.4.2 generated independent WSJT-X Decode inputs in both supported stream formats. Rust decoded all 3,714 supported messages and rejected 928 unsupported modes and all 241,408 incomplete prefixes. Six isolated changes to the parser passed the old reader tests and failed the new tests. The production parser is unchanged.
- **26 Dec, comparison through #238.** The Qt tests added no conflicts. Of 17,205 code branch pairs, 385 conflict, including 27 only in documentation. Four more temporary groups covering eleven changes produced identical files and permissions in both orders. All four formatting checks and all 116 JavaScript cases passed. In the larger temporary copy, 91 CLI and executable tests, 36 core tests, 11 replay tests and strict Clippy on both crates passed. A queue-order trial then found that #69 could move a station and multicast setting across a pending session end. An audio trial also found that a stale positional ALSA ID can resolve differently after a device rescan. Both need investigation before relying on those combinations.
- **26 Dec, JS8 slot failures.** [#239](https://github.com/EdmundLimBoEn/tdigi/pull/239) preserves earlier JS8 messages through live decoder failures. A synthetic session lost both pending headers before the repair. Each appeared once afterward with its original radio context. The combined CLI replay also kept two CQ lines on screen while delivering all four decodes and both Close packets to a loopback listener. A closed pipe and simulated full disk returned errors without changing the saved profiles or logbook.
- **26 Dec, monitored JS8.** [#240](https://github.com/EdmundLimBoEn/tdigi/pull/240) removes the jt9 requirement from monitored band changes with only CW and JS8. The original branch refused a valid retune at 14,078,000 Hz. Real helper and synthetic IQ checks passed for each JS8 speed, with missing jt9 still blocking the mixed plans.
- **26 Dec, second group with #56.** Delaying watchdog creation by 180 ms produced 12 failures in 12 trials without #56 and 12 passes with it. In the latter copy 499 workspace tests, 507 release tests with SoapySDR, 33 JavaScript tests, formatting, the build and all five strict Clippy checks passed. These checks used temporary files only.
- **26 Dec, comparison through #240.** Of 17,578 pairs across 188 code branches, 392 have overlapping edits, including 27 confined to documentation. Unpublished follow-ups address two findings from combined testing. An edit queued after a session boundary could change the station on the previous receiver’s last WSJT-X Status. A missing positional ALSA hint could silently redirect an audio query from device 1 to 0 or from 8 to 10.
- **26 Dec, reporter lifecycle.** [#241](https://github.com/EdmundLimBoEn/tdigi/pull/241) closes a gap in the public API before start and after either stop method. One earlier test delivered four stale spots and lost a fresh one. Events now require a live session. Admitted spots survive a normal stop and consent revocation remains separate. Loopback only. No desktop report to the public service was observed.
- **26 Dec, CLI receiver status.** [#242](https://github.com/EdmundLimBoEn/tdigi/pull/242) adds `--receiver-status` for live and replay. It keeps decoded text on stdout and reports clocks, actual device values and connection attempts on stderr. The trials covered busy receivers, disconnects, retry timing, typed kick guidance and redaction. Third-party drivers can still print their own messages independently.
- **26 Dec, comparison through #242.** Of 17,955 code pairs, 412 have overlapping edits and 27 of those touch only documentation. The new CLI readback shares the live event path with the WSJT-X, reporting and slice status changes. Keep its diagnostics on stderr and forward receiver events independently of display filtering.
- **26 Dec, #118 at `ec2f91e2`.** An interrupted archive that had already advanced on a second request could still run out of time. Five of six local curl replays initially succeeded. The Linux pattern from #135 failed. The last attempt can now use up to 180 seconds of unused mirror time while retaining the original total limit of 840 seconds. All six verified the full 80,018,734-byte fixture. The slowest took 580.81 seconds. The app build still fails on a bad checksum or exhausted budget.
- **26 Dec, combined build.** A private integration copy passed 1,035 debug tests, 862 non-desktop release tests, 147 desktop release tests, 1,046 release tests with SoapySDR, 120 JavaScript tests and all strict Clippy variants. It also passed virtual IC-705 serial checks, the Hamlib dummy test and a separate simulated receiver and band change. A full directory comparison found no changes after testing. The latest CLI, ALSA, WS packaging and WSJT-X changes are being verified in a separate copy.
- **26 Dec, recovery after the stream interruption.** Confirmed the 191 open Astra PRs, restarted the incomplete suites and kept the completed results on their original commits. The two additional curl trials modelled the #238 macOS and AppImage download failures using local sockets. Both resumed and verified the entire archive in 442 and 468 seconds respectively. These timings measure the local replay. The hosted failures are still listed above.
- **26 Dec, integration checks.** The private combination of audio-device selection and WSJT-X changes passed 54 focused cases and strict Clippy. Each device direction passed all 65 virtual ALSA selection checks. The queue tests cover listener changes around session starts and stops. Full tests of each individual revision are running separately.
- **26 Dec, source references.** Checked the evidence links for the radio and parser changes against pinned source files. Corrected line references on #120, #165, #224 and #238 and added two references for IQ samples. The code commits are unchanged. The IC-705 revision also has local tests for frames completed exactly at the poll deadline.
- **26 Dec, #243.** `--slice-info` attaches the slice name, dial and signal frequency to each digital decode. A loopback message at the same 2,200 Hz audio offset appeared at 14,082,200 and 7,049,700 Hz. The fields stay on the terminal side of any UDP or reporting paths.
- **26 Dec, #244.** The CLI lists compiled receive sources and can scan or probe local SoapySDR receivers. A synthetic two-channel device reported 240,000 and 480,000 samples/s. Discovery names the model without claiming a current gain, tuner or bias setting. The process trace showed no stream starts or network connections.
- **26 Dec, comparison through #244.** Checked all 18,336 pairs across the 192 code PRs. Of the 448 pairs with overlapping edits, 30 touch only documentation. #243 shares the suffix and replay tests with other CLI work. #244 extracts the SoapySDR test plugin setup, so keep the directory handling and harness checks together.
- **26 Dec, #245.** A temporary plugin directory ending in lowercase `so` went through the loader as a library on Linux. The fixture now passes an unambiguous directory path. When combining with #244 keep the regression in the harness and use the shared path helper in both tests.
- **26 Dec, #246.** `m1 replay` and `m1 live` accept a depth for one session. All three settings recovered the four FT8 and FT4 messages. A virtual live FT4 run confirmed both the saved and overridden depth. The trial verified option handling. Relative sensitivity remains unmeasured.
- **26 Dec, #247.** `--awards-adif` builds an in-memory index for live or replay. A US sender was confirmed on 20 m and new on 40 m. A portable JS8 sender now has matching DX and award output. With #187, pass the chosen country table to both lookups. With #234, retain the heard-only exclusion.
- **26 Dec, comparison through #247.** Of 18,915 branch pairs, 480 had overlapping edits and 31 overlapped only in documentation. The 3,510 comparisons with other open PRs found 53 overlaps. #247 touches a new hunk shared with #43 in the desktop award code. A separate trial applied #243, #245 and #246 in both orders with identical results across 357 files. Formatting and all 29 JavaScript tests passed.
- **26 Dec, audio routing.** Removing only the listed `radio:1,0` alias redirected a custom ALSA plugin with device before card. Both capture and playback opened card 1 device 0 instead of card 0 device 1. The direct ALSA control kept the original device. Holding the pending input and output updates for a narrower fallback and checking whether the same names bypass the startup reservation.
- **26 Dec, WSJT-X listener order.** Updated [#69](https://github.com/EdmundLimBoEn/tdigi/pull/69) to `00fc85c7`. The previous queue could replace settings across Begin or End and send an earlier session under the next station’s call and multicast TTL. Verified both boundaries, 20 loopback runs, 40 further repetitions and 10,000 edits behind a full queue. A separate full-queue test caught a lost contact when the operator undid an edit. All four Rust suites and strict checks passed. UDP tests cover local acceptance and loopback delivery.
- **26 Dec, combined verification.** Ran the commands in the review guide for each of the 15 pinned groups through #242, including the alternative `02b`. All 15 compiled with the desktop, SoapySDR and test targets. These checks cover the exact revisions in that table. Later commits, including the latest change to #69, are verified separately. The current #118 passed all ten hosted jobs. Other branches continue to hit HTTP 503 or timeouts while fetching the upstream WS archive.
- **26 Dec, #52.** Updated the IC-705 and shared CI-V polling path to `a8e94d77`. A broadcast finishing at or beyond the poll deadline is returned once by the next poll. Both addresses passed tests one nanosecond before, at and one nanosecond after the boundary. Checked the corrected Hamlib references against the pinned files. All 285 pseudo-terminal trials and the workspace checks passed.
- **26 Dec, combined audio and radio trials.** In a temporary copy combining the pending audio fixes with #52 and the other receive changes, 160 focused core and 28 CLI tests passed. All 65 device-name controls passed in each direction. In 12 simulated reopens through alias pairs, no dial query preceded release of the held input. Every retry detected a changed dial. All eight Stop cases exited cleanly and both switches away from USB mode were rejected. This was a local test with pseudo-terminals and virtual audio. The branches stay independent.
- **26 Dec, #248.** A longer E in a synthetic `CQ TEST` line reduced confidence from 0.92 to 0.39. Incremental rendering now shows the warning at E and keeps it until the next line. Raw decoder records and the threshold are unchanged.
- **26 Dec, audio output check.** The unpublished change to #202 failed its desktop test at `768ef8fe`. That test expected an unlisted custom ALSA alias to open as CARD followed by DEV. A virtual device accepting DEV first had already demonstrated why that assumption can select another output. I am exercising explicit IDs and the supported `plughw` shorthand on both the speaker and transmit paths, including two usable destinations with the arguments reversed.
- **26 Dec, #249.** The CLI can show only CQ calls in live and replay sessions. Single and multi-receiver loopback, JS8 metadata and CW output checks passed. The first debug run hit the known empty KiwiSDR setup read at `multi_kiwi/tests.rs:149`. Repeating the full debug checks on `16f64aa5` passed. The PR leaves the separate mock fix in #61.
- **26 Dec, #83.** At `543b1cf3`, Stop during a CI-V mode reply prevents the next dial request. Verified eight interrupted paths, both mode changes without Stop and twelve more process runs with virtual audio. The combined #52 and #83 trial also passed the same ten Main and Sub checks.
- **26 Dec, comparison through #249.** Across 19,306 pairs of code PRs, 500 had overlapping edits, including 31 sharing only documentation. #248 introduced no conflict. For #249, forward local WSJT-X events before filtering and keep the DX lookup on visible calls. Only successfully printed decodes qualify for public reporting. The revised #83 and #222 introduce the same `read_before` helper. Keep one copy and both sets of IC-7760 tests at the shared insertion point. The temporary combined radio trial ran both sets.
- **26 Dec, replay and integration checks.** The third pinned group passed all four Rust suites, 30 JavaScript tests and the five strict Clippy runs. In a separate temporary copy with the new CLI options combined, four messages decoded from the mixed IQ fixture. CQ filtering kept two JSON lines while the two loopback WSJT-X IDs received two decodes each and both Close packets. A closed reader exited quietly. A full destination reported one write error. A separate WAV trial missed an entire FT4 slot when six 48 kHz samples preceded its boundary. Fourteen of 56 timing cases failed. Testing alignment before conversion to 12 kHz.
- **26 Dec, fractional capture boundaries.** The mono WAV candidate now drops the initial partial slot at the recorded rate. All 56 alignment cases passed, including nonfinite samples in the skipped prefix, as did the 594 header cases, 35 recording checks and four cancelled decoders. The existing IQ path also missed six of twelve boundary cases at several rates. In a separate branch the original core test lost the exact slot. The correction preserved the complete slot, rejected a start one nanosecond early for the same sample count and matched every PCM sample of a longer recording with real trailing silence.
- **26 Dec, text after reconnect.** [#250](https://github.com/EdmundLimBoEn/tdigi/pull/250) compares RF identity when grouping CW and continuous text. A loopback receiver sent C before disconnect and Q after reconnect, both in segment 1 on the same dial. Main highlighted a false CQ in all three real-time trials. The new feed kept both rows separate at gaps from 2.60 to 2.92 seconds. I used the desktop controller and Node renderer, without a public receiver or graphical session.
- **26 Dec, playback selection.** #202 now points to `f624d679`. When an ALSA listing disappeared, a plugin accepting the device number before the card number could silently reverse them. Restrict unlisted positional IDs to standard `hw` and `plughw` forms with unpadded decimal numbers. Custom outputs need an exact listing. After correcting the earlier test assumption, both desktop sinks and the CLI passed, along with 373 debug and 381 full release tests. The virtual devices cannot verify physical cabling.
- **26 Dec, combined verification.** A private integration copy through the CLI filter work passed 1,059 debug tests, 884 non-desktop release tests, 148 desktop release tests, 1,070 full release tests with SoapySDR, 120 JavaScript tests and all five strict Clippy checks. Separately ran 17 QRZ tests, 89 radio and decoder checks, the Hamlib dummy, an IC-705 serial fixture and the simulated receiver band test. The source comparison was clean after testing. This copy preceded the latest device selection changes. No combined commit or PR.
- **26 Dec, shared input after cancellation.** #147 at `3ac0966e` covers two additional paths to the same physical input. Custom ALSA plugins can place the device argument before the card argument, and `hw` and `plughw` can address the same device. The earlier version read the dial while an old open still held the input on six trials of each kind. The final 24 retries waited for release and ran a fresh query, including 12 with a mismatched dial. Stop still returns even if the driver remains stuck. Checked only virtual devices and serial pseudo-terminals.
- **26 Dec, decoder samples.** The private build combining the slotted IQ correction with WAV replay, JSON Lines, CQ filtering and UDP delivery passed all 12 IQ and 56 WAV boundary runs. The mixed FT8/FT4 file produced four plain records, two displayed JSON CQ rows and four WSJT-X decodes across two IDs. A closed reader stopped cleanly and the full-output device gave one write error. A second loopback test reproduced identical RTTY segment numbers after reconnect. Retaining the numeric connection attempt separated the 12 RTTY rows without exposing receiver addresses.
- **26 Dec, Listen export.** #119 at `39e0f8b2` accepts the low and high filter edges together. Checked 105 exported files, rejected half specifications and unsupported modes, and matched the nine labels in help. Synchronized file shortening and growth now fail safely, including when the writer supplied an entire final block. The eight file-change cases and 16 publication and cancellation controls all passed. Earlier revisions could publish a shorter or longer recording. Same-length edits remain undetectable.
- **26 Dec, reproducible combinations.** Added four pinned sets to the guide. They include #243 through #250 plus newer revisions of #52, #69, #83, #147 and #202. Applying each set both ways in temporary copies matched the expected source and executable bits in 2,872 more comparisons. All four passed formatting and 29 Node tests per set. The comparison keeps #119’s earlier revision. Its new filter and file checks were tested independently.
- **26 Dec, selecting a capture device.** #64 at `c75c3ec0` keeps the exact input ID for custom ALSA plugins. Removing just a listing previously redirected a device-first capture from card 0 device 1 to card 1 device 0. Both virtual routes were observed independently. The final CLI rejected the missing route and kept explicit unpadded `hw` and `plughw` aliases. All 65 virtual cases passed twice, plus the custom plugin check. Physical hardware remains unverified. The published build helper passed its remaining four groups through #250.
- **26 Dec, first-heard filtering.** [#251](https://github.com/EdmundLimBoEn/tdigi/pull/251) keeps grid and DXCC history across slices within one invocation. FT8 and FT4 output with no filter stayed byte-identical. Two loopback receivers shared their history without drops. Replayed the JS8 fixtures with #231’s stricter helper probe in a separate copy. Both pass after giving the qualification frame its own reference reply.
- **26 Dec, queue and overlap witnesses.** Dropping X from CXQ on a full queue produced a highlighted CQ in the actual desktop renderer for both forms of the core event. The per-slice segment change removed both highlights. Independently, two simulated KiwiSDRs receiving the same X caused the same display error when duplicate suppression kept the other receiver’s copy. Twenty-five Hz is the existing tolerance. Shifting the second signal 100 Hz away preserved CXQR on the first. The overlap change passed both cases without changing the number of emitted events. A separate 129-slot JS8 replay passed all four frame and byte boundaries, followed by 4,096 generated assembly cases.
- **26 Dec, offline waterfall.** [#252](https://github.com/EdmundLimBoEn/tdigi/pull/252) exports the same full-band spectrum rows used by the desktop to a PGM image in chronological order. Across six rates and two file formats, each of the 4,320 direct Fourier probes matched within one grayscale level. Checked cancellation and concurrent file changes at sync. Same-length edits and changes after the final length check remain possible.
- **26 Dec, temporary decoder overrides.** #253 keeps visibility changes in the invocation. Tested both flag orders and confirmed that a missing consent or conflicting choice opened no receiver. The profile retained its bytes, inode and timestamp. The clock probe also caught an expired reply from a child that finished while the caller was paused for 3.2 seconds. The separate clock change is queued for full checks.
- **26 Dec, replay from an audio recording.** #254 discards the initial partial slot in the input clock before converting to the decoder rate. The timing trial improved from 42/56 to 56/56 at four rates and still rejects a short final slot. Of 594 RIFF headers, 539 were rejected and 55 accepted as expected. The combined command also retained the 56 slot cases, all 12 IQ alignments, four UDP decodes with only two CQ lines displayed, 12 reconnect records and the four 129-slot JS8 signal cases.
- **26 Dec, the first sample and the audio clock.** #255 gives the USB slice and slot framer the same fractional start. A 48 kHz input beginning 125 microseconds early now produces a complete slot after 360,006 pairs. At 360,005 it still produces none. #254 addresses the demodulated WAV path separately. Separate reporter checks also confirmed 66 expected FT8 and FT4 sender decisions, including bare CQs for calls that resemble locators.
- **26 Dec, machine-readable reception.** #256 adds one JSON record per delivered event. No raw JS8 frames or receiver URLs are added. Messages and slice names remain user data. The trial exposed an RF epoch missing after a Kiwi reconnect and the corrected test now gets two epochs. With accelerated IQ and a busy host, a continuous decoder can still drop audio. Synchronous output can block. The PR records the stress cases and a missed deadline on an earlier low-priority run.
- **26 Dec, JS8 assembly.** The first partial previously acquired a fragment also emitted as a separate message. The fix checks both limits before updating the message. All four synthetic signals passed with no slot loss. The decoder helpers were simulated.
- **26 Dec, CW delivery.** Full live queues can lose a character without losing audio. The next accepted character starts a separate display segment for that slice. The real dispatcher and Feed renderer reproduced the false highlight with a simulated DOM. This complements #250 for reconnects.
- **26 Dec, portable DXCC.** A leading MM or AM can specify the operating country. Trailing mobile markers remain ineligible. Complete exact entries win first, then a matching exact call without a portable suffix. This preserves the Shetland exclusion and the Spratly Islands exception. Tests used local data and an offline CLI replay.
- **26 Dec, [#260](https://github.com/EdmundLimBoEn/tdigi/pull/260).** A one-contact import was copying an entire logbook twice. The import now stages one copy and checks the buffered write before replacing the original. Synthetic QRZ entries survived a conflicting ADIF update, a failed save and a successful retry. A separate Linux file-size limit forced the final write to fail without replacing the log.
- **26 Dec, offline checks before publication.** The FT8 and FT4 message parser disagreed with the pinned codec on 980 of 36,204 inputs. A local correction matched every case. Both decoders recovered all 22 expected waveform examples. The first reduced-priority package run timed out on the loaded host. The unchanged suite passed in 19.93 seconds at ordinary priority. In a combined trial I initially sent a pre-Arm epoch. It correctly left the newer Arm intact. With the post-Arm epoch the 31 desktop transmit tests passed. All of these checks stayed off air.
- **26 Dec, receiver and packaging follow-up.** Starting with actual Main and USB A defaults exposed 24 wrong mappings in 120 cases on #150. The candidate restored all 120 and passed 72 empty-catalog checks. Serial settings still need separate work. For #118 I replayed the available transfer lengths from six interrupted downloads with local curl. All six completed, along with the fresh slow transfer and three cases with a slow or refusing mirror. The current packaging jobs still use the fetcher on main.
- **26 Dec, working frequency choices.** A disabled JS8 Fast override could make a 20 m table look full with CW still missing. #261 keeps the imported rows intact and offers CW. The test exercised the settings editor with a simulated DOM.
- **26 Dec, combined checks through #260.** All six new pairs compiled with every target and passed formatting, 29 Node tests per pair and 4,290 file comparisons in both application orders. A separate combined checkout exercised the desktop sender check with the transmit consent changes in #133 and #177. After correcting the trial to use the revision returned by Arm, 31 desktop, 40 core, 83 CLI and 12 clock and country tests passed with strict Clippy. No transmission was started.
- **26 Dec, CW overlap.** Before #262, a 1,015 ms gap in the first receiver's CXQR let the desktop highlight CQ after the other KiwiSDR had delivered X. The same audio produced separate C, X and QR after the fix. #250 handles reconnections and #258 covers missing live capture blocks. All three changes preserve the original text.
- **26 Dec, standard calls.** #263 accepts A61AA and E51PDX and rejects the reserved Q prefix. A wider offline encoder trial decoded 16 of 16 recordings on the installed jt9 and 15 of 16 on the bundled version. In 22 further cases the bundled FT8 decoder consistently suppressed /R messages in noncontest mode. Kept that receive policy separate from the parser. No radio was connected.
- **26 Dec, settings preservation.** #264 uses the same strict representation for all four settings variants with no payload. A previously accepted serial port under VOX, for example, is now diagnosed before another save can discard it. Valid profiles retain their existing on-disk format. The full build passed with 26 settings tests in the focused run.
- **26 Dec, mixed CW and FT8 under load.** Group 05 (#174, #179, #212 and #216) passed 315 release checks outside the desktop and 67 in the desktop. The combined Soapy run reproduced the known scheduling race in the unchanged `paused_live_cw_consumer_does_not_stall_ft8` test. The sum of delivered and dropped CW characters was 250 out of 260 expected while the test was producing audio faster than the live queue could drain. Kept the failed result. Group 05b adds the independent fixture pacing fix from #205 for comparison on the same host.
- **26 Dec, desktop sender.** [#265](https://github.com/EdmundLimBoEn/tdigi/pull/265) checks the sender against My Call before a job can start. The focused run exercised 10 desktop and 10 core tests. An offline combination with #177 and the standard-message checks also passed 20 cases covering the dial and one-use consent. No keying or RF. The unmodified combined debug rehearsal hit one IC-7760 simulator control error after the release suites passed. An isolated run reproduced it once in 150 trials. I am tracing it before changing anything.
- **26 Dec, eligibility and capture timing.** A desktop Stop kept displaying the old PSK Reporter eligibility while the worker shut down. The regression now reproduces that state without network traffic. I found no automatic admission of new spots during Stop. Pending spots already admitted before Stop retain their original timestamp. I have kept the standalone audio-queue drain experiment unpublished because a delayed capture error on main could also delay cancellation of a queued transmission. The callback failure path in #180 and silent-device behavior need separate checks. The Dual Watch import fix passed its two disk tests and an independent sweep of 192 single mappings, 576 valid pairs and 768 malformed pairs without opening a serial or audio device.
- **26 Dec, local verification.** [#266](https://github.com/EdmundLimBoEn/tdigi/pull/266) records checkout-specific Cargo output directories and an optional optimized DSP test command. Four alternating runs with shared output always ran the first checkout’s test. The guide’s separate roots ran the correct tests, including under paths with spaces. Assertions stayed on. In the repeated DSP pair user CPU decreased from about 7.6 s to 1.8 s. The initial build took longer. The full local verification here still uses ordinary test settings.
- **26 Dec, CI-V timing.** In a local integration rehearsal, the scheduler paused a synchronous simulator beyond the 50 ms idle limit while its input queue was empty. Instrumented checks reproduced three failures in 800 runs. Giving the in-memory peer a clock that advances a fixed tick per idle check passed 800/800 and a deliberate 61 ms scheduling interruption. In the regular build, all nine 80 ms delayed input checks on pseudo-terminals still stopped before writing. The Main and Sub audio experiment also caught a stale first block and a late block after a dial or mode change. The proposed #83 update passed all 24 serial cases, 22 CLI cases and 19 focused Rust tests.
- **26 Dec, pending PTT.** I corrected the limitation in #180. On that branch the 50 ms receive poll alone cannot detect a silently stalled device. In a six-case simulator run, waiting past five seconds after the last audio callback still allowed CAT, RTS and DTR to assert. All three released correctly. I am testing a five-second callback deadline for the transmit permission. Zero samples arriving continuously must stay valid. The independent #57 limits the wait after entering the audio reader.
- **26 Dec, mirror progress.** [#118](https://github.com/EdmundLimBoEn/tdigi/pull/118) now reserves time for a feasible continuation when several WS source mirrors run slowly. Replaying the stalled 52,707,802-byte prefix on a local Unix socket finished in 812.59 s. The previous revision expired after 839.71 s. Six earlier traces, slowing and HTTP 416 fallbacks, 5,013 header checks on each of Python 3.12 and 3.14 and the full workspace matrix passed. The larger scheduling model finished 9,496 of 12,453 transfers, up from 9,469 with no regressions. No change to the verification requirements. Public servers can still remain unavailable.
- **26 Dec, free text and spot identity.** [#267](https://github.com/EdmundLimBoEn/tdigi/pull/267) stops short decoded phrases from turning into spurious reports. A real jt9 decode sent QSY2M to a private listener before the fix. Afterward it received only GB22GD and A61AA. Checked all 96 audio cases, including six shortened by the codec, plus 20,000 malformed strings. A short phrase spelled exactly like a valid exchange remains ambiguous because jt9 omits the wire type. No public reporting.
- **26 Dec, receiver reselection.** [#150](https://github.com/EdmundLimBoEn/tdigi/pull/150) now checks the whole saved selection together. An earlier fix could preserve the USB channel while replacing a custom port, baud, CI-V address and RTS/DTR choice with defaults. An open drawer could also submit the old device after a profile reload. Twelve regressions failed on the previous head. All 53 JavaScript tests, seven IPC scenarios, 120 mappings and 72 missing-device checks passed on `db5f7202`. WebKitGTK and the desktop controller agreed on Sub, USB B, channel 1, 9600 baud, A4 and RTS. A real switch to another saved device discards the earlier keying choice. No radio or PTT ON was involved.
- **26 Dec, message fidelity.** [#268](https://github.com/EdmundLimBoEn/tdigi/pull/268) checks standard messages before encoding. The packaged codec had dropped fields, changed the sign on a zero report or packed the input as free text in 980 cases. All 32,400 four-character grids were included. The opt-in packaged Python round trip exceeded 30 seconds at reduced priority under load. Its three tests passed at normal priority without any timeout change. No transmitter was used.
- **26 Dec, output checks in progress.** At very low accepted levels the bundled encoder produced all-zero PCM. The unmodified controller keyed simulated PTT in six such FT8 and FT4 trials and reported success. A separate helper that returned a named pipe blocked both modes after exiting. I am extending #101’s shared reader to the encoder and checking signal presence independently. Review also identified two KiwiSDR mode-restoration cases in #253 and a pending desktop input scan that can hold the main controls busy.
- **26 Dec, IC-705 verification.** [#52](https://github.com/EdmundLimBoEn/tdigi/pull/52) at `089c39a5` rejects conflicting readbacks and resumes interrupted serial input checks under the original deadline. Both pseudo-terminal suites passed, including 285 protocol cases and 84 extra announcement cases. Simulated input counts failed in all nine interrupted baseline trials and recovered in all nine corrected runs. The other 99 interrupted reads and writes also passed. Only simulated peers get a controlled idle clock. Nine production-path checks with a slow input count refused extra writes after expiry. The final workspace runs passed 418 debug and 426 full-feature release tests.
- **26 Dec, encoder and profile trials.** The final shared-file reader rejected two writerless encoder pipes in under half a second in the FT8 and FT4 process trials. All 20 file cases and the real bundled encoder round trip passed. A separate waveform probe checked all 65,536 PCM codes, 24,000 generated buffers, every subnormal and nonfinite f32 pattern, and both signs of zero. Positive levels that produced silence now stopped before simulated PTT in all six reproductions. Eight nonzero controls stayed sample-exact.
- **26 Dec, restoring hidden modes.** I reproduced two problems on #253. On 80 m restoring JS8 silently removed FT4 from a secondary receiver. On 40 m absent JS8 helpers allowed FT8 to start by itself. After the correction, 4,244 of 4,256 generated override calls succeeded and 12 reported an explicit conflict. All 3,480 checked surviving dials matched. Sixteen underlying presets lacked the requested focus before any override. The two bad 80 m combinations and both missing-helper scenarios opened no sockets. The existing profile stayed unchanged through all 17 loopback cases and the real decoder trials.
- **26 Dec, contacts outside DXCC.** [#269](https://github.com/EdmundLimBoEn/tdigi/pull/269) preserves a recorded zero entity code in the logbook without crediting either zero or the callsign’s usual country. Missing codes still permit lookup. Both status paths agreed after reloading a mixed log, and a conflicting rewrite left the file unchanged.
- **26 Dec, scope progress under load.** Group 05b passed the CW fixture after adding #205. Its debug run hit the separate ten-second wait in `file_capture_with_listen_off_finishes_reading_while_scope_is_held`. Running the same binary at nice levels 18, 18 and 2 took 12.46, 8.45 and 4.34 seconds, each with 2.73–2.76 seconds of user CPU time. Only the first timed out. Group 05c adds the existing #54 progress checks. Its all-target build passed, and a full test run is underway.
- **26 Dec, resumed after a server restart.** Verified the unchanged main commit and 218 open Astra PRs. Four interrupted runs had durable release results at the same source revisions. Restarted their debug checks and both other full runs. The latest #118 passed all ten hosted jobs. See [hosted checks](#hosted-checks) for failures on unrelated branches.
- **26 Dec, input stall.** A real ALSA configuration stall let the desktop Refresh command return a late list at 5.76 seconds. A local update to #144 returned the timeout at 5.007 seconds, refused 16 more scans and one Apply while the driver was busy, and listed both virtual inputs when it recovered.
- **26 Dec, receiver plans together.** In the combined scratch build, restoring FT8 on 40 m would displace FT4 from a narrow KiwiSDR capture. The trial now checks refusal there and a successful two-mode 80 m preview with the same reporting consent checks. Thirteen CLI integration cases and 14 loopback trials passed. An explicit request to restore FT4 that conflicted with active JS8 opened neither receiver. No public receivers or reporting services were used.
- **26 Dec, desktop IC-7760 imports.** [#270](https://github.com/EdmundLimBoEn/tdigi/pull/270) checks the single-receiver requirement before a desktop save or reload. Both disk-backed regressions failed on main. The corrected path kept the previous file and accepted a single receiver at the original revision. A separate trace checked 192 singles, 576 valid pairs and 768 malformed pairs without opening serial or sound devices. Dual Watch through the core API is unchanged.
- **26 Dec, Stop and PSK Reporter.** [#241](https://github.com/EdmundLimBoEn/tdigi/pull/241) at `8ed73a0b` now clears eligibility when the operator stops the current live session. It no longer waits for the decoder worker. The old build retained eligibility at that point. Offline tests covered two real FT4 decodes, an obsolete Stop and pending spots. No public reporter requests were made.
- **26 Dec, queued transmissions after an audio stall.** [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180) at `d4e8e3af` checks the five-second capture deadline at the last cancellation point before PTT. The old runs crossed the deadline during preparation and issued ON on CAT, RTS and DTR. All three now issued only OFF. Continuous zero-valued samples still allowed ON and OFF. Simulated audio and radio only. A native operation already in progress still has to return.
- **26 Dec, receiver discovery trials.** A Linux simulation of a missing macOS SoapySDR library caught seven attempts to enter native code. All nine cases passed after deferring argument creation, including selecting another receiver. The native macOS job remains necessary. Independently, a two-second enumeration followed by a stalled module query still blocked on main at 6.5 seconds. A local worker returned at 5.003 seconds total, cancelled in 51 ms in a separate run, and accepted a fresh scan after release. A permanently blocked module would occupy that worker until restart.
- **26 Dec, silent transmit audio.** [#271](https://github.com/EdmundLimBoEn/tdigi/pull/271) checks the samples before keying. A positive level as high as 0.00001525 rounded entirely to zero with the packaged encoder. Tested all 65,536 signed PCM codes, over 4.35 million conversions and the adjacent 0.00001526 setting with both modes. No physical hardware or RF. Nonzero PCM does not establish on-air audibility.
- **26 Dec, saved award lookup.** [#272](https://github.com/EdmundLimBoEn/tdigi/pull/272) reads an explicitly chosen desktop logbook and checks bundled DXCC assignments without opening a radio or contacting QRZ. Kept unusual calls including 2SZ and RAEM/P after real lookup trials. All 133 truncated prefixes failed, and 34,048 single-byte mutations completed without a panic. A 100,000-contact file used about 63 MiB of memory in the debug CLI.
- **26 Dec, desktop and CLI response times.** With the logbook busy, a second WebKit command waited over a second behind each of three award operations on main. The local asynchronous trial responded in 3–104 ms and preserved saved contacts and country data. Check that Close also lets accepted imports finish. On #191 the local exit fix cleared 16 filled-pipe cases and two closed readers. The real decoder passed both loopback consent controls with three slots each, three reports when enabled and none otherwise. An earlier low-priority debug run missed the 45-second fixture deadline after one decode. A separate low-priority run reached all three near that deadline. Measure optimized decoding under the same contention.
- **26 Dec, [#101](https://github.com/EdmundLimBoEn/tdigi/pull/101) at `e1df9b97`.** A helper could finish successfully and still leave the transmit path waiting indefinitely on its output. The shared file checks now cover both waveform formats. Each passed ten cases with a simulated sink, including exact PCM, symlinks and bad lengths. No transmitter was keyed.
- **27 Dec, [#83](https://github.com/EdmundLimBoEn/tdigi/pull/83) at `2c9a5f53`.** Count the recheck interval from the first request. A slow dial reply used to let a stale USB reading through for another second. Verified six delayed serial trials and 46 additional simulated serial cases. After a server restart I matched the finished release and debug checks to their clean commit, repeated packaging checks and all 29 JavaScript tests, and resumed the incomplete checks on the other branches.
- **27 Dec, [#273](https://github.com/EdmundLimBoEn/tdigi/pull/273).** Older ADIF logs can mark a received card as verified. The importer now recognizes `V` as well as `Y`. Checked all combinations of ten values across three confirmation sources against independent expectations and retained the original DXCC IDs. A change in one mode did not confirm a contact in another mode. Keep the QRZ status check from #195 when combining the imports.
- **27 Dec, [#144](https://github.com/EdmundLimBoEn/tdigi/pull/144) at `a8d3da81`.** The first timeout covered Apply. Refresh could still wait indefinitely in the same audio driver and keep Start disabled after closing the drawer. Both use one worker slot now. With a blocked ALSA configuration read, 16 refreshes and an Apply all refused to start a second worker. Recovery returned both virtual inputs and five cancellations stopped in 37–48 ms. A driver that never returns can still occupy the slot until restart.
- **27 Dec, [#253](https://github.com/EdmundLimBoEn/tdigi/pull/253) at `221c22a3`.** Restoring JS8Call could displace FT4 from a secondary 80 m receiver, or silently start with just FT8 on 40 m if the helper was missing. The CLI checks for both before opening a connection. Tried ten bands, three secondary focus choices, eight visibility combinations and 19 override combinations. None of the saved files changed.
- **27 Dec, [#274](https://github.com/EdmundLimBoEn/tdigi/pull/274).** Even dropping an empty SoapySDR argument list calls the library. On Linux, replaced four unavailable functions with distinct exit statuses. Seven paths hit them on main. All nine cases including the two controls stayed clear after the change. The macOS workflow checks the picker while the existing test has the dylib hidden, then restores it under the same trap. The native loader path remains unverified locally.
- **27 Dec, [#275](https://github.com/EdmundLimBoEn/tdigi/pull/275).** Apply and Reload kept the transmit configuration lock while looking for playback devices. A held ALSA configuration read delayed Stop by 1.892 s during Apply and 1.742 s during Reload. The revised commands release the lock once settings are committed. A single in-progress device query can outlive its one-second wait. The drawer keeps the configured device ID until a fresh scan succeeds.
- **27 Dec, combined checks.** Checked the six revisions in group `30` from #83, #101, #144, #253, #273 and #274. Both patch orders produced the same 358 files with the same 25 executable bits. The all-target Cargo check passed. Separately, the new SoapySDR test log initially changed #244's expected device activity. After limiting the extra trace to the stalled-driver fixture, all four CLI scan and probe checks passed. A second test showed that waiting for one receiver's first samples could consume a second receiver's scan budget. I am keeping this change unpublished until both receivers can run independently.
- **27 Dec, [#276](https://github.com/EdmundLimBoEn/tdigi/pull/276).** The GTK thread could wait on logbook work for more than a second. Manual imports and lookups now run off the event loop in admission order. Both Close and Exit wait for accepted saves. A first version lost a queued save when its requester disappeared. In 24 gated runs of the revised Linux app, both saved files survived. An indefinitely stalled filesystem can still delay shutdown.
- **27 Dec, CLI shutdown and desktop awards.** #191 at `05ab8b3d` revokes permission before writing final errors and counts. With stderr full, the old process stayed stuck through Ctrl-C. The new process exited in 316 ms on cancellation and 309 ms on a receiver error. A closed reader also terminated cleanly. All reporting was local. Set 05c with #205 and #54 passed 383 workspace tests and 315 / 67 / 391 release tests, including the loaded CW and Listen cases that failed in the two earlier combinations. All five strict Clippy runs passed.
- **27 Dec, hidden CI-V reports.** Updated #52 to `d468c7c9`. A radio update inside an incomplete echo could leave an old dial or USB mode in a new snapshot. Both regressions first failed, then all 340 nested reports and 369 identity and ordinary state cases passed on Linux pseudo-terminals. The 50 ms preflight stayed in place. Nine late probes sent nothing. Coverage remains simulated. Set `31` now checks #191, #275 and #276 in both orders. The code and file modes matched across 360 files with 25 executables. All 33 JavaScript tests and the all-target checker passed.
- **27 Dec, combined receiver checks.** A disposable build including the earlier #52 and the dual-input, local-award and output fixes passed 1,138 debug and 955 / 152 / 1,149 release tests, all five strict Clippy checks and 131 JavaScript tests. This is an integration trial with manual conflict resolution. The independent PR results are in the table. A later DX branch run hit the unchanged #54 gate and a #211 test run hit its scope timeout under load. Both need clean individual runs.
- **27 Dec, [#278](https://github.com/EdmundLimBoEn/tdigi/pull/278).** Accept printable ADIF custom names within the delimiter rules. Reject a damaged line break before it can move a QSL or QRZ ID into the wrong record. Checked 128 ASCII bytes with six payloads for each of two name styles, then tested all 52 alphabetic type codes. Unknown values stay opaque. Importers using lone LF or CR inside field values may need a fresh export.
- **27 Dec, overlap review.** Added [#277 USB audio](https://github.com/EdmundLimBoEn/tdigi/pull/277) to the comparisons. At `b74bcfd4`, 51 of the 224 code branches through #276 had textual conflicts with that proposed receiver. It changes the capture and decoder interfaces. On integration, check both IQ inputs for loss and keep the sideband with each dial and decode. A second review identified a valid 350–1,100 Hz CW window that an initial KiwiSDR filter check excluded. The focused regression failed before separating the signal window from the USB converter limits.
- **27 Dec, combined checks.** Group `32` combines the revised IC-705 branch and #278. Both patch orders gave the same 360 files and 25 executables. Formatting, 29 desktop JavaScript tests and the all-target Cargo check passed. For the known #54 failure under heavy load, the clock and direction branches both reached the existing `session.rs:2396` sender after the 30-second gate had expired. Their complete debug checks are running again on the same commits.
- **27 Dec, [#279](https://github.com/EdmundLimBoEn/tdigi/pull/279).** Leave the course blank at the same grid centre and its exact antipode. Corrected 97,632 mismatches in 310,176 pairs. The sweep included 23,833 genuine northbound paths and 19,914 nearby or distant pairs where rounded distance alone would have given the wrong answer. The CLI and simulated desktop displayed the same results. The complete debug run passed after the earlier worker timeout on this commit.
- **27 Dec, WAV prefix recovery.** Updated #254 to `d438c7d9`. A damaged frame at sample 90,000 previously lost 8,080 good samples from that read. All valid frames now reach the receiver, then it reports the error. Real jt9 recovered one message with 95,000 valid samples and none at 89,999. At 90,000 and 90,001 a damaged trailing frame can still leave the resampler holding a complete slot. Repeated the boundary checks with #80 in a disposable checkout and verified recovery without padding.
- **27 Dec, main advanced.** Main picked up the new sound-card and stereo IQ receiver at `5adbdc6b` after #279 opened. Checked all 226 independent branches with temporary Git objects against that exact commit. 51 had textual conflicts, including the new mono WAV command in #254. Some clean patches need new sideband fields on test fixtures. Later main revisions also picked up the IC-705, rigctld and stalled-worker work. I did not perform those merges. Recording the original bases separately avoids crediting those results to a combination that has yet to run.
- **27 Dec, 03:39 UTC, main at `46b0b977`.** Of the 226 code PRs through #279, other work had incorporated 95 into main. The remaining 131 were open. Checked each exact head against that base using `git merge-tree --write-tree` with temporary objects. 27 combined without textual conflicts, four (#132, #139, #152 and #226) conflicted only in documentation and 100 had code conflicts. Of those, 34 touched the CLI entry point. Clean application alone does not ensure compilation. Three fixtures on main now fail with E0063 because #32 and #214 did not initialize sideband fields introduced by #277. The ALSA launcher also became visible on non-Linux targets. I am checking a standalone test repair first.
- **27 Dec, receiver checks in progress.** Confirmed two distinct effects of changing the sound-card dial. A full tracker queue can lose a newer mode or a terminal error, and the feed can revert to an earlier dial at Stop. The desktop display candidate passed 54 scenarios. In the separate SoapySDR discovery trial a stream of gaps originally kept the CLI running after Ctrl-C. After bounding the wait for actual IQ, twelve cancellations finished in 34–164 ms and the no-sample timeout fired at 6.038 s. All three native fixture tests passed. These trials predate the main update and will be repeated on the new source.
- **27 Dec, 04:15 UTC.** Main reached `4942bdea` after #279 and a separate repair for missing sideband fields in three fixtures. Dropped my duplicate fixture repair and kept the Linux ALSA launcher work separate. Of the original 226 code proposals through #279, 96 are in main through other review activity and 130 remained open. A fresh comparison of exact heads found 26 without textual conflicts and 104 with conflicts, four confined to documentation. Those counts describe this base only.
- **Radio verification on the new base.** In the proposed update to #209, delayed connection and dial replies no longer caused late PTT in 48 private rigctld trials. All 48 sent ON on the base. A separate delay starting the watchdog produced 12 late requests on main and none after the fix. The current head is still under local verification. No real radio was used.
- **Sound-card capture.** Reproduced a CAT transition inside one read. With the real `jt9` and a simulated source, the original path accepted an FT4 message and drew 44 rows on the old dial for that read. Rechecking the dial before processing suppressed those rows and kept the next message and all 43 rows at 7.0475 MHz. I am checking shorter periods and the previous complete slot before publishing.
- **27 Dec, 04:44 UTC, radio checks on `4942bdea`.** On #220, 702 private rigctld trials went from 700 key requests to the expected 17. In Hamlib dummy mode the updated guard blocked all four active nonzero XIT shifts and allowed six controls. On #142, four delayed OFF replies changed the result of unrelated mode commands on main. The proposed refresh isolated the replies in 96 trials, 56 split arrivals, four failed idle probes and 24 timeout cases. Both updates are undergoing full verification.
- **IC-7760 guard, #222.** A comparison caught a reused baseline Cargo artifact. Discarded it, separated target directories and verified the manifest and fresh compiler result before repeating the tests. The first update passed all 264 key and release cases, yet delayed replies to a malformed guard check allowed nine unsafe retries in a separate 36-case trial. Stopped verification of that version. The new branch requires a reconnect after malformed replies. All 36 trials now reject the retry and produce no PCM or ON. All 264 serial cases and 66 focused tests still pass. These trials used a pseudoterminal with simulated control lines and no physical PTT.
- **Audio spanning a dial change.** Twelve shorter trials showed that discarding the uncertain period alone can lose the last completed FT4 slot. The candidate drains the earlier filter first. With real `jt9`, 90,000 samples retained the old message and 89,999 did not. All twelve trials passed. Fixed a separate overflow in the same period accounting and restarted checks on the corrected source.
- **27 Dec, 05:04 UTC.** Opened [#280](https://github.com/EdmundLimBoEn/tdigi/pull/280) on `4942bdea`. Linux had already been exercising every child. Two ALSA tests were selected on Windows without the matching subprocess tests. Grouping all six together keeps future test additions under the same target condition. The Windows comparison checked compilation attributes only.
- **27 Dec, 05:05 UTC.** Opened [#281](https://github.com/EdmundLimBoEn/tdigi/pull/281). A 14.074 MHz saved dial had hidden the 7.074 MHz messages after Stop. The feed now retains the session dial while the editable plan remains unchanged. No radio settings were changed. Also reproduced rejection of a valid +22 kHz stereo IQ offset on LSB through both CLI flags and YAML. The audio fixture uses fewer bytes per read to avoid overfilling the simulated device queue.
- **27 Dec, 05:23 UTC.** Opened [#282](https://github.com/EdmundLimBoEn/tdigi/pull/282). The latest CAT change survives a busy receiver. A separate fix for changes during a blocking audio read is under test. On stereo IQ, a +22 kHz slice now receives the correct RTTY and FT4 messages at 48 kS/s on LSB in the trial. A real decoder also exposed a replay sign error of 3 kHz on a 1,500 Hz tone. After correcting it, all eight live and replay messages had the expected RF and all 10,240 two-slice plans agreed with an independent calculation.
- **27 Dec, scheduled PTT**. Refreshed #209 at `e4fc614a` against `4942bdea`. Across 132 simulated trials per version, all 48 late rigctld key requests and all 12 starts delayed by watchdog setup disappeared. Timely audio and shutdown after a late acknowledgement still worked. A device action already underway can finish late. Separately, I reproduced the macOS packaging failure with a private HTTP server. The resumed mirror had sent 41.5% or 69% of its archive before the client discarded it. I am checking whether it can finish within the existing overall limit.
- **27 Dec, XIT**. Updated #220 at `a69e613c` on `4942bdea`. The dummy radio kept its displayed dial while transmitting 1,500 Hz higher. Require proof of zero or disabled transmit offset before guarded PTT. All 683 refusals held and the 19 controls exercised timely ON or failure cleanup. Real radio state can still change after readback. The separate downloader fix resumed both partial archives in 247 and 161 virtual seconds or less. Three adverse responses left no cache entry.
- **27 Dec, 06:30 UTC, IC-7760.** Refreshed #222 at `ad35156c` against `4942bdea`. The first update still allowed ON and 120 audio samples in nine bad-reply retries. Now a malformed Main or ΔTX answer requires reconnection. All 36 delayed replies produced only OFF edges and no PCM. The independent 264-case serial check, 66 focused tests, the Linux matrix and 85 JS tests passed. A real radio can change after the last check.
- **27 Dec, scheduler and Stop checks.** The release suite for the source archive fix hit the queued serial frequency test. Reproduced on serial and TCP by delaying the real queue checks. A test-only clock change passed 128 pinned checks and both tests still failed when a local mutation hid old replies. Repeating the unchanged archive suite. Also found that Stop could leave rigctld polling during stalled sound-card shutdown. On loopback, the #177 candidate rejected the wrong primary mode and #180 cancelled old transmit permission through an outage while preserving it across a secondary loss. Both still need full checks.
- **Earlier combined check on `7a47238`.** #55 `fc157467`, #131 `04ce0a84`, #147 `dcfe7be7` and #153 `c1c13cd8` together passed 384 debug tests, 316 release core and CLI tests, 56 release desktop tests, 392 with Soapy and 37 JS tests plus strict Clippy. Main has since moved. Treat this as a historical compatibility check.
- **27 Dec, 07:47 UTC, restart.** Rechecked `origin/main` at `4942bdea` and the five new independent PRs #283–287. Preserved completed release checks for #137 and #146 by matching the commit, test commands and build settings. Restarted both debug sequences and six full checks. Removed only obsolete build caches from this run. The host had 44 GB free after restarting.
- **27 Dec, sound-card Stop.** Tested startup queries against a private rigctld peer. All eight interrupted cases failed on main. All eight now exit normally in 2–67 ms. A second test blocked sound-card teardown while the radio remained available. The first fix still sent 22 more CAT requests across four trials. After moving shutdown earlier there were none. Kept this change independent of #286, which introduces a separate control adapter.
- **27 Dec, 08:01 UTC, transmit playback.** Refreshed #146 at `a9b7473a` against `4942bdea`. If Stop wins before the first frame and the worker closes the device, no nonexistent waveform needs draining. A zero-valued frame still counts once taken. All 30,000 callback races, 624 debug tests, three release suites, 85 Node tests and strict Clippy passed. No physical sound card or transmitter was used.
- **27 Dec, 08:02 UTC, CI-V reply ownership.** Updated #137 at `b104bd87` on `4942bdea`. Kept payload validation inside the active transaction on the shared Icom bus. A matching prefix followed by malformed data now requires resynchronization. The 138 stale replies reproduced on main and all were blocked on this revision. All 630 debug tests, release checks, 85 JS tests and strict Clippy passed. A well-formed stale reply arriving first is still indistinguishable from a current one.

- **28 Dec, new radio backends.** On `e0bbd5cc`, 138 malformed IC-7760 replies still allowed another request. Four delayed OFF replies changed the result of an unrelated mode change. The CLI also addressed its own CI-V controller ID on a simulated serial link. In the rigctld check, 683 of 702 scenarios issued a key command without confirming the transmit offset. All peers were local simulations.
- **28 Dec, capture.** Eight interrupted rigctld startup trials exited with an error. A blocked ALSA shutdown allowed 22 further queries in four runs. A CAT transition during a read caused five failures in twelve FT4 slot-boundary trials with real `jt9`. The CLI rejected a valid +22 kHz LSB slice before polling the radio, with either flags or a YAML plan.

- **28 Dec, CI-V timing.** [#291](https://github.com/EdmundLimBoEn/tdigi/pull/291) uses a controlled idle clock while reading from a real serial pseudo-terminal and TCP socket. Delaying return from the empty and nonempty queue probes by 85 ms reproduced four failures on main. All four passed with the fixture change, followed by 30 ordinary runs of both tests. Production deadlines are unchanged.
- **28 Dec, TCI stop.** On main, interrupting the CLI during reception produced an error exit in 12 of 12 trials. The loopback peer saw the correct stop command. The checks covered idle reception, a stream that had delivered data and a half-duplex pause in both IQ and audio modes. Disconnects and malformed frames were separate failure controls.

- **28 Dec, USB capture loss.** [#180](https://github.com/EdmundLimBoEn/tdigi/pull/180) at `ce5b4d1d5e35ef3900c3fa832cd235e7d46b660f` passed 75 virtual ALSA trials while a consumer was blocked. All 54 faults affecting selected samples revoked the queued request. All 21 healthy and unused-channel controls retained it. The trials covered left, right, mixed, IQ and swapped IQ capture. All 696 workspace tests selected on Linux passed.
- **28 Dec, receiver stops.** #292 at `18be6503aa28455ca6effb8c778a92aadc6890c8` passed four blocked audio shutdown trials and eight rigctld startup interruptions. With flrig on main, nine interrupted XML-RPC requests returned an error. At `44e4f93cfe33f447af093fd8a2eee885c10049c6`, 45 flrig and eight rigctld stops exited cleanly. Six controls per backend preserved timeout and bad reply errors. The Hamlib dummy rig also passed. #293 passed 60 operator stops and 40 error controls. The [current table](#current-checks) identifies the exact tested revisions.

- **28 Dec, retune boundaries.** With #294, the last completed 7.5-second FT4 slot survived a CAT change while the next read was blocked. The 12 replay cases put the change just before, on and after the 90,000-sample boundary. They used 120, 1,024 and 2,048-sample reads. Main reported an incorrect set of decodes five times. The scripted source used real `jt9`. The monitor regression also checks the capture count, discarded samples and RF epoch.
- **28 Dec, stereo IQ.** Main rejected a +22 kHz LSB slice at 48 ksps before consulting the receiver. #295 recovered the expected signal at 14,078,500 Hz on a 14,080,000 Hz dial and at 7,046,000 Hz on a 7,047,500 Hz dial. Both decodes retained a positive 1,500 Hz audio offset. The RF calculation subtracts it on LSB. Fixed USB, a plan requiring two opposing sidebands and an out-of-band offset stayed invalid.
- **28 Dec, guarded starts.** #209 tested the start deadline with both a simulated controller and loopback rigctld. #220 tested 702 simulated XIT replies and associated release behavior. Main sent 700 key requests to the fake peer, including 683 where effective zero offset was unconfirmed. The candidate allowed only the 17 valid requests. These tests exercise independent branches and never key a physical transmitter.

- **28 Dec, desktop controls.** #150 and #153 exercised the order of status, Arm, Stop and Send replies. #154 keeps the release warning and disables the new TCI and OpenHPSDR Send controls while Stop remains unconfirmed. #177 checked mode, dial and capture state, including a sideband change on the same dial. #264 tested all six PTT choices that take no additional parameters in YAML and desktop JSON.
- **28 Dec, receiver startup.** #147 passed the delayed-open and interrupted-setup tests on the radio backend base. The IC-7760 cases include serial reservations and retry after cancellation. The [verification table](#current-checks) links each result to the commit that ran.

- **28 Dec, CI-V and IC-7760.** #141 accepted 62,750 valid address pairs and rejected 2,786 invalid ones. A separate CLI trial on a serial pseudo-terminal verified that the radio client did not query the local controller ID. #83 rechecked mode on the selected receivers, including after delayed reads, and tested Stop and malformed replies.
- **28 Dec, playback and profile data.** #275 tested a blocked device scan, joined overlapping requests, then returned a fresh selection after recovery. #190 kept field and position hints without printing nearby profile data. #200 tested four country-data import and restart paths, including a rejected update with a previously usable file.
- **28 Dec, first packet time.** The receiver can learn its sample origin after setup. On main, starting a decoder clock 750 ms before the first packet yielded one complete slot instead of three from 15.25 seconds of aligned FT8 and FT4 input. In separate FT4 runs with real `jt9`, two controls decoded correctly and all four delayed runs lost the second message. [#296](https://github.com/EdmundLimBoEn/tdigi/pull/296) at `0d4a3e9135eaffae298cc24ea929bdf8a996653c` passed the slot tests, the TCI and SmartSDR loopback tests and all six decoder cases. The TCI source now dates the first valid packet after setup or a restart. The delays ranged from 350 ms to one second and blocks from 120 to 4,093 samples.

- **28 Dec, CLI and desktop.** #64 and #202 exercised virtual ALSA input and output IDs. #99 checked offline plan previews, including the dynamic dial for TCI and native CI-V. #281 now recognizes a TCI session even when the desktop identifies the source as a generic driver. #119 tested 18 WAV export cases, including a recording shorter than the filter tail. #101 checked startup with a FIFO and no writer. The [table](#current-checks) links the exact tested heads.
- **28 Dec, WS recovery.** [#297](https://github.com/EdmundLimBoEn/tdigi/pull/297) restored both interrupted downloads after a simulated mirror outage. On main the delayed retry discarded prefixes of 41.5% and 69%. Three invalid responses stayed out of the cache. Its five Python tests and five real curl trials passed. The combined tree `1b0b9a5dc66276324e861e06082e2acaea341d94` with #290 at `6f7f17eee0d40b1da8c3b9699643b8224673cfee` passed six Python tests and the same curl trials.
- **28 Dec, SmartSDR startup.** Cancelling the receiver during a mode change on main still let it retune, reassign DAX and request a new stream. A stalled reply took the full three seconds. On Linux, Ctrl+C during any of four setup cases instead returned an interrupted system call. [#299](https://github.com/EdmundLimBoEn/tdigi/pull/299) at `2498704e8b1fd128d701509e43ebce6e16975676` passed 50 repetitions of both driver regressions, 40 CLI interruptions during setup, 20 stops after setup and 20 command rejection controls. The simulated radio saw removal of allocated streams and no further tuning after Stop.
- **28 Dec, SmartSDR status.** With a control update arriving during a blocked UDP read, main returned a block for all 21 changes affecting the selected receiver. [#300](https://github.com/EdmundLimBoEn/tdigi/pull/300) at `7ba585151ff2297e093faccdc67757ecfdcb1fc0` stopped on all 70 changes to the selected tuning or routing and delivered all 60 controls, including changes to a different receiver. The loopback fixture covered both DAX audio and IQ. Four seconds of audio at 48 kHz delivered 192,000 samples and four seconds of IQ at 192 ksps delivered 768,000 samples with no gaps.

- **28 Dec, terminal shutdown.** #160 at `04158d5002bdab4c938c410732144375d9222624` handled a closed output pipe, a stopped reader and a real write error from `/dev/full`. With both pipes held full, one Ctrl+C stopped the process before either pipe drained. #191 at `7a3648b3b2fb6fa56711f6e2fbfaab290294df85` returned the failure status when a loopback receiver rejected the connection with stderr full. The tests sent no public reports.
- **28 Dec, TCI CAT.** Main changed the dial while the simulated transceiver was keyed. A separate case changed the dial before rejecting a mistyped mode. [#301](https://github.com/EdmundLimBoEn/tdigi/pull/301) at `74de524fb5bbcf5e46e692044c9dfc1e3e01a9ca` passed 100 trials including a transition to transmit between writes, missing or malformed replies, healthy changes and active read-only queries. With [#304](https://github.com/EdmundLimBoEn/tdigi/pull/304) at `f2ea97814af7906f608d0807b2cc057c075924bb` a request combining a frequency change with an invalid mode made no connection. The 50 mode trials also accepted mixed case.
- **28 Dec, helper cancellation.** The refresh of #70 initially failed when two CLI tests both registered the process-wide interrupt handler. Exercising the receive path with an independent cancellation token for each test fixed that collision at `b86e4aeafbf23e7d2ada4e4e82cdc1e87c521eb0`. Eighteen real CLI interruptions during helper probes and startup left no helper or temporary recording behind.

- **28 Dec, CLI plans.** #81 rejected band presets that the direct TCI, OpenHPSDR and SmartSDR paths would ignore. #179 verified the negotiated KiwiSDR passband with manual edits and separately tuned receivers. #167 and #253 exercised hidden modes and one-run overrides. #187 verified the empty bearing at identical coordinates. #227 applied the temporary replay offset only to the first enabled slice.
- **28 Dec, capture gaps.** The first refresh of #80 at `0c0eef1e5aef49a3f6f8a2a37dbd0665ae55294d` failed to compile because the receiver still matched the old continuous decoder variant. At `c9d8715f803534418b6e4f022c7c6af70bd50ae0` it accepts the timestamp. Six targeted tests passed, including keeping a completed slot before a read error and preserving captured RTTY stop bits.
- **28 Dec, award lookups.** #164 passed six checks of Olivia import, logged submodes, confirmation and validity. #272 passed the eight CLI unit tests and nine offline lookup tests against the shared mode parser.
- **28 Dec, idle band selection.** [#310](https://github.com/EdmundLimBoEn/tdigi/pull/310) at `75b0d9dcae4783c3c20be1de453412bc1cbdc7df` keeps the driver’s rate. The regression test alone failed on main at `6047c5e9de41931559cb157c93ad0f1f20531b6e`. The broader fixtures `1e84ed04f22509cdcf8a1c8f8059d2ded7ec0cc6` and `1435a62f557e09d1c57f96cf09598e7226a44abf` compared 100 selections with the core planner at 96 and 192 ksample/s. Main rejected 60 valid network-radio plans and saved 2,048,000 samples/s for all 20 stereo USB plans. With the fix all 75 plans that fit reloaded at the requested rate. All 25 too-wide plans left the previous file and revision intact.
- **28 Dec, Qt datagrams.** #238 reproduced 4,642 Qt 6.4.2 records using the two QDataStream versions. The compiled Rust library decoded 3,714 supported records and rejected 928 unsupported modes and 241,408 truncated prefixes.
- **28 Dec, replay diagnostics.** #239 passed five repetitions of four JS8 failure and retry tests, plus both CLI diagnostics. #246 passed both decoder depth cases twice. The override reached the decoder without changing the profile and invalid depths failed before opening either source.
- **28 Dec, USB reverse modes.** Main accepted `CWR` and `RTTYR`, but `CW-R` and `RTTY-R` stopped eight startup attempts and eight live sessions. [#308](https://github.com/EdmundLimBoEn/tdigi/pull/308) at `a243abb551ed8a9c7e78b762150fa83f6c621ae6` passed both spellings with rigctld and flrig on loopback. The live checks used rigctld.
- **28 Dec, OpenHPSDR retuning.** #305 at `ebd7132431f8add23498b47872ae5a19b8e3ce72` passed 120 local UDP trials. With a pending block and 0, 1, 5, 20, 39 or 45 old packets, both protocols kept the full 100 ms settling interval and counted pending, queued and settling samples separately. Main passed the six empty-queue controls but failed all 30 nonempty cases. These are host-side tests. The receiver still reports a requested frequency.
- **28 Dec, native USB CAT.** Ctrl+C on main returned timeout errors during 26 silent or partial reads. Delayed replies elicited 11 unnecessary requests. #306 at `0fe3d42ad0099d8a02c7455b37b0696d140959f2` passed 195 stops and 31 controls with KX3, FT-710, TS-890S, IC-7300 and IC-705 peers on Linux pseudo-terminals. The startup token expires before the connection becomes available for PTT.
- **28 Dec, installed decoders.** #235 checked the installed `jt9` help via PATH and an explicit path. #236 checked `js8` against the Normal reference frame and the version of `tdigi-js8-text` via PATH and environment overrides. All four invocations left their temporary directories empty.
- **28 Dec, desktop profiles.** The command in #204 printed 29 working frequencies for each version-1 OpenHPSDR and TCI example. It rejected the six unversioned receiver examples and left all eight unchanged.
- **28 Dec, audio integration.** The ten-change [combined receiver build](#when-combining-changes) stopped without further CAT queries during all four blocked audio shutdowns. At the 90,000-sample boundary the expected number of completed FT4 decodes changed from one to two. Both +22 kHz LSB test signals retained their correct absolute frequencies.

- **28 Dec, desktop radio audio.** Main offered a 4 kHz JS8 slice above a 14.074 MHz dial in TCI audio mode. The offset control stayed editable even though core validation rejected nonzero offsets. On [#302](https://github.com/EdmundLimBoEn/tdigi/pull/302) at `b9ac3f09af078a93b5b5bcbe124d1711d355ee1b`, TCI and SmartSDR audio keep the dial fixed and IQ still permits the same slice. All 37 picker tests and 15 focused UI checks passed.
- **28 Dec, CLI output.** #168 checked CW confidence and independent slices. #163 decoded a combined FT4 and FT8 replay. #256 checked JSONL lines, local frequency precision and source labels. #242 preserved replay output with receiver status enabled. #252 verified waterfall order, truncated input and file cleanup on cancellation. See the [tested revisions](#current-checks).
- **28 Dec, Listen filters on a moving dial.** On main with only the
  regression test added (local `b17490c506ce3adbce06f62ccaccb2dcef652e4e`),
  moving to 7.050 MHz replaced CW at ±125 Hz with USB at 300–2,700 Hz.
  On [#318](https://github.com/EdmundLimBoEn/tdigi/pull/318) at `945805ed4e9256f652ec8cf238d8ea2033ecbdeb`,
  the 780 Hz beat matched the no-retune recording. A 400–1,300 Hz USB
  filter still passed 900 Hz. For a 2,200 Hz tone, RMS over the final
  half second fell from 0.10606 to 0.00043. An actual USB-to-LSB change
  at a fixed dial still selected LSB. The [combined checks](#when-combining-changes)
  repeated the trials with the earlier desktop changes.
- **28 Dec, Listen and Scope on audio sources.** On main, a 12 kHz TCI
  audio stream accepted both requests even though there was no spectrum.
  Listen stayed in tuning through three frequency changes. On
  [#319](https://github.com/EdmundLimBoEn/tdigi/pull/319) at `21a0aa02e71c9e6662e4d9bc5f5835692b6dbe95`, the
  receiver tracked all four dials, delivered 22,080 samples and rejected
  both unsupported commands. The same controller still played CW and
  zoomed to 6 kHz on TCI IQ. Virtual USB mono and IQ kept their controls.
- **28 Dec, SmartSDR loss.** A missing packet cost one extra valid block
  in all 34 loss cases on main. On
  [#320](https://github.com/EdmundLimBoEn/tdigi/pull/320) at `3e9642588a7f1ab63c2901c7821906b33c435bbc`, the
  receiver reports the discontinuity, then returns the intact payload
  at sample zero of the new epoch. A repeated counter remains ambiguous
  and is discarded. The tests covered DAX audio and IQ, all 16 initial
  counters, variable packet sizes, another loss, cancellation and cleanup.
- **28 Dec, line breaks in decoded text.** On main, the decoders delivered
  four lines with CR, LF and CRCRLF but the desktop joined them. On
  [#321](https://github.com/EdmundLimBoEn/tdigi/pull/321) at `595ecd2965560979760656ab2c1954fc747458d4`,
  the feed handled line endings inside a single Olivia fragment and
  across separate RTTY and PSK31 characters. All 190 incremental display
  checks passed on both filters combined, up from 62 on main. The
  original records stayed intact.
- **28 Dec, desktop cleanup.** I created a file during removal of the
  runtime directory. Main failed all 30 trials. On
  [#322](https://github.com/EdmundLimBoEn/tdigi/pull/322) at `8eec03b499958dc2070297740321312c1fb242df`,
  all 100 races and 80 exit-status and mount checks passed. The idle
  and FT8 part of the Linux smoke test decoded both expected rows and
  reported 96 spectrum rows, leaving no temporary directory. The host
  denied the user namespace needed to hide the installed decoder, so I
  did not repeat the Arch AppImage mutation locally.
- **28 Dec, SmartSDR test timing.** A local build of main with a 45 ms
  pause after the first UDP packet at
  `356dab31a0297eb0fc662af6b0b681c644b4ffcc` reproduced the #108 write
  failure eight times. All eight controls passed. This establishes a
  possible cause. The Mac runner’s scheduling history is unknown.
  On [#323](https://github.com/EdmundLimBoEn/tdigi/pull/323) at `e742ec25df0e045e51724738037cae729ce77cc2`, only
  the test supplies a simulated clock for pacing. A separate case rejects audio
  26 ms late. In a local comparison build at
  `1359ac97449313d47c8588d95ea990c177a5e594`, the packet test passed all
  20 paused and 20 ordinary runs. The production clock rejected all 12
  late writes and accepted all 12 ordinary writes. The PR contains
  neither the pause hook nor the extra comparison test.

## Next

I stopped this stretch after five independent fixes and a combined
desktop run. The outstanding download errors already have packaging
PRs. Testing with physical receivers would add more evidence than
further variations of these simulations.

Keep the [current revisions](#current-checks) separate for review.
Rebuild and run the focused tests for the chosen set together, especially
when more than one change touches session timing or the CLI. The
[combination notes](#when-combining-changes) identify the cases already
tested. Keep the Windows and Mac jobs separate from the Linux results.
Check real device selection, USB input levels, CAT readback and Stop
on hardware before relying on the simulated radio results.
