use super::*;
use crate::{
    Cancel, Session,
    config::Slice,
    decoder::{Mode, Provenance},
    session::{ReceiveRecord, SessionEvent, SlicePhase},
    source::{FileFormat, FileSource, GapKind, IqBlock, IqSource, ReadOutcome, SourceInfo},
};
use std::{
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-04 12:00 UTC);
const TEXT: &str = "CQ TEST 0123456789? <AR> <SK> <BT> <KN>";
const RATE: u32 = 24_000;
const OFFSET: i64 = 7000;

struct Rng(u64);
impl Rng {
    fn uniform(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (((self.0 >> 40) as f32) + 0.5) / 16777216.0
    }
    fn normal(&mut self) -> f32 {
        (-2.0 * self.uniform().ln()).sqrt() * (TAU * self.uniform()).cos()
    }
}

// Independent fixture alphabet: test expectations do not come from decoder table.
fn code(s: &str) -> &str {
    match s {
        "A" => ".-",
        "B" => "-...",
        "D" => "-..",
        "F" => "..-.",
        "G" => "--.",
        "H" => "....",
        "I" => "..",
        "J" => ".---",
        "K" => "-.-",
        "L" => ".-..",
        "M" => "--",
        "N" => "-.",
        "O" => "---",
        "P" => ".--.",
        "R" => ".-.",
        "U" => "..-",
        "V" => "...-",
        "W" => ".--",
        "X" => "-..-",
        "Y" => "-.--",
        "Z" => "--..",
        "." => ".-.-.-",
        "," => "--..--",
        "'" => ".----.",
        "!" => "-.-.--",
        "/" => "-..-.",
        ")" => "-.--.-",
        ":" => "---...",
        ";" => "-.-.-.",
        "-" => "-....-",
        "_" => "..--.-",
        "\"" => ".-..-.",
        "$" => "...-..-",
        "@" => ".--.-.",
        "<KA>" => "-.-.-",
        "<HH>" => "........",
        "<SOS>" => "...---...",
        "&" => ".-...",
        "C" => "-.-.",
        "Q" => "--.-",
        "T" => "-",
        "E" => ".",
        "S" => "...",
        "0" => "-----",
        "1" => ".----",
        "2" => "..---",
        "3" => "...--",
        "4" => "....-",
        "5" => ".....",
        "6" => "-....",
        "7" => "--...",
        "8" => "---..",
        "9" => "----.",
        "?" => "..--..",
        "<AR>" => ".-.-.",
        "<SK>" => "...-.-",
        "<BT>" => "-...-",
        "<KN>" => "-.--.",
        _ => panic!("unknown fixture character {s}"),
    }
}

fn envelope(text: &str, rate: u32, wpm: f32, jitter: f32) -> Vec<bool> {
    let mut rng = Rng(21);
    let mut out = vec![false; rate as usize / 2];
    let mut span = |mark, units: f32| {
        let samples = (units * 1.2 / wpm
            * rate as f32
            * (1.0 + jitter * (2.0 * rng.uniform() - 1.0)))
            .round() as usize;
        out.extend(std::iter::repeat_n(mark, samples));
    };
    for (wi, word) in text.split_whitespace().enumerate() {
        if wi > 0 {
            span(false, 7.0);
        }
        let symbols: Vec<_> = if word.starts_with('<') {
            vec![word]
        } else {
            (0..word.len()).map(|i| &word[i..i + 1]).collect()
        };
        for (i, symbol) in symbols.iter().enumerate() {
            if i > 0 {
                span(false, 3.0);
            }
            for (j, ch) in code(symbol).chars().enumerate() {
                if j > 0 {
                    span(false, 1.0);
                }
                span(true, if ch == '.' { 1.0 } else { 3.0 });
            }
        }
    }
    out.extend(std::iter::repeat_n(false, rate as usize * 2));
    out
}

// Complex white noise: E[|n|²] = 2*sigma², isotropic across complex Fs.
// Mark power = 1; SNR referenced to a 500 Hz RF bandwidth.
fn iq(text: &str, wpm: f32, hz: f32, snr: f32, jitter: f32) -> Vec<Complex32> {
    let mut rng = Rng(17);
    let sigma = (RATE as f32 / 1000.0 * 10.0_f32.powf(-snr / 10.0)).sqrt();
    envelope(text, RATE, wpm, jitter)
        .into_iter()
        .enumerate()
        .map(|(i, mark)| {
            let phase = (f64::from(hz) * i as f64 / f64::from(RATE)).fract() as f32 * TAU;
            Complex32::from_polar(if mark { 1.0 } else { 0.0 }, phase)
                + Complex32::new(rng.normal() * sigma, rng.normal() * sigma)
        })
        .collect()
}

fn audio(text: &str, wpm: f32, hz: f32, snr: f32, jitter: f32) -> Vec<f32> {
    let mut rng = Rng(17);
    let sigma = (AUDIO_RATE_HZ as f32 / 2000.0 * 10.0_f32.powf(-snr / 10.0)).sqrt();
    envelope(text, AUDIO_RATE_HZ, wpm, jitter)
        .into_iter()
        .enumerate()
        .map(|(i, mark)| {
            let phase = (f64::from(hz) * i as f64 / f64::from(AUDIO_RATE_HZ)).fract() as f32 * TAU;
            (if mark { phase.cos() } else { 0.0 }) + rng.normal() * sigma
        })
        .collect()
}

fn decode_audio(samples: &[f32], decoder: &mut CwDecoder) -> Vec<CwEvent> {
    let mut out = Vec::new();
    for (i, chunk) in samples.chunks(1379).enumerate() {
        out.extend(
            decoder
                .push(AudioBlock {
                    first_index: (i * 1379) as u64,
                    rate_hz: AUDIO_RATE_HZ,
                    mono: chunk.to_vec(),
                })
                .unwrap(),
        );
    }
    out
}

fn decode_iq(samples: &[Complex32], offset: i64) -> Vec<CwEvent> {
    decode_iq_with(samples, offset, "cw")
}

fn decode_iq_with(samples: &[Complex32], offset: i64, decoder: &str) -> Vec<CwEvent> {
    let mut file = tempfile::NamedTempFile::new().unwrap();
    {
        let mut writer = BufWriter::new(&mut file);
        for z in samples {
            writer.write_all(&z.re.to_le_bytes()).unwrap();
            writer.write_all(&z.im.to_le_bytes()).unwrap();
        }
        writer.flush().unwrap();
    }
    let source = FileSource::open(
        file.path(),
        FileFormat::Cf32le,
        SourceInfo {
            rate_hz: RATE,
            rf_center_hz: 14_000_000,
            start_utc: START,
        },
    )
    .unwrap();
    let configs = [
        Slice {
            name: "cw".into(),
            mode: Mode::Cw,
            decoder: decoder.into(),
            offset_hz: offset,
        },
        Slice {
            name: "other".into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: 5000,
        },
    ];
    let session =
        Session::new_multi(Box::new(source), &configs, Path::new("nonexistent-jt9")).unwrap();
    let mut out = Vec::new();
    let mut phases = Vec::new();
    let stats = session
        .run_events(
            &Cancel::new(),
            |event| match event {
                SessionEvent::Decode(ReceiveRecord::Cw(record)) => {
                    assert_eq!(
                        record.slice, "cw",
                        "unexpected off-frequency record {record:?}"
                    );
                    assert_eq!(record.dial_hz, 14_000_000 + offset);
                    assert_eq!(record.provenance, Provenance::Replay);
                    out.push(record.event);
                }
                SessionEvent::SliceState(state) => phases.push((state.slice, state.phase)),
                _ => panic!("unexpected slotted event"),
            },
            None,
        )
        .unwrap();
    assert_eq!(
        phases,
        [
            ("cw".into(), SlicePhase::Capturing),
            ("other".into(), SlicePhase::Capturing),
            ("cw".into(), SlicePhase::CaptureEnded),
            ("other".into(), SlicePhase::CaptureEnded),
        ]
    );
    assert_eq!(stats.captured_samples, samples.len() as u64);
    assert_eq!(stats.slots_decoded, 0);
    out
}

fn text(events: &[CwEvent]) -> String {
    events.iter().map(|e| e.text.as_str()).collect()
}

fn verify(events: &[CwEvent], expected: &str, wpm: f32, hz: f32) {
    assert_eq!(text(events), expected, "{wpm} WPM, {hz} Hz");
    let last = events.last().unwrap();
    assert!(
        (last.wpm - wpm).abs() / wpm <= 0.12,
        "estimated {}, expected {wpm}",
        last.wpm
    );
    for event in events {
        assert!(
            (event.tone_hz - hz).abs() < 35.0,
            "{event:?}, expected {hz}"
        );
        assert!(event.mark_start_utc >= START && event.mark_start_utc <= event.utc);
        assert!((0.0..=1.0).contains(&event.confidence));
    }
    assert!(events.windows(2).all(|e| e[0].utc <= e[1].utc));
    eprintln!("{wpm:2} WPM => {:.2} WPM, {:.1} Hz", last.wpm, last.tone_hz);
}

#[test]
fn audio_speeds() {
    for wpm in [5., 8., 12., 15., 20., 25., 30., 40., 50.] {
        let samples = audio(TEXT, wpm, 713.0, f32::INFINITY, 0.04);
        verify(
            &decode_audio(&samples, &mut CwDecoder::new(START)),
            TEXT,
            wpm,
            713.0,
        );
    }
}

#[test]
fn iq_file_speeds() {
    for (i, wpm) in [8., 12., 15., 20., 25., 30., 35., 40.]
        .into_iter()
        .enumerate()
    {
        let hz = 493.0 + i as f32 * 81.0;
        for snr in [f32::INFINITY, 12.0] {
            let samples = iq(TEXT, wpm, OFFSET as f32 + hz, snr, 0.04);
            verify(&decode_iq(&samples, OFFSET), TEXT, wpm, hz);
        }
    }
}

fn short_iq(text: &str, wpm: f32, snr: f32, jitter: f32, trailing_dits: f32) -> Vec<Complex32> {
    let mut samples = iq(text, wpm, OFFSET as f32 + 700.0, snr, jitter);
    let gap = (trailing_dits * 1.2 / wpm * RATE as f32).round() as usize;
    samples.truncate(samples.len() - 2 * RATE as usize + gap);
    samples
}

#[test]
fn replay_eof_delimited_short_character() {
    let events = decode_iq(&short_iq("K", 20., f32::INFINITY, 0., 7.), OFFSET);
    verify(&events, "K", 20.0, 700.0);
    let start = START + Duration::milliseconds(500);
    let end = start + Duration::milliseconds(540);
    assert!((events[0].mark_start_utc - start).abs() <= Duration::milliseconds(20));
    assert!((events[0].utc - end).abs() <= Duration::milliseconds(20));
}

#[test]
fn replay_eof_with_only_a_character_gap() {
    for (sent, wpm) in [("A", 8.), ("O", 15.), ("ET", 25.), ("R", 40.), ("C", 20.)] {
        let samples = short_iq(sent, wpm, 12., 0.04, 3.);
        verify(&decode_iq(&samples, OFFSET), sent, wpm, 700.0);
    }
}

#[test]
fn replay_eof_distinguishes_short_final_gaps_at_higher_speeds() {
    for (sent, wpm) in [("ET", 30.), ("ET", 40.), ("A", 50.), ("N", 50.)] {
        let complete = short_iq(sent, wpm, f32::INFINITY, 0., 3.);
        verify(&decode_iq(&complete, OFFSET), sent, wpm, 700.);
        let short = short_iq(sent, wpm, f32::INFINITY, 0., 2.);
        assert!(decode_iq(&short, OFFSET).is_empty(), "{sent} at {wpm}");
    }
}

#[test]
fn replay_eof_rejects_incomplete_or_uncertain_copy() {
    let mut k = short_iq("K", 20., f32::INFINITY, 0., 7.);
    let dit = RATE as usize * 60 / 1000;
    let start = RATE as usize / 2;
    let end = start + 9 * dit;
    for clip in [
        &k[..end - dit],
        &k[..end],
        &k[..end + 2 * dit],
        &k[start + dit..end + 7 * dit],
        &k[start + 3 * dit..end + 7 * dit], // Starts in the first internal gap.
    ] {
        let events = decode_iq(clip, OFFSET);
        assert!(events.is_empty(), "{} samples: {events:?}", clip.len());
    }
    // A two-dit mark followed by plenty of silence is still ambiguous.
    k[end - dit..end].fill(Complex32::default());
    assert!(decode_iq(&k, OFFSET).is_empty());
    // With timing already acquired, keep the C but no separator or unfinished K.
    let known = short_iq("C K", 20., f32::INFINITY, 0., 2.);
    assert_eq!(text(&decode_iq(&known, OFFSET)), "C");
    for (sent, snr) in [
        ("E", f32::INFINITY),
        ("T", f32::INFINITY),
        ("TT", f32::INFINITY), // Same durations as a slower I.
        ("", 0.0),
        ("K", 2.0),
    ] {
        let samples = short_iq(sent, 20., snr, 0., 7.);
        assert!(decode_iq(&samples, OFFSET).is_empty(), "{sent:?}, {snr} dB");
    }
}

#[test]
fn replay_eof_does_not_flush_interrupted_reception() {
    #[derive(Clone, Copy, Debug)]
    enum Stop {
        Gap,
        Cancel,
        Disconnect,
        Failure,
    }

    struct Source {
        samples: Option<Vec<Complex32>>,
        stop: Option<Stop>,
    }
    impl IqSource for Source {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_000_000,
                start_utc: START,
            }
        }
        fn is_live(&self) -> bool {
            matches!(self.stop, Some(Stop::Disconnect))
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            unreachable!("uses read_next")
        }
        fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
            if let Some(samples) = self.samples.take() {
                return Ok(ReadOutcome::Block(IqBlock {
                    first_index: 0,
                    samples,
                }));
            }
            match self.stop {
                Some(Stop::Gap) => {
                    self.stop = None;
                    return Ok(ReadOutcome::Gap {
                        kind: GapKind::Discontinuity,
                        missing_samples: None,
                    });
                }
                Some(Stop::Cancel) => cancel.cancel(),
                Some(Stop::Failure) => return Err("test read failed".into()),
                _ => {}
            }
            Ok(ReadOutcome::End)
        }
    }

    let samples = short_iq("K", 20., f32::INFINITY, 0., 7.);
    let config = [Slice {
        name: "cw".into(),
        mode: Mode::Cw,
        decoder: "cw".into(),
        offset_hz: OFFSET,
    }];
    for stop in [Stop::Gap, Stop::Cancel, Stop::Disconnect, Stop::Failure] {
        let cancel = Cancel::new();
        let source = Source {
            samples: Some(samples.clone()),
            stop: Some(stop),
        };
        let session =
            Session::new_multi(Box::new(source), &config, Path::new("nonexistent-jt9")).unwrap();
        let progress = session.progress();
        let result = session.run_received(
            &cancel,
            |record| panic!("{stop:?} emitted {record:?}"),
            |diagnostic| panic!("{diagnostic:?}"),
            None,
        );
        assert_eq!(progress.snapshot().captured_samples, samples.len() as u64);
        match stop {
            Stop::Gap => assert_eq!(result.unwrap().unknown_gaps, 1),
            Stop::Cancel => {
                result.unwrap();
                assert!(cancel.is_cancelled());
            }
            Stop::Disconnect => assert_eq!(
                result.unwrap_err().to_string(),
                "live IQ source disconnected"
            ),
            Stop::Failure => assert_eq!(result.unwrap_err().to_string(), "test read failed"),
        }
    }
}

#[test]
fn two_receiver_channels_merge_tagged_decodes_and_isolate_failure() {
    use crate::radio::{
        interfaces::{ReceiverBank, ReceiverId},
        loopback::{LoopbackBank, LoopbackReceiver},
        multichannel::{ChannelEvent, ChannelIdentity, DecodeChannel, run_channels},
    };

    let samples = iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0);
    let blocks = samples.len().div_ceil(16_384);
    let receiver = |id: &str, center: i64, failure| LoopbackReceiver {
        id: ReceiverId(id.into()),
        info: SourceInfo {
            rate_hz: RATE,
            rf_center_hz: center,
            start_utc: START,
        },
        samples: samples.clone(),
        fail_after_blocks: failure,
    };
    let mut bank = LoopbackBank::new(vec![
        receiver("main", 7_000_000, Some(blocks)),
        receiver("sub", 14_000_000, None),
    ])
    .unwrap();
    let cancel = Cancel::new();
    let channels = ["main", "sub"]
        .into_iter()
        .map(|id| {
            let receiver_id = ReceiverId(id.into());
            let source = bank.open_iq(&receiver_id, &cancel).unwrap();
            let session = Session::new_multi(
                source,
                &[Slice {
                    name: "cw".into(),
                    mode: Mode::Cw,
                    decoder: "cw".into(),
                    offset_hz: OFFSET,
                }],
                Path::new("nonexistent-jt9"),
            )
            .unwrap();
            DecodeChannel {
                identity: ChannelIdentity {
                    radio_id: "test-radio".into(),
                    receiver_id,
                    channel_id: id.into(),
                },
                session,
            }
        })
        .collect();
    let mut decoded = std::collections::HashMap::<String, (i64, String)>::new();
    let mut finished = std::collections::HashMap::new();
    run_channels(channels, &cancel, |event| match event {
        ChannelEvent::Event {
            identity,
            event: SessionEvent::Decode(ReceiveRecord::Cw(record)),
        } => {
            assert_eq!(identity.radio_id, "test-radio");
            assert_eq!(identity.channel_id, identity.receiver_id.0);
            let entry = decoded
                .entry(identity.channel_id)
                .or_insert_with(|| (record.dial_hz, String::new()));
            assert_eq!(entry.0, record.dial_hz);
            entry.1.push_str(&record.event.text);
        }
        ChannelEvent::Finished { identity, result } => {
            finished.insert(identity.channel_id, result.is_ok());
        }
        _ => {}
    })
    .unwrap();
    assert_eq!(decoded.get("main"), Some(&(7_007_000, "CQ TEST".into())));
    assert_eq!(decoded.get("sub"), Some(&(14_007_000, "CQ TEST".into())));
    assert_eq!(finished.get("main"), Some(&false));
    assert_eq!(finished.get("sub"), Some(&true));
}

#[cfg(unix)]
#[test]
fn failed_decoder_does_not_cancel_another_receiver() {
    use crate::radio::{
        interfaces::ReceiverId,
        loopback::LoopbackRadio,
        multichannel::{ChannelEvent, ChannelIdentity, DecodeChannel, run_channels},
    };
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::Duration,
    };

    struct Gated {
        source: LoopbackRadio,
        gate: Arc<AtomicBool>,
    }
    impl IqSource for Gated {
        fn info(&self) -> SourceInfo {
            self.source.info()
        }
        fn read_block(&mut self, cancel: &Cancel) -> crate::Result<Option<IqBlock>> {
            let deadline = Instant::now() + Duration::from_secs(60);
            while !self.gate.load(Ordering::Acquire) && !cancel.is_cancelled() {
                if Instant::now() >= deadline {
                    return Err("test gate timed out".into());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            self.source.read_block(cancel)
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let decoder = temp.path().join("jt9-fails");
    crate::test_script::write(&decoder, "#!/bin/sh\nexit 1\n");
    let info = SourceInfo {
        rate_hz: RATE,
        rf_center_hz: 7_000_000,
        start_utc: START,
    };
    let bad = LoopbackRadio::new(info, vec![Complex32::new(0.0, 0.0); RATE as usize * 15]).unwrap();
    let gate = Arc::new(AtomicBool::new(false));
    let good = Gated {
        source: LoopbackRadio::new(
            SourceInfo {
                rf_center_hz: 14_000_000,
                ..info
            },
            iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0),
        )
        .unwrap(),
        gate: gate.clone(),
    };
    let channel = |id: &str, source: Box<dyn IqSource>, mode, decoder_name: &str| DecodeChannel {
        identity: ChannelIdentity {
            radio_id: "test-radio".into(),
            receiver_id: ReceiverId(id.into()),
            channel_id: id.into(),
        },
        session: Session::new_multi(
            source,
            &[Slice {
                name: id.into(),
                mode,
                decoder: decoder_name.into(),
                offset_hz: OFFSET,
            }],
            &decoder,
        )
        .unwrap(),
    };
    let channels = vec![
        channel("bad", Box::new(bad), Mode::Ft8, "jt9"),
        channel("good", Box::new(good), Mode::Cw, "cw"),
    ];
    let cancel = Cancel::new();
    let mut text = String::new();
    let mut failed = false;
    let mut completed = false;
    run_channels(channels, &cancel, |event| match event {
        ChannelEvent::Finished { identity, result } if identity.channel_id == "bad" => {
            failed = result.is_err();
            gate.store(true, Ordering::Release);
        }
        ChannelEvent::Finished { identity, result } if identity.channel_id == "good" => {
            completed = result.is_ok()
        }
        ChannelEvent::Event {
            identity,
            event: SessionEvent::Decode(ReceiveRecord::Cw(record)),
        } if identity.channel_id == "good" => text.push_str(&record.event.text),
        _ => {}
    })
    .unwrap();
    assert!(failed && completed);
    assert!(!cancel.is_cancelled());
    assert_eq!(text, "CQ TEST");
}

#[test]
fn mutations_fail() {
    let samples = iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0);
    assert_eq!(text(&decode_iq(&samples, OFFSET)), "CQ TEST");
    assert_ne!(text(&decode_iq(&samples, OFFSET + 1500)), "CQ TEST");
    let samples = audio("CQ TEST", 20.0, 700.0, f32::INFINITY, 0.0);
    let mut decoder = CwDecoder::new(START);
    // Force the wrong timing unit in the actual receiver, including tone extraction.
    let mut wrong = CwDecoder::new(START);
    wrong.clock.forced_dit = Some(120.0);
    assert_ne!(text(&decode_audio(&samples, &mut wrong)), "CQ TEST");
    assert_eq!(text(&decode_audio(&samples, &mut decoder)), "CQ TEST");
}

#[test]
fn pure_noise_and_cpu() {
    let mut rng = Rng(77);
    let samples: Vec<_> = (0..60 * AUDIO_RATE_HZ).map(|_| rng.normal()).collect();
    let start = Instant::now();
    let output = decode_audio(&samples, &mut CwDecoder::new(START));
    eprintln!(
        "white noise (60s): {:?}; elapsed {:?}",
        text(&output),
        start.elapsed()
    );
    assert!(text(&output).len() <= 2);
}

#[test]
fn rejects_discontinuities() {
    let mut decoder = CwDecoder::new(START);
    assert!(
        decoder
            .push(AudioBlock {
                first_index: 1,
                rate_hz: AUDIO_RATE_HZ,
                mono: vec![0.0]
            })
            .is_err()
    );
    assert!(
        decoder
            .push(AudioBlock {
                first_index: 0,
                rate_hz: 8000,
                mono: vec![0.0]
            })
            .is_err()
    );
    assert!(
        decoder
            .push(AudioBlock {
                first_index: 0,
                rate_hz: AUDIO_RATE_HZ,
                mono: vec![f32::NAN]
            })
            .is_err()
    );
    assert!(CwDecoder::with_window(START, 1100.0, 350.0).is_err());
}

#[test]
fn measure_audio_snr() {
    // Sweep below the all-speed IQ guarantee. Fixed seed, not a sensitivity specification.
    for snr in [12., 9., 6., 3., 0., -3.] {
        let mut exact = 0;
        for wpm in [8., 12., 15., 20., 25., 30., 40.] {
            let samples = audio("CQ TEST 123", wpm, 713.0, snr, 0.04);
            let events = decode_audio(&samples, &mut CwDecoder::new(START));
            exact += usize::from(text(&events) == "CQ TEST 123");
        }
        eprintln!("audio SNR {snr:>3} dB / 500 Hz: {exact}/7 exact");
        if snr == 12.0 {
            assert_eq!(exact, 7);
        }
    }
}

#[test]
fn squelch_requires_sustained_tone_and_expires_after_fade() {
    let mut squelch = Squelch::default();
    let frame = HOP as u64;
    assert!(!squelch.update(frame, SQUELCH_OPEN_RATIO, true));
    assert!(!squelch.update(2 * frame, SQUELCH_OPEN_RATIO, true));
    assert!(squelch.update(3 * frame, SQUELCH_OPEN_RATIO, true));

    assert!(!squelch.update(4 * frame, 0.0, false));
    assert!(squelch.open(4 * frame));
    for i in 5..8 {
        assert!(!squelch.update(i * frame, 22.0, true));
    }
    let refresh = SQUELCH_HOLD_SAMPLES;
    assert!(!squelch.update(refresh, SQUELCH_HOLD_RATIO, true));
    assert!(!squelch.update(refresh + frame, SQUELCH_HOLD_RATIO, true));
    assert!(squelch.update(refresh + 2 * frame, SQUELCH_HOLD_RATIO, true));
    let expired = refresh + 2 * frame + SQUELCH_HOLD_SAMPLES + frame;
    assert!(!squelch.update(expired, 0.0, false));
    assert!(!squelch.update(expired + frame, SQUELCH_HOLD_RATIO, true));
}

#[test]
fn weak_signal_squelch_rejects_insertions() {
    // +2 dB in 500 Hz is approximately -5 dB in a 2.5 kHz band.
    let reference = "CQ TEST 123 CQ TEST 123 CQ TEST 123";
    let samples = audio(reference, 20.0, 713.0, 2.0, 0.04);
    let received = text(&decode_audio(&samples, &mut CwDecoder::new(START)));
    let mut mutant = CwDecoder::new(START);
    mutant.clock.bypass_gate = true;
    let ungated = text(&decode_audio(&samples, &mut mutant));
    eprintln!("weak signal: gated {received:?}, ungated {ungated:?}");
    assert!(received.is_empty(), "invented characters: {received:?}");

    // Levenshtein alignment, minimizing insertions among minimum-cost edits.
    // Even when deletions mask the flood in the total output length, it inserts
    // characters which were not keyed.
    let mut prior: Vec<_> = (0..=ungated.len()).map(|j| (j, j)).collect();
    for (i, expected) in reference.bytes().enumerate() {
        let mut row = vec![(i + 1, 0)];
        for (j, actual) in ungated.bytes().enumerate() {
            let (cost, inserted) = prior[j + 1];
            let (left_cost, left_inserted) = row[j];
            let (diagonal_cost, diagonal_inserted) = prior[j];
            row.push(
                (cost + 1, inserted)
                    .min((left_cost + 1, left_inserted + 1))
                    .min((
                        diagonal_cost + usize::from(expected != actual),
                        diagonal_inserted,
                    )),
            );
        }
        prior = row;
    }
    assert!(
        prior.last().unwrap().1 > 0,
        "fixture must reject an ungated decoder: {ungated:?}"
    );
}

#[test]
fn alphabet_punctuation_and_prosigns() {
    let expected = "ABCDEFGHIJKLMNOPQRSTUVWXYZ 0123456789 .,?'!/) :;-_\"$@& <AR> <BT> <KN> <SK> <KA> <HH> <SOS>";
    let samples = audio(expected, 25.0, 700.0, f32::INFINITY, 0.02);
    verify(
        &decode_audio(&samples, &mut CwDecoder::new(START)),
        expected,
        25.0,
        700.0,
    );
}

#[test]
fn tracks_a_drifting_tone() {
    let marks = envelope("CQ TEST 123", AUDIO_RATE_HZ, 20.0, 0.02);
    let len = marks.len() as f64;
    let samples: Vec<f32> = marks
        .into_iter()
        .enumerate()
        .map(|(i, mark)| {
            let n = i as f64;
            let cycles = (500.0 * n + 100.0 * n * n / len) / f64::from(AUDIO_RATE_HZ);
            if mark {
                (std::f64::consts::TAU * cycles).cos() as f32
            } else {
                0.0
            }
        })
        .collect();
    let events = decode_audio(&samples, &mut CwDecoder::new(START));
    assert_eq!(text(&events), "CQ TEST 123");
    assert!(events.last().unwrap().tone_hz > events.first().unwrap().tone_hz + 100.0);
}

fn assert_initial_c_at_20_wpm(event: &CwEvent, start: OffsetDateTime) {
    assert_eq!(event.text, "C");
    // The fixture has 500 ms of silence, then C (-.-.) spans 11 units at 60 ms.
    let mark = start + Duration::milliseconds(500);
    let end = mark + Duration::milliseconds(660);
    let tolerance = Duration::milliseconds(20);
    assert!(
        (event.mark_start_utc - mark).abs() <= tolerance,
        "mark started at {}, expected near {mark}",
        event.mark_start_utc
    );
    assert!(
        (event.utc - end).abs() <= tolerance,
        "mark ended at {}, expected near {end}",
        event.utc
    );
}

#[test]
fn monitored_band_retunes_use_the_new_cw_clock() {
    use crate::{
        listen::NullSink,
        radio::{CentreProvenance, RetuneOutcome, TuningCapability, TuningRange},
        session::{CentreRetune, Monitor, MonitorControl, VfoState},
        spectrum::ScopeView,
    };

    const OLD: i64 = 14_000_000;
    const NEW: i64 = 7_000_000;
    fn band(center_hz: i64) -> CentreRetune {
        CentreRetune {
            center_hz,
            slices: vec![Slice {
                name: "cw".into(),
                mode: Mode::Cw,
                decoder: "cw".into(),
                offset_hz: OFFSET,
            }],
        }
    }

    struct Retunable {
        info: SourceInfo,
        control: MonitorControl,
        block: Option<IqBlock>,
    }
    impl IqSource for Retunable {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn is_live(&self) -> bool {
            true
        }
        fn tuning_capability(&self) -> TuningCapability {
            TuningCapability::Verified(vec![TuningRange {
                minimum_hz: NEW,
                maximum_hz: OLD,
                step_hz: 0,
            }])
        }
        fn set_rx_center(&mut self, hz: i64, _: &Cancel) -> Result<RetuneOutcome> {
            self.info.rf_center_hz = hz;
            self.info.start_utc = START + Duration::hours(if hz == NEW { 1 } else { -1 });
            self.block = Some(IqBlock {
                first_index: 0,
                samples: iq("C", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0),
            });
            Ok(RetuneOutcome {
                info: self.info,
                provenance: CentreProvenance::Verified,
                discarded_samples: 0,
            })
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            if self.info.rf_center_hz == NEW {
                self.control.retune_band(band(OLD));
            }
            Ok(self.block.take())
        }
    }

    let control = MonitorControl::default();
    control.retune_band(band(NEW));
    let source = Retunable {
        info: SourceInfo {
            rate_hz: RATE,
            rf_center_hz: OLD,
            start_utc: START,
        },
        control: control.clone(),
        block: None,
    };
    let monitor = Monitor {
        control,
        state: VfoState::initial(&source, 1, OLD + OFFSET),
        view: ScopeView::full(OLD, RATE),
        offline_drain: false,
        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
        observer: Box::new(|_, _, _, _, _| {}),
    };
    let mut records = Vec::new();
    let session = Session::new_multi(
        Box::new(source),
        &band(OLD).slices,
        Path::new("nonexistent-jt9"),
    )
    .unwrap();
    let error = session
        .run_monitored(
            &Cancel::new(),
            |event| {
                if let SessionEvent::DecodeInEpoch {
                    context,
                    record: ReceiveRecord::Cw(record),
                } = event
                {
                    records.push((context, record));
                }
            },
            monitor,
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "live IQ source disconnected");
    assert_eq!(records.len(), 2);
    for ((context, record), (epoch, center, hours)) in
        records.into_iter().zip([(1, NEW, 1), (2, OLD, -1)])
    {
        assert_eq!(context.rf_epoch, epoch);
        assert_eq!(context.slice_id, record.slice);
        assert_eq!(record.dial_hz, center + OFFSET);
        assert_eq!(record.provenance, Provenance::Live);
        assert_eq!(record.segment, 1);
        assert!((record.event.tone_hz - 700.0).abs() < 35.0);
        assert_initial_c_at_20_wpm(&record.event, START + Duration::hours(hours));
    }
}

#[test]
fn gaps_reset_pending_symbols_and_publish_slice_state() {
    struct Gaps {
        steps: VecDeque<ReadOutcome>,
        info: SourceInfo,
        after_gap: bool,
    }
    impl IqSource for Gaps {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            Err("test source must use read_next".into())
        }
        fn read_next(&mut self, _: &Cancel) -> Result<ReadOutcome> {
            let step = self.steps.pop_front().unwrap_or(ReadOutcome::End);
            if self.after_gap {
                self.info.start_utc = START + Duration::seconds(60);
            }
            if matches!(step, ReadOutcome::Gap { .. }) {
                self.after_gap = true;
            }
            Ok(step)
        }
    }
    // Leave a partial character pending before the gap. It must not join the next one.
    let prefix: Vec<_> = iq("C", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0)
        .into_iter()
        .take((0.8 * RATE as f32) as usize)
        .collect();
    let later = START + Duration::seconds(60);
    let source = Gaps {
        steps: [
            ReadOutcome::Block(IqBlock {
                first_index: 0,
                samples: prefix,
            }),
            ReadOutcome::Gap {
                kind: GapKind::Discontinuity,
                missing_samples: None,
            },
            ReadOutcome::Block(IqBlock {
                first_index: 100_000,
                samples: iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0),
            }),
        ]
        .into(),
        info: SourceInfo {
            rate_hz: RATE,
            rf_center_hz: 14_000_000,
            start_utc: START,
        },
        after_gap: false,
    };
    let session = Session::new_multi(
        Box::new(source),
        &[Slice {
            name: "cw".into(),
            mode: Mode::Cw,
            offset_hz: OFFSET,
            decoder: "cw".into(),
        }],
        Path::new("nonexistent-jt9"),
    )
    .unwrap();
    let mut phases = Vec::new();
    let mut output = Vec::new();
    let stats = session
        .run_events(
            &Cancel::new(),
            |event| match event {
                SessionEvent::SliceState(state) => {
                    assert_eq!(state.slice, "cw");
                    phases.push(state.phase);
                }
                SessionEvent::Decode(ReceiveRecord::Cw(record)) => {
                    assert_eq!(record.segment, 2);
                    assert!(record.event.mark_start_utc >= later);
                    assert!(record.event.utc >= record.event.mark_start_utc);
                    output.push(record.event);
                }
                _ => panic!("unexpected event"),
            },
            None,
        )
        .unwrap();
    assert_eq!(stats.unknown_gaps, 1);
    assert_eq!(
        phases,
        [
            SlicePhase::Capturing,
            SlicePhase::Gap,
            SlicePhase::Capturing,
            SlicePhase::CaptureEnded
        ]
    );
    assert_eq!(text(&output), "CQ TEST");
    assert_initial_c_at_20_wpm(&output[0], later);
}

#[test]
fn reacquires_tone_and_timing_between_stations() {
    for (first, second) in [(8., 40.), (40., 8.)] {
        let mut samples = audio("CQ TEST", first, 650.0, f32::INFINITY, 0.0);
        // Fixture tail (2 s) plus next leading silence (0.5 s).
        samples.extend(audio("CQ TEST", second, 850.0, f32::INFINITY, 0.0));
        let events = decode_audio(&samples, &mut CwDecoder::new(START));
        assert_eq!(text(&events), "CQ TEST CQ TEST", "{first} -> {second}");
        let first_events = &events[..7];
        let second_events = &events[8..];
        verify(first_events, "CQ TEST", first, 650.0);
        verify(second_events, "CQ TEST", second, 850.0);
    }
}

#[cfg(unix)]
#[test]
fn paused_live_cw_consumer_does_not_stall_ft8() {
    use std::{sync::mpsc, thread, time::Duration as Wait};

    type Progress = std::sync::Arc<crate::session::SessionProgress>;
    struct LiveSource {
        samples: Vec<Complex32>,
        index: usize,
        paused: mpsc::Receiver<Progress>,
        progress: Option<Progress>,
        gaps: usize,
        after_gap: bool,
    }
    impl IqSource for LiveSource {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_000_000,
                start_utc: START
                    + if self.gaps > 0 {
                        Duration::seconds(60 + self.gaps as i64)
                    } else {
                        Duration::ZERO
                    },
            }
        }
        fn is_live(&self) -> bool {
            true
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            unreachable!("uses read_next")
        }
        fn read_next(&mut self, cancel: &Cancel) -> Result<ReadOutcome> {
            if self.index == 2 * RATE as usize {
                self.progress = Some(self.paused.recv_timeout(Wait::from_secs(180))?);
            }
            // Only the event consumer should fall behind. A burst of short
            // blocks after the last tone can evict its audio before decoding.
            if let Some(progress) = &self.progress {
                let deadline = Instant::now() + Wait::from_secs(180);
                while progress.audio_blocks_pending() != 0 && !cancel.is_cancelled() {
                    if Instant::now() >= deadline {
                        return Err("CW decoder did not pick up the previous block".into());
                    }
                    thread::yield_now();
                }
            }
            if self.index >= self.samples.len() {
                if self.after_gap {
                    self.after_gap = false;
                    let first = self.index;
                    self.index += RATE as usize / 10;
                    return Ok(ReadOutcome::Block(IqBlock {
                        first_index: first as u64,
                        samples: vec![Complex32::default(); RATE as usize / 10],
                    }));
                }
                if self.gaps == 45 {
                    return Ok(ReadOutcome::End);
                }
                self.gaps += 1;
                self.after_gap = true;
                return Ok(ReadOutcome::Gap {
                    kind: GapKind::Overflow,
                    missing_samples: if self.gaps.is_multiple_of(2) {
                        Some(7)
                    } else {
                        None
                    },
                });
            }
            let first = self.index;
            self.index = (first + RATE as usize).min(self.samples.len());
            Ok(ReadOutcome::Block(IqBlock {
                first_index: first as u64,
                samples: self.samples[first..self.index].to_vec(),
            }))
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let jt9 = dir.path().join("jt9");
    crate::test_script::write(
        &jt9,
        r#"#!/bin/sh
for wav do :; done
slot=${wav%.wav}
i=0
while test "$i" -lt 65; do
  echo "${slot#*_} -12 -0.2 1200 ~  CQ K1ABC FN42"
  i=$((i + 1))
done
echo '<DecodeFinished> 0 65 0'
"#,
    );

    let expected = "E".repeat(260);
    let samples = iq(&expected, 40., OFFSET as f32 + 700., f32::INFINITY, 0.);
    let sample_count = samples.len() as u64 + 45 * u64::from(RATE / 10);
    let (pause, paused) = mpsc::sync_channel(1);
    let session = Session::new_multi(
        Box::new(LiveSource {
            samples,
            index: 0,
            paused,
            progress: None,
            gaps: 0,
            after_gap: false,
        }),
        &[
            Slice {
                name: "cw".into(),
                mode: Mode::Cw,
                offset_hz: OFFSET,
                decoder: "cw".into(),
            },
            Slice {
                name: "ft8".into(),
                mode: Mode::Ft8,
                offset_hz: 0,
                decoder: "jt9".into(),
            },
        ],
        &jt9,
    )
    .unwrap();
    let progress = session.progress();
    let mut cw = String::new();
    let mut digital = Vec::new();
    let mut paused_stats = None;
    let mut phases = std::collections::BTreeMap::new();
    let error = session
        .run_events(
            &Cancel::new(),
            |event| match event {
                SessionEvent::Decode(ReceiveRecord::Cw(record)) => {
                    if cw.is_empty() {
                        pause.send(progress.clone()).unwrap();
                        // Resume only after both FT8 slots have completed, or on
                        // timeout so the old blocking implementation can fail cleanly.
                        let deadline = Instant::now() + Wait::from_secs(180);
                        loop {
                            let snapshot = progress.snapshot();
                            if (snapshot.captured_samples == sample_count
                                && snapshot.slots_decoded == 2)
                                || Instant::now() >= deadline
                            {
                                paused_stats = Some(snapshot);
                                break;
                            }
                            thread::sleep(Wait::from_millis(10));
                        }
                    }
                    cw.push_str(&record.event.text);
                }
                SessionEvent::Decode(ReceiveRecord::Digital(record)) => digital.push(record),
                SessionEvent::SliceState(state) => {
                    phases.insert(state.slice, state.phase);
                }
                SessionEvent::Diagnostic(_) => {}
                other => panic!("unexpected monitored event: {other:?}"),
            },
            None,
        )
        .unwrap_err();
    assert!(error.to_string().contains("disconnected"), "{error}");
    let paused = paused_stats.unwrap();
    assert_eq!(paused.captured_samples, sample_count);
    assert_eq!(paused.slots_decoded, 2);
    assert_eq!(paused.overflows, 45);
    assert_eq!(paused.unknown_gaps, 23);
    assert_eq!(paused.dropped_samples, 22 * 7);
    assert!(paused.cw_events_dropped["cw"] > 0);
    let final_stats = progress.snapshot();
    assert_eq!(final_stats.audio_blocks_dropped_by_slice["cw"], 0);
    assert_eq!(final_stats.cw_events_dropped.len(), 1);
    assert!(expected.starts_with(&cw));
    assert_eq!(
        cw.len() as u64 + final_stats.cw_events_dropped["cw"],
        expected.len() as u64
    );
    assert_eq!(digital.len(), 130);
    assert_eq!(final_stats.digital_events_dropped["ft8"], 0);
    assert_eq!(phases["cw"], SlicePhase::CaptureEnded);
    assert_eq!(phases["ft8"], SlicePhase::CaptureEnded);
    assert!(
        digital
            .iter()
            .all(|record| record.slice == "ft8" && record.message == "CQ K1ABC FN42")
    );
}

#[test]
fn stopping_receiver_a_does_not_reset_receiver_b_with_same_local_ids() {
    use crate::{
        listen::{ListenMode, NullSink, VfoPlan},
        session::{Monitor, MonitorControl, VfoState},
        spectrum::ScopeView,
    };
    use std::sync::{Arc, Barrier};
    struct Source {
        info: SourceInfo,
        samples: Arc<Vec<Complex32>>,
        index: usize,
        started: Arc<Barrier>,
        wait_for_a: Option<Cancel>,
    }
    impl IqSource for Source {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn read_block(&mut self, cancel: &Cancel) -> crate::Result<Option<IqBlock>> {
            if self.index == 0 {
                self.started.wait();
            }
            if self.index >= RATE as usize / 4
                && let Some(a) = self.wait_for_a.take()
            {
                let deadline = Instant::now() + std::time::Duration::from_secs(10);
                while !a.is_cancelled() && !cancel.is_cancelled() {
                    if Instant::now() >= deadline {
                        return Err("receiver A never stopped".into());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
            if self.index == self.samples.len() {
                return Ok(None);
            }
            let end = (self.index + 192).min(self.samples.len());
            let block = IqBlock {
                first_index: self.index as u64,
                samples: self.samples[self.index..end].to_vec(),
            };
            self.index = end;
            Ok(Some(block))
        }
    }
    let a_cancel = Cancel::new();
    let started = Arc::new(Barrier::new(2));
    let samples = Arc::new(iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, 40.0, 0.0));
    std::thread::scope(|scope| {
        let other_cancel = a_cancel.clone();
        let source_a = Source {
            info: SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_000_000,
                start_utc: START,
            },
            samples: Arc::clone(&samples),
            index: 0,
            started: Arc::clone(&started),
            wait_for_a: None,
        };
        let source_b = Source {
            info: SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 7_000_000,
                start_utc: START,
            },
            samples: Arc::clone(&samples),
            index: 0,
            started,
            wait_for_a: Some(a_cancel.clone()),
        };
        let a = scope.spawn(move || {
            let config = [Slice {
                name: "cw".into(),
                offset_hz: OFFSET,
                mode: Mode::Cw,
                decoder: "cw".into(),
            }];
            let mut state = VfoState::initial(&source_a, 1, 14_000_000 + OFFSET);
            state.receiver_id = "a".into();
            let control = MonitorControl::default();
            control.listen(
                1,
                true,
                VfoPlan::new(14_000_000 + OFFSET + 100, ListenMode::Cw),
            );
            let stopped = other_cancel.clone();
            Session::new_multi(Box::new(source_a), &config, Path::new("not-used"))
                .unwrap()
                .run_monitored(
                    &other_cancel,
                    |event| {
                        if let SessionEvent::VfoState(vfo) = event {
                            assert_eq!(vfo.receiver_id, "a");
                            if vfo.revision == 1 && vfo.phase == "listening" {
                                stopped.cancel();
                            }
                        }
                    },
                    Monitor {
                        control,
                        state,
                        view: ScopeView::full(14_000_000, RATE),
                        offline_drain: false,
                        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
                        observer: Box::new(|_, _, _, _, _| {}),
                    },
                )
                .unwrap()
        });
        let b = scope.spawn(move || {
            let config = [Slice {
                name: "cw".into(),
                offset_hz: OFFSET,
                mode: Mode::Cw,
                decoder: "cw".into(),
            }];
            let mut state = VfoState::initial(&source_b, 1, 7_000_000 + OFFSET);
            state.receiver_id = "b".into();
            let control = MonitorControl::default();
            let mut text = String::new();
            let stats = Session::new_multi(Box::new(source_b), &config, Path::new("not-used"))
                .unwrap()
                .run_monitored(
                    &Cancel::new(),
                    |event| match event {
                        SessionEvent::SliceState(slice) => {
                            assert_eq!(slice.receiver_id, "b");
                            assert_eq!(slice.session_id, 1);
                            assert_eq!(slice.rf_epoch, 0);
                        }
                        SessionEvent::DecodeInEpoch {
                            context,
                            record: ReceiveRecord::Cw(record),
                        } => {
                            assert_eq!(context.receiver_id, "b");
                            assert_eq!(context.session_id, 1);
                            assert_eq!(context.rf_epoch, 0);
                            assert_eq!(record.dial_hz, 7_000_000 + OFFSET);
                            text.push_str(&record.event.text);
                        }
                        _ => {}
                    },
                    Monitor {
                        control,
                        state,
                        view: ScopeView::full(7_000_000, RATE),
                        offline_drain: true,
                        sink: Box::new(|| Ok(Box::new(NullSink::new(48_000)))),
                        observer: Box::new(|_, _, _, _, _| {}),
                    },
                )
                .unwrap();
            assert_eq!(text.trim(), "CQ TEST");
            stats
        });
        let a_stats = a.join().unwrap();
        let b_stats = b.join().unwrap();
        assert!(a_cancel.is_cancelled());
        assert!(a_stats.captured_samples < b_stats.captured_samples);
        assert_eq!(b_stats.captured_samples, samples.len() as u64);
        assert_eq!(b_stats.unknown_gaps, 0);
    });
}

// Synthetic re-review fixture: strong CQ TEST followed by unkeyed narrowband noise.
#[test]
fn strong_signal_followed_by_narrowband_noise() {
    let wav = hound::WavReader::new(std::io::Cursor::new(include_bytes!(
        "fixtures/strong-to-noise.wav"
    )))
    .unwrap();
    let samples: Vec<_> = wav
        .into_samples::<i16>()
        .map(|s| f32::from(s.unwrap()) / 32768.0)
        .collect();
    assert_eq!(
        text(&decode_audio(&samples, &mut CwDecoder::new(START))),
        "CQ TEST"
    );
    assert!(
        decode_audio(
            &samples[4 * AUDIO_RATE_HZ as usize..],
            &mut CwDecoder::new(START)
        )
        .is_empty()
    );
}

#[test]
fn rejected_character_does_not_emit_pending_separator() {
    let mut timing = Timing {
        dit: Some(60.0),
        ..Timing::default()
    };
    let mut events = Vec::new();
    let mark = |start, quality| Pulse {
        mark: true,
        ms: 60.0,
        start,
        end: start + 720,
        quality,
        confirmed: true,
        tone: 700.0,
    };
    timing.consume(mark(0, 1.0), START, &mut events);
    timing.silence(420.0, START, &mut events);
    timing.consume(mark(5760, 0.0), START, &mut events);
    timing.silence(420.0, START, &mut events);
    assert_eq!(text(&events), "E");
    timing.consume(mark(11520, 1.0), START, &mut events);
    timing.silence(180.0, START, &mut events);
    assert_eq!(text(&events), "E E");
    assert_eq!(events[1].mark_start_utc, events[2].mark_start_utc);
}

#[test]
fn vail_iq_file_session() {
    let samples = iq("CQ TEST DE K1ABC", 20., OFFSET as f32 + 713., 35., 0.);
    let events = decode_iq_with(&samples, OFFSET, "vail");
    verify(&events, "CQ TEST DE K1ABC", 20., 713.);
    // Vail timestamps follow the 85/8000 s frame grid even through the IQ slicer.
    for event in events {
        assert_eq!((event.utc - START).whole_nanoseconds() % 10_625_000, 0);
    }
}

#[test]
fn vail_streaming_audio() {
    for wpm in [15., 30.] {
        let mut samples = audio("CQ TEST DE K1ABC", wpm, 710., 35., 0.);
        samples.truncate(samples.len() - 2 * AUDIO_RATE_HZ as usize + 120);
        let run = |chunk: usize| {
            let mut rx = vail::Vail::new(START).unwrap();
            let mut events = vec![];
            for (i, mono) in samples.chunks(chunk).enumerate() {
                events.extend(
                    rx.push(AudioBlock {
                        first_index: (i * chunk) as u64,
                        rate_hz: AUDIO_RATE_HZ,
                        mono: mono.to_vec(),
                    })
                    .unwrap(),
                );
            }
            assert!(text(&events).starts_with("CQ TEST"), "{events:?}");
            let live = events.len();
            rx.finish_replay(&mut events);
            assert!(events.len() > live);
            verify(&events, "CQ TEST DE K1ABC", wpm, 710.);
            let first = &events[0];
            assert!(
                ((first.utc - START).as_seconds_f32() - (0.5 + 11. * 1.2 / wpm)).abs() < 0.06,
                "{first:?}"
            );
            events
        };
        assert_eq!(run(73), run(4096));
    }
}

#[test]
fn vail_recovers_weak_cw_but_stays_quiet_on_noise() {
    let weak = iq("CQ TEST DE K1ABC", 20., OFFSET as f32 + 710., -5., 0.);
    assert!(decode_iq(&weak, OFFSET).is_empty());
    assert_eq!(
        text(&decode_iq_with(&weak, OFFSET, "vail")),
        "CQ TEST DE K1ABC"
    );
    let mut rng = Rng(72);
    let noise = (0..RATE * 12)
        .map(|_| Complex32::new(rng.normal(), rng.normal()))
        .collect::<Vec<_>>();
    assert!(decode_iq_with(&noise, OFFSET, "vail").is_empty());
}

#[test]
fn live_cw_switches_native_vail_native_without_restarting_capture() {
    use crate::{session::CwControl, settings::CwDecoderChoice};
    use std::sync::mpsc;
    struct Live {
        first_index: u64,
        clips: std::vec::IntoIter<Vec<Complex32>>,
        resume: mpsc::Receiver<()>,
    }
    impl IqSource for Live {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: RATE,
                rf_center_hz: 14_000_000,
                start_utc: START,
            }
        }
        fn is_live(&self) -> bool {
            true
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            if self.first_index > 0 {
                self.resume
                    .recv_timeout(std::time::Duration::from_secs(30))?;
            }
            Ok(self.clips.next().map(|samples| {
                let first_index = self.first_index;
                self.first_index += samples.len() as u64;
                IqBlock {
                    first_index,
                    samples,
                }
            }))
        }
    }
    let (resume, wait) = mpsc::channel();
    let clips =
        [35., -5., 35.].map(|snr| iq("CQ TEST DE K1ABC", 20., OFFSET as f32 + 710., snr, 0.));
    let source = Live {
        first_index: 0,
        clips: Vec::from(clips).into_iter(),
        resume: wait,
    };
    let control = CwControl::default();
    let session = Session::new_multi(
        Box::new(source),
        &[Slice {
            name: "morse".into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: OFFSET,
        }],
        Path::new(""),
    )
    .unwrap()
    .with_cw_control(control.clone());
    let mut copy = [String::new(), String::new(), String::new()];
    let error = session
        .run_events(
            &Cancel::new(),
            |event| {
                if let SessionEvent::Decode(ReceiveRecord::Cw(record)) = event {
                    let line = &mut copy[record.segment as usize - 1];
                    line.push_str(&record.event.text);
                    if line.ends_with("ABC") {
                        let choice = if record.segment == 1 {
                            CwDecoderChoice::Vail
                        } else {
                            CwDecoderChoice::Native
                        };
                        control.replace(&[("morse".into(), choice)].into());
                        resume.send(()).unwrap();
                    }
                }
            },
            None,
        )
        .unwrap_err();
    assert_eq!(error.to_string(), "live IQ source disconnected");
    assert_eq!(copy, ["CQ TEST DE K1ABC"; 3]);
}
