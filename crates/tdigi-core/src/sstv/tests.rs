use super::{Decoder, Format, Scan};
use time::OffsetDateTime;

struct Signal {
    samples: Vec<f32>,
    phase: f64,
    until: f64,
    offset: f64,
    scale: f64,
}
impl Signal {
    fn tone(&mut self, hz: f64, ms: f64) {
        self.until += ms * 12. * self.scale;
        while self.samples.len() < self.until.round() as usize {
            self.samples.push(self.phase.sin() as f32);
            self.phase += (hz + self.offset) * std::f64::consts::TAU / 12000.;
        }
    }
    fn header(&mut self, vis: u8) {
        self.tone(1900., 300.);
        self.tone(1200., 10.);
        self.tone(1900., 300.);
        self.tone(1200., 30.);
        for bit in 0..8 {
            self.tone(if vis & (1 << bit) != 0 { 1100. } else { 1300. }, 30.);
        }
        self.tone(1200., 30.);
    }
    fn scan(&mut self, values: impl Iterator<Item = f64>, pixel_ms: f64) {
        for v in values {
            self.tone(1500. + v.round() * 800. / 255., pixel_ms);
        }
    }
}

fn landscape(x: f64, y: f64) -> [u8; 3] {
    let moon = (x - 0.73).hypot((y - 0.28) * 0.78);
    let hill = 0.58 + 0.08 * (x * 12.).sin() + 0.045 * (x * 35.).cos();
    if y > 0.73 {
        let light = (1. - (x - 0.73 + 0.04 * (y * 208.).sin()).abs() * 7.).max(0.);
        let wave = 0.6 + 0.4 * (y * 180. + x * 5.).sin();
        return [
            (15. + 155. * wave * light) as u8,
            (48. + 142. * wave * light) as u8,
            (81. + 128. * wave * light) as u8,
        ];
    }
    if y > hill + 0.09
        || ((x - 0.26).abs() < 0.009 && y > 0.22)
        || ((x - 0.26).abs() < 0.095 && (y - 0.26).abs() < 0.008)
        || ((x - 0.26).abs() < 0.058 && (y - 0.19).abs() < 0.008)
    {
        return [10, 21, 42];
    }
    if y > hill {
        return [42, 78, 116];
    }
    if moon < 0.085 {
        return [221, 241, 249];
    }
    let glow = 60. * (1. - moon * 3.).max(0.);
    [
        (24. + 110. * y + glow) as u8,
        (42. + 170. * y + glow) as u8,
        (91. + 174. * y + glow) as u8,
    ]
}

fn encode(code: u8, offset: f64, scale: f64, header: bool) -> (Vec<f32>, Vec<u8>) {
    let mut s = Signal {
        samples: vec![],
        phase: 0.,
        until: 0.,
        scale,
        offset,
    };
    if header {
        s.header(code);
    }
    let (w, h) = match code & 127 {
        8 => (320, 240),
        95 => (640, 496),
        _ => (320, 256),
    };
    let mut reference = Vec::new();
    let mut pixels = vec![];
    for y in 0..h {
        let mut row = vec![];
        for x in 0..w {
            let rgb = landscape(x as f64 / w as f64, y as f64 / h as f64);
            reference.extend(rgb);
            let [r, g, b] = rgb.map(f64::from);
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            row.push([r, g, b, l, 128. + (r - l) / 1.402, 128. + (b - l) / 1.772]);
        }
        pixels.push(row);
    }
    for (n, row) in pixels.iter().enumerate() {
        let channel = |i: usize| row.iter().map(move |p| p[i]);
        match code & 127 {
            8 => {
                s.tone(1200., 9.);
                s.tone(1500., 3.);
                s.scan(channel(3), 0.275);
                s.tone(if n % 2 == 0 { 1500. } else { 2300. }, 4.5);
                s.tone(1900., 1.5);
                s.scan(channel(4 + n % 2), 0.1375);
            }
            44 => {
                s.tone(1200., 4.862);
                s.tone(1500., 0.572);
                for c in [1, 2, 0] {
                    s.scan(channel(c), 0.4576);
                    s.tone(1500., 0.572);
                }
            }
            60 => {
                if n == 0 {
                    s.tone(1200., 9.);
                }
                for c in [1, 2, 0] {
                    if c == 0 {
                        s.tone(1200., 9.);
                    }
                    s.tone(1500., 1.5);
                    s.scan(channel(c), 0.432);
                }
            }
            95 if n % 2 == 0 => {
                s.tone(1200., 20.);
                s.tone(1500., 2.08);
                s.scan(channel(3), 0.19);
                for c in [4, 5] {
                    s.scan(
                        row.iter()
                            .zip(&pixels[n + 1])
                            .map(|(a, b)| (a[c] + b[c]) / 2.),
                        0.19,
                    );
                }
                s.scan(pixels[n + 1].iter().map(|p| p[3]), 0.19);
            }
            95 => (),
            _ => unreachable!(),
        }
    }
    (s.samples, reference)
}

fn decode(audio: &[f32], manual: Option<Format>) -> Vec<Scan> {
    let mut decoder = Decoder::new(OffsetDateTime::UNIX_EPOCH, manual);
    let mut scans = Vec::new();
    for block in audio.chunks(197) {
        decoder.push(block, "sstv", 14_230_000, |scan| scans.push(scan));
    }
    scans
}
fn quality(scans: &[Scan], format: Format, reference: &[u8], limit: f64) {
    let last = scans.last().expect("no sync");
    assert_eq!(last.format, format);
    let rgb = last
        .complete
        .as_ref()
        .unwrap_or_else(|| panic!("only {} scans", scans.len()));
    assert_eq!(rgb.len(), reference.len());
    assert_eq!(
        scans
            .iter()
            .flat_map(|s| &s.rows)
            .copied()
            .collect::<Vec<_>>(),
        *rgb
    );
    let mse = rgb
        .iter()
        .zip(reference)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum::<f64>()
        / rgb.len() as f64;
    let psnr = 10. * (255_f64.powi(2) / mse).log10();
    eprintln!("{format:?} {psnr:.2} dB");
    assert!(psnr > limit);
}
#[test]
fn vis_and_image() {
    for (code, mode) in [
        (0x88, Format::Robot36),
        (0xac, Format::MartinM1),
        (0x3c, Format::ScottieS1),
        (0x5f, Format::Pd120),
    ] {
        let (samples, rgb) = encode(code, 0., 1., true);
        let scans = decode(&samples, None);
        quality(&scans, mode, &rgb, 28.);
        if mode == Format::Robot36 {
            let dir = tempfile::tempdir().unwrap();
            let scan = scans.last().unwrap();
            let path = super::save(scan, dir.path()).unwrap();
            assert_ne!(path, super::save(scan, dir.path()).unwrap());
            let png =
                png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()))
                    .read_info()
                    .unwrap();
            let tags = &png.info().uncompressed_latin1_text;
            for (key, value) in [
                ("Mode", "Robot36"),
                ("FrequencyHz", "14230000"),
                ("UTC", "1970-01-01T00:00:00Z"),
            ] {
                assert!(tags.iter().any(|t| t.keyword == key && t.text == value));
            }
            if let Some(path) = std::env::var_os("TDIGI_SSTV_TEST_WAV") {
                let mut wav = hound::WavWriter::create(
                    path,
                    hound::WavSpec {
                        channels: 1,
                        sample_rate: 12000,
                        bits_per_sample: 16,
                        sample_format: hound::SampleFormat::Int,
                    },
                )
                .unwrap();
                for sample in samples {
                    wav.write_sample((sample * 20000.) as i16).unwrap();
                }
                wav.finalize().unwrap();
            }
        }
    }
}
#[test]
fn offset_noise_and_slant() {
    for offset in [-50., 50.] {
        let (mut samples, rgb) = encode(0x88, offset, 1.001, true);
        let mut state = 1u32;
        for sample in &mut samples {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *sample += 0.09 * (state as i32 as f32 / i32::MAX as f32);
        }
        let scans = decode(&samples, None);
        quality(&scans, Format::Robot36, &rgb, 23.);
        assert!((15..=30).contains(&scans.last().unwrap().snr_db));
    }
}

#[test]
fn manual_and_bad_parity() {
    let (audio, rgb) = encode(8, 0., 1., true);
    assert!(decode(&audio, None).is_empty());
    quality(
        &decode(&audio[10920..], Some(Format::Robot36)),
        Format::Robot36,
        &rgb,
        24.,
    );
    assert!(
        decode(&audio[..50000], Some(Format::Robot36))
            .iter()
            .all(|s| s.complete.is_none())
    );
}

#[test]
fn wideband_sessions_extract_usb_lsb_and_fm_alongside_rtty() {
    use crate::{
        Cancel, Result, Session,
        config::Slice,
        decoder::Mode,
        session::SessionEvent,
        source::{IqBlock, IqSource, SourceInfo},
    };
    use num_complex::Complex32;
    struct Air {
        dial: i64,
        audio: Vec<Complex32>,
        index: usize,
        phase: f64,
    }
    impl IqSource for Air {
        fn info(&self) -> SourceInfo {
            SourceInfo {
                rate_hz: 48000,
                rf_center_hz: self.dial - 8000,
                start_utc: OffsetDateTime::UNIX_EPOCH,
            }
        }
        fn read_block(&mut self, _: &Cancel) -> Result<Option<IqBlock>> {
            let end = (self.index + 4096).min(self.audio.len() * 4);
            if self.index == end {
                return Ok(None);
            }
            let first_index = self.index as u64;
            let samples = (self.index..end)
                .map(|k| {
                    let i = k / 4;
                    let a = self.audio[i];
                    let b = self.audio.get(i + 1).copied().unwrap_or(a);
                    let audio = a + (b - a) * (k % 4) as f32 / 4.;
                    let fm = self.dial == 145800000;
                    self.phase += std::f64::consts::TAU
                        * (8000. + if fm { 3000. * f64::from(audio.re) } else { 0. })
                        / 48000.;
                    let carrier = Complex32::new(self.phase.cos() as f32, self.phase.sin() as f32);
                    match self.dial {
                        145_800_000 => carrier,
                        7_171_000 => carrier * audio.conj(),
                        _ => carrier * audio,
                    }
                })
                .collect();
            self.index = end;
            Ok(Some(IqBlock {
                first_index,
                samples,
            }))
        }
    }

    let (audio, rgb) = encode(0x88, -40., 1., true);
    // Build a one-sided signal so a USB/LSB regression loses the picture.
    let mut audio: Vec<_> = audio.into_iter().map(|a| Complex32::new(a, 0.)).collect();
    let mut fft = rustfft::FftPlanner::new();
    let n = audio.len();
    fft.plan_fft_forward(n).process(&mut audio);
    audio[n / 2..].fill(Complex32::default());
    fft.plan_fft_inverse(n).process(&mut audio);
    for z in &mut audio {
        *z *= 2. / n as f32;
    }
    for dial in [14_230_000, 7_171_000, 145_800_000] {
        let input = Air {
            dial,
            audio: audio.clone(),
            index: 0,
            phase: 0.,
        };
        let slices = [(Mode::Sstv, 8000), (Mode::Rtty, -8000)].map(|(mode, offset_hz)| Slice {
            name: mode.to_string(),
            mode,
            offset_hz,
            decoder: mode.decoder_name().into(),
        });
        let mut scans = vec![];
        let session = Session::new_multi(Box::new(input), &slices, "jt9".as_ref()).unwrap();
        let stats = session
            .run_events(
                &Cancel::new(),
                |ev| match ev {
                    SessionEvent::Sstv(scan) => {
                        assert_eq!(dial, scan.dial_hz);
                        scans.push(*scan);
                    }
                    SessionEvent::Diagnostic(e) => panic!("{e}"),
                    _ => (),
                },
                None,
            )
            .unwrap();
        assert!(
            stats
                .audio_blocks_dropped_by_slice
                .values()
                .all(|v| *v == 0)
        );
        quality(&scans, Format::Robot36, &rgb, 23.);
    }
}
