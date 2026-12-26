use super::*;
use crate::{Cli, Command, M1};
use clap::Parser;
use std::fs;
use tdigi_core::{
    config::Config,
    settings::Settings,
    source::{IqBlock, ReadOutcome, SourceInfo},
};
use time::OffsetDateTime;

const KIWI: &str =
    "type: web_sdr, url: 'ws://127.0.0.1:8073', rate: 12000, freq_hz: 14074000, opted_in: true";

fn profile(source: &str, call: &str, grid: &str) -> Result<(Config, Receiver)> {
    let file = tempfile::NamedTempFile::new()?;
    let yaml = format!(
        "version: 1
swl: true
station: {{call: n1dq, grid: fn42HN, antenna: PRIVATE}}
reporting: {{psk_reporter: {{enabled: true, confirmed_call: OTHER, confirmed_grid: ZZ11}}}}
decode: {{hidden_modes: [RTTY]}}
source: {{{source}}}
receive_plan:
  kind: explicit
  slices:
    - {{name: primary, mode: FT8, offset_hz: 0, decoder: jt9}}
    - {{name: morse, mode: CW, offset_hz: 0, decoder: cw}}
"
    );
    fs::write(file.path(), &yaml)?;
    let result = Settings::load_for_spotting(file.path(), call, grid);
    assert_eq!(fs::read_to_string(file.path())?, yaml);
    result
}

#[test]
fn consent_is_live_only_and_requires_both_values_once() {
    let parse = |args: &str| {
        Cli::try_parse_from(
            ["tdigi", "m1"]
                .into_iter()
                .chain(args.split_ascii_whitespace()),
        )
    };
    for args in [
        "replay --config p --psk-reporter N1DQ FN42",
        "live --psk-reporter N1DQ FN42",
        "live --config p --psk-reporter",
        "live --config p --psk-reporter N1DQ --own-grid FN42",
        "live --config p --psk-reporter N1DQ FN42 --psk-reporter N1DQ FN42",
    ] {
        assert!(parse(args).is_err(), "{args}");
    }
    let live = |args: &str| {
        let Command::M1 {
            command: M1::Live(live),
        } = parse(args).unwrap().command
        else {
            unreachable!()
        };
        live.psk_reporter
    };
    assert_eq!(live("live --config p --dx-info --own-grid FN42"), None);
    assert_eq!(
        live("live --config p --psk-reporter N1DQ FN42").unwrap(),
        ["N1DQ", "FN42"]
    );
}

#[test]
fn only_the_explicit_normalized_receiving_site_is_confirmed() {
    let (config, receiver) = profile(KIWI, " N1dQ ", "fn42hn").unwrap();
    assert_eq!(receiver.call, "N1DQ");
    assert_eq!(receiver.grid, "FN42hn");
    assert!(receiver.antenna.is_empty());
    assert!(Reporting::new(Reporter::offline(), receiver, &config.slices[1..]).is_err());
    for (call, grid) in [
        ("W1AW", "FN42hn"),
        ("N1DQ", "FN42"),
        ("N1DQ\n", "FN42hn"),
        ("N1DQ", ""),
    ] {
        let error = profile(KIWI, call, grid).unwrap_err().to_string();
        for private in ["N1DQ", "W1AW", "FN42", "PRIVATE", "OTHER"] {
            assert!(!error.contains(private));
        }
    }
}

#[test]
fn rejects_unverified_recorded_and_multiple_receivers_before_open() {
    let multi = format!(
        "{KIWI}, extra_slices: [{{url: 'ws://127.0.0.2:8073', center_hz: 7074000, slices: [{{name: second, mode: RTTY, offset_hz: 0, decoder: rtty}}]}}]"
    );
    for source in [
        "type: rtl_tcp, endpoint: '127.0.0.1:1234', rate: 240000, freq_hz: 14074000, receiver_profile: tuner",
        "type: driver, driver: loopback, settings: {}, rate: 12000, freq_hz: 14074000",
        "type: file, path: iq, format: cf32le, rate: 12000, freq_hz: 14074000, start_utc: '2026-12-04T12:00:00Z'",
        "type: ic7760, port: test, virtual_port: a, baud: 19200, address: 178, ptt_method: cat, audio_device: test, audio_channel: 0, receiver: main, rate: 48000, freq_hz: 14074000",
        "type: ic7760, port: test, virtual_port: a, baud: 19200, address: 178, ptt_method: cat, audio_device: test, audio_channel: 0, receiver: main, rate: 48000, freq_hz: 14074000, secondary: {receiver: sub, audio_channel: 1, freq_hz: 7074000}",
        &multi,
    ] {
        let error = profile(source, "N1DQ", "FN42hn").unwrap_err();
        assert!(error.to_string().contains("requires one"), "{error}");
    }
}

struct Input<F> {
    live: bool,
    provenance: CentreProvenance,
    read: F,
}

impl<F: FnMut() -> Result<ReadOutcome> + Send> IqSource for Input<F> {
    fn info(&self) -> SourceInfo {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        SourceInfo {
            rate_hz: 12_000,
            rf_center_hz: 14_074_000,
            start_utc: OffsetDateTime::from_unix_timestamp(now - now % 15 - 45).unwrap(),
        }
    }
    fn is_live(&self) -> bool {
        self.live
    }
    fn centre_provenance(&self) -> CentreProvenance {
        self.provenance
    }
    fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
        unreachable!("this input reports gaps through read_next")
    }
    fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
        (self.read)()
    }
}

#[test]
fn verifies_opened_source_and_respects_interrupt_during_setup() {
    let (config, receiver) = profile(KIWI, "N1DQ", "FN42hn").unwrap();
    let reporting = Reporting::new(Reporter::offline(), receiver, &config.slices).unwrap();
    let cancel = Cancel::new();
    let stop = interrupt(cancel.clone(), Some(&reporting));
    let mut input = Input {
        live: false,
        provenance: CentreProvenance::Verified,
        read: || Ok(ReadOutcome::End),
    };
    assert!(reporting.start(&input, 14_074_000, &cancel).is_err());
    input.live = true;
    assert!(reporting.start(&input, 7_074_000, &cancel).is_err());
    input.provenance = CentreProvenance::Requested;
    assert!(reporting.start(&input, 14_074_000, &cancel).is_err());
    input.provenance = CentreProvenance::Verified;
    stop();
    reporting.start(&input, 14_074_000, &cancel).unwrap();
    assert!(!reporting.reporter.status().enabled);
}

#[test]
fn panicking_epoch_observer_releases_idle_decoders() -> Result<()> {
    use std::{sync::mpsc, thread, time::Duration};
    use tdigi_core::source::GapKind;

    let (config, _) = profile(KIWI, "N1DQ", "FN42hn")?;
    for phase in [
        SlicePhase::Capturing,
        SlicePhase::Gap,
        SlicePhase::CaptureEnded,
    ] {
        let mut reads = [
            ReadOutcome::Block(IqBlock {
                first_index: 0,
                samples: vec![Default::default(); 2048],
            }),
            ReadOutcome::Gap {
                kind: GapKind::Overflow,
                missing_samples: None,
            },
        ]
        .into_iter();
        let source = Input {
            live: true,
            provenance: CentreProvenance::Verified,
            // Exercise the end notification after a failed read as well.
            read: move || reads.next().ok_or_else(|| "fixture disconnected".into()),
        };
        let session =
            Session::new_multi(Box::new(source), &config.slices, &std::env::current_exe()?)?;
        let cancel = Cancel::new();
        let (finished, result) = mpsc::channel();
        let (record, calls) = mpsc::channel();
        thread::scope(|scope| {
            let token = cancel.clone();
            scope.spawn(move || {
                let outcome = session.run_with_slot_epochs(
                    &token,
                    |state| {
                        record.send(state.phase).unwrap();
                        if state.phase == phase {
                            panic!("observer failed during {phase:?}");
                        }
                    },
                    |_| {},
                );
                finished.send(outcome).unwrap();
            });
            let outcome = result.recv_timeout(Duration::from_secs(5));
            if outcome.is_err() {
                cancel.cancel();
                panic!("session stalled after {phase:?} observer panic");
            }
            assert_eq!(
                outcome.unwrap().unwrap_err().to_string(),
                "capture worker panicked"
            );
            assert!(cancel.is_cancelled());
        });
        let mut calls = calls.into_iter();
        assert!(calls.any(|seen| seen == phase));
        assert_eq!(calls.next(), None, "re-entered a failed observer");
    }
    Ok(())
}

#[test]
fn capture_errors_revoke_reporting_and_propagate() -> Result<()> {
    let (config, receiver) = profile(KIWI, "N1DQ", "FN42hn")?;
    let reporter = Reporter::offline();
    let reporting = Reporting::new(reporter.clone(), receiver, &config.slices)?;
    let source = Input {
        live: true,
        provenance: CentreProvenance::Verified,
        read: || Err("fixture disconnected".into()),
    };
    let cancel = Cancel::new();
    reporting.start(&source, 14_074_000, &cancel)?;
    assert!(reporter.status().enabled);
    let session = Session::new_multi(
        Box::new(source),
        &config.slices[..1],
        &std::env::current_exe()?,
    )?;
    let error = run(session, Some(reporting), &cancel, |_| Ok(()), |_| Ok(())).unwrap_err();
    assert_eq!(error.to_string(), "fixture disconnected");
    assert!(!reporter.status().enabled);
    Ok(())
}

#[cfg(unix)]
#[test]
fn live_slot_reaches_loopback_and_interrupt_blocks_further_spots() {
    deliver_live_spots(End::Interrupt);
}

#[cfg(unix)]
#[test]
fn stalled_output_cannot_hide_a_gap_or_keep_reporting_after_disconnect() {
    deliver_live_spots(End::Disconnect);
}

#[cfg(unix)]
#[test]
fn broken_output_cancels_capture_before_spotting_the_unwritten_record() {
    deliver_live_spots(End::BrokenPipe);
}

#[cfg(unix)]
#[test]
fn receiver_panic_revokes_reporting_before_output_resumes() {
    deliver_live_spots(End::ReceiverPanic);
}

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq)]
enum End {
    Interrupt,
    Disconnect,
    BrokenPipe,
    ReceiverPanic,
}

#[cfg(unix)]
fn write_decoder(decoder: &std::path::Path, fail_first: bool) {
    use std::{os::unix::fs::PermissionsExt, process::Command};
    // Keep the executable writer out of simultaneous forks by other tests.
    let first = if fail_first {
        "if ! test -f first; then : > first; exit 1; fi\n"
    } else {
        ""
    };
    let script = [
        "#!/bin/sh\n",
        first,
        r#"for wav do :; done
utc=${wav#*_}
printf '%s -12 -0.2 1200 ~  CQ W1AW FN31\n' "${utc%.wav}"
printf '%s -12 -0.2 1300 ~  CQ K1ABC FN42\n' "${utc%.wav}"
printf '%s -12 -0.2 1400 ~  CQ N7ZZ CN87\n<DecodeFinished> 0 3 0\n' "${utc%.wav}"
"#,
    ]
    .concat();
    assert!(
        Command::new("/bin/sh")
            .args(["-c", r#"printf '%s' "$2" > "$1""#, "write-fixture"])
            .arg(decoder)
            .arg(script)
            .status()
            .unwrap()
            .success()
    );
    fs::set_permissions(decoder, fs::Permissions::from_mode(0o700)).unwrap();
}

#[cfg(unix)]
#[test]
fn capture_ends_before_the_last_buffered_slot_is_submitted() {
    use std::sync::Mutex;
    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("jt9");
    write_decoder(&decoder, false);
    let (config, _) = profile(KIWI, "N1DQ", "FN42hn").unwrap();

    // One exact UTC slot finishes only when the USB filter drains. A strong
    // tone makes the submission visible in the synchronous clipping counter.
    let mut block = IqBlock {
        first_index: 0,
        samples: vec![Default::default(); 15 * 12_000],
    };
    for (i, sample) in block.samples.iter_mut().enumerate() {
        let (sin, cos) = (std::f32::consts::TAU * (i % 10) as f32 / 10.).sin_cos();
        sample.re = 4. * cos;
        sample.im = 4. * sin;
    }
    let mut first = Some(ReadOutcome::Block(block));
    let source = Input {
        live: true,
        provenance: CentreProvenance::Verified,
        read: move || Ok(first.take().unwrap_or(ReadOutcome::End)),
    };
    let session = Session::new_multi(Box::new(source), &config.slices[..1], &decoder).unwrap();
    let progress = session.progress();
    let ends = Mutex::new(Vec::new());
    let mut messages = Vec::new();
    let error = session
        .run_with_slot_epochs(
            &Cancel::new(),
            |state| {
                if state.phase == SlicePhase::CaptureEnded {
                    ends.lock()
                        .unwrap()
                        .push(progress.snapshot().clipped_samples);
                }
            },
            |event| {
                if let SessionEvent::DecodeInEpoch {
                    context,
                    record: ReceiveRecord::Digital(decode),
                } = event
                {
                    messages.push((context.rf_epoch, decode.message));
                }
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("disconnected"), "{error}");
    assert!(progress.snapshot().clipped_samples > 0);
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0], (0, "CQ W1AW FN31".into()));
    assert_eq!(ends.into_inner().unwrap(), [0]);
}

#[cfg(unix)]
fn deliver_live_spots(end: End) {
    use std::{net::UdpSocket, sync::mpsc, time::Duration};
    use tdigi_core::source::GapKind;
    let dir = tempfile::tempdir().unwrap();
    let decoder = dir.path().join("jt9");
    write_decoder(&decoder, true);
    let listener = UdpSocket::bind("127.0.0.1:0").unwrap();
    listener
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let reporter = Reporter::loopback(listener.local_addr().unwrap()).unwrap();
    let (config, receiver) = profile(KIWI, "N1DQ", "FN42hn").unwrap();
    let reporting = Reporting::new(reporter.clone(), receiver, &config.slices).unwrap();
    let cancel = Cancel::new();
    let stop = interrupt(cancel.clone(), Some(&reporting));
    let (resume, wait) = mpsc::channel();
    let (reading, ready) = mpsc::channel();
    let timeout = Duration::from_secs(15);
    let mut block = Some(IqBlock {
        first_index: 0,
        samples: vec![Default::default(); 31 * 12_000],
    });
    let source = Input {
        live: true,
        provenance: CentreProvenance::Verified,
        read: move || -> Result<ReadOutcome> {
            if let Some(block) = block.take() {
                return Ok(ReadOutcome::Block(block));
            }
            reading.send(())?;
            let next = wait.recv_timeout(timeout)?;
            if end == End::ReceiverPanic {
                panic!("receiver failed while output was blocked");
            }
            Ok(next)
        },
    };
    reporting.start(&source, 14_074_000, &cancel).unwrap();
    let session = Session::new_multi(Box::new(source), &config.slices[..1], &decoder).unwrap();
    let mut records = Vec::new();
    let mut warnings = Vec::new();
    let result = run(
        session,
        Some(reporting),
        &cancel,
        |record| {
            let ReceiveRecord::Digital(decode) = record else {
                panic!("expected digital decode")
            };
            records.push(decode.message.clone());
            if records.len() == 1 {
                return Ok(());
            }
            if records.len() == 2 {
                let mut buf = [0; 1024];
                let n = listener.recv(&mut buf).unwrap();
                let packet = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    packet.contains("N1DQ") && packet.contains("FN42hn") && packet.contains("W1AW")
                );
                assert!(!packet.contains("PRIVATE"));
                ready.recv_timeout(timeout).unwrap();
                if end == End::ReceiverPanic {
                    resume.send(ReadOutcome::End).unwrap();
                    let released = ready.recv_timeout(timeout);
                    if released != Err(mpsc::RecvTimeoutError::Disconnected) {
                        cancel.cancel();
                    }
                    assert_eq!(released, Err(mpsc::RecvTimeoutError::Disconnected));
                    assert!(!reporter.status().enabled);
                    return Ok(());
                }
                if end == End::BrokenPipe {
                    resume.send(ReadOutcome::End).unwrap();
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                if end == End::Disconnect {
                    // The second output stalls while capture moves to a new epoch.
                    resume
                        .send(ReadOutcome::Gap {
                            kind: GapKind::Overflow,
                            missing_samples: None,
                        })
                        .unwrap();
                    ready.recv_timeout(timeout).unwrap();
                    resume
                        .send(ReadOutcome::Block(IqBlock {
                            first_index: 0,
                            samples: vec![Default::default(); 1200],
                        }))
                        .unwrap();
                    ready.recv_timeout(timeout).unwrap();
                }
            } else if end == End::ReceiverPanic {
                assert!(!reporter.status().enabled);
            } else if end == End::Disconnect {
                let after_gap = reporter.status();
                resume.send(ReadOutcome::End).unwrap();
                // The capture owner drops the source before this callback returns.
                assert_eq!(
                    ready.recv_timeout(timeout),
                    Err(mpsc::RecvTimeoutError::Disconnected)
                );
                assert_eq!(
                    (after_gap.sent, after_gap.queued, reporter.status().enabled),
                    (1, 0, false)
                );
            } else {
                stop();
                assert!(!reporter.status().enabled);
                resume.send(ReadOutcome::End).unwrap();
            }
            Ok(())
        },
        |diagnostic| {
            warnings.push(diagnostic);
            Ok(())
        },
    );
    assert!(matches!(&warnings[..], [Diagnostic::DecoderFailed { .. }]));
    let status = reporter.status();
    assert!(!status.enabled);
    if end == End::BrokenPipe {
        assert_eq!(
            result
                .unwrap_err()
                .downcast_ref::<io::Error>()
                .unwrap()
                .kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(cancel.is_cancelled());
        assert_eq!(records, ["CQ W1AW FN31", "CQ K1ABC FN42"]);
        assert_eq!((status.sent, status.dropped, status.queued), (1, 0, 0));
        return;
    }
    if end == End::ReceiverPanic {
        assert_eq!(result.unwrap_err().to_string(), "capture worker panicked");
    } else if end == End::Disconnect {
        assert_eq!(
            result.unwrap_err().to_string(),
            "live IQ source disconnected"
        );
    } else {
        result.unwrap();
    }
    assert_eq!(records, ["CQ W1AW FN31", "CQ K1ABC FN42", "CQ N7ZZ CN87"]);
    // The sender may have run between the second and third writes.
    // The interrupted third cannot be admitted, even if its output succeeded.
    assert_eq!(status.queued, 0);
    assert_eq!(
        status.sent + status.dropped,
        1 + u64::from(end == End::Interrupt)
    );
}
