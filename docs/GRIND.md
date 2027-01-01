# Experimental Grind and FT auto-reply

Grind starts off. Open **Grind · Experimental** in the desktop band bar. The initial selection is **Simulator · No radio**. Check **Enable experimental Grind for this session** before starting. Changing the station, reopening the panel or starting a run clears the checkbox. A patched TDIGI jt9 with `--tdigi-tx-wave` support is required. Desktop searches the bundled decoder directory and PATH.

## Try a session offline

```sh
tdigi grind --simulate --jt9 /path/to/jt9 --max-qsos 8 --adif sim.adi
tdigi grind --simulate --auto-reply --ft4 --max-qsos 3
tdigi grind --simulate --idle-cq --cq-period odd --seconds 120
```

Ctrl-C or **STOP** cancels the run. The default cap is five QSOs or 900 seconds, whichever comes first. Only simulation accepts zero to remove either cap. The CLI prints JSON lines with UTC slot times in milliseconds, messages, counters and completed contacts. The optional ADIF file must be new. The desktop keeps a short activity feed. Simulated contacts carry the SIM comment and never enter the real logbook.

The simulator uses 20 m FT8 and 40 m FT4 by default. Each enabled slice gets two periods of station traffic. K1ABC, JA2XYZ and VK3ABC answer using the FT demo protocol. W9XYZ cannot hear us. N6ABC, JH1DX, ZL2ABC and DU1DX are the FT4 stations. New simulated calls arrive as the field clears. Slot time advances faster than wall time. The rate uses simulated time, while the time cap uses wall time. Each transmission goes through the FT encoder, transmit controller and loopback radio. The remote stations react to the decoded audio captured after successful release. No radio, microphone, speaker, spot upload, UDP announcement or QRZ outbox is used by the simulator.

## Supervised operation

```sh
tdigi grind --supervised --ft8 --seconds 900 --max-qsos 3
```

The CLI opens the local desktop panel with these options. The desktop executable must be beside the CLI. Opening the panel grants no transmit permission. Set up normal desktop receive and transmit first. Close the panel to change station settings. Use only where permitted by the licence and band plan.

* Supervised operation accepts 1–50 contacts and 1–3600 seconds. It needs the running primary receiver and current RF capture. Only enabled, capturing FT slices on the verified transmit dial qualify. There is no automatic retuning. The station uses its configured transmit audio offset.
* Inspect the proposed message, frequency and period. Choose **Arm and send once** and confirm the licence for each transmission. The local single-use Arm, stop shortcut, receiver, band, watchdog and release checks still apply. A missing check, receiver loss, clock jump, fault or unconfirmed release ends the session. Check the normal TX indicator for release warnings.
* Confirm presence every three minutes. The panel prompts 45 seconds before expiry. STOP, Escape, window close, the session deadline and missed presence checks interrupt transmission. A separate monotonic timer also stops a send that overruns its planned slot. The conservative duty allowance is 30 seconds per rolling minute within the desktop process. Each accepted FT8 send reserves 15 seconds and each FT4 send reserves eight. Even interrupted reservations remain charged until one minute after their deadline.
* Live completions use the normal desktop logging path, including any WSJT-X UDP and QRZ output you have enabled. At session start, Grind checks both award history and the local QSO log when present, including imported contacts. A log read error blocks startup. The local award history also receives the validated ADIF contact for future duplicate checks. Simulation never calls either path.

## Sequence and retry rules

Grind prefers callers addressing us, then unworked CQs. Auto-reply only answers directed calls. Among eligible stations, new DXCC entities come first, then new four-character grid squares, then stronger signals. Busy stations and calls already worked on the band and mode are skipped. Replies always use the opposite period to the caller. Only our own idle CQ allows manual even or odd. The automatic choice is the quieter period on its slice.

An attempt starts on the first confirmed addressed send. Both reports must be exchanged. When answering a CQ, send 73 after a directed RRR or RR73. When answering a caller, finish on successful transmission of RR73 after their R-report. Repeated R-reports after that point cannot add another log entry. A bare 73 is insufficient.

Only a successful addressed TX and its following RX opportunity count toward giving up. Three consecutive non-advancing replies or six slots without progress end the attempt by default. Three such pairs take 90 seconds on contiguous FT8 periods. Progress resets both counters. Silent reply windows count toward the slot limit. Queued or refused sends, missed turns, our own idle CQ and traffic from waiting callers cost nothing. A partner calling someone else ends the attempt immediately. The cooldown is per call, band and mode for ten minutes within the session. The supervised panel can clear the last cooldown manually. Use `--repeats`, `--slots` and `--cooldown-minutes` to adjust these limits.

## Offline verification

Run `python3 scripts/smoke-grind.py /path/to/tdigi /path/to/jt9` with the patched decoder. This exercises both FT modes, both reply periods, a deaf station, auto-reply, idle CQ, unique logs, caps and Ctrl-C.
