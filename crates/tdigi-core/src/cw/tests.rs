use super::*;
use crate::{
    Cancel,
    slice::UsbSlice,
    source::{FileFormat, FileSource, IqSource, SourceInfo},
};
use std::{io::Write, time::Instant};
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
    let mut file = tempfile::NamedTempFile::new().unwrap();
    for z in samples {
        file.write_all(&z.re.to_le_bytes()).unwrap();
        file.write_all(&z.im.to_le_bytes()).unwrap();
    }
    file.flush().unwrap();
    let mut source = FileSource::open(
        file.path(),
        FileFormat::Cf32le,
        SourceInfo {
            rate_hz: RATE,
            rf_center_hz: 14_000_000,
            start_utc: START,
        },
    )
    .unwrap();
    let mut slice = UsbSlice::new(RATE, offset).unwrap();
    let mut decoder = CwDecoder::new(START);
    let mut out = Vec::new();
    while let Some(block) = source.read_block(&Cancel::new()).unwrap() {
        if let Some(audio) = slice.push(block).unwrap() {
            out.extend(decoder.push(audio).unwrap());
        }
    }
    if let Some(audio) = slice.finish().unwrap() {
        out.extend(decoder.push(audio).unwrap());
    }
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
        assert!(event.utc >= START);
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
    for (i, wpm) in [8., 12., 15., 20., 25., 30., 40.].into_iter().enumerate() {
        let hz = 493.0 + i as f32 * 81.0;
        for snr in [f32::INFINITY, 12.0] {
            let samples = iq(TEXT, wpm, OFFSET as f32 + hz, snr, 0.04);
            verify(&decode_iq(&samples, OFFSET), TEXT, wpm, hz);
        }
    }
}

#[test]
fn mutations_fail() {
    let samples = iq("CQ TEST", 20.0, OFFSET as f32 + 700.0, f32::INFINITY, 0.0);
    assert_eq!(text(&decode_iq(&samples, OFFSET)), "CQ TEST");
    assert_ne!(text(&decode_iq(&samples, OFFSET + 1500)), "CQ TEST");
    let samples = audio("CQ TEST", 20.0, 700.0, f32::INFINITY, 0.0);
    let mut decoder = CwDecoder::new(START);
    // Force a wrong timing unit, bypassing acquisition and estimator.
    let mut timing = Timing {
        dit: Some(120.0),
        ..Timing::default()
    };
    let mut output = Vec::new();
    for (i, mark) in envelope("CQ TEST", AUDIO_RATE_HZ, 20.0, 0.0)
        .chunk_by(|a, b| a == b)
        .enumerate()
    {
        timing.consume(
            Pulse {
                mark: mark[0],
                ms: mark.len() as f32 / 12.0,
                end: i as u64,
                quality: 1.0,
                tone: 700.0,
            },
            START,
            &mut output,
        );
    }
    assert_ne!(text(&output), "CQ TEST");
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
