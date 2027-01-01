//! Streaming SSTV receive on the session's 12 kHz mono audio clock.
use num_complex::Complex32;
use std::f32::consts::TAU;
use time::{Duration, OffsetDateTime};

mod gallery;
pub use gallery::{directory, save};
#[cfg(test)]
mod tests;

pub const ISS_HZ: i64 = 145_800_000;
pub const LSB_HZ: i64 = 7_171_000;
pub const PRESETS: [i64; 6] = [
    14_230_000, 14_233_000, 21_340_000, 28_680_000, LSB_HZ, ISS_HZ,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Robot36,
    ScottieS1,
    MartinM1,
    Pd120,
}

impl Format {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "robot36" => Some(Self::Robot36),
            "scotties1" => Some(Self::ScottieS1),
            "martinm1" => Some(Self::MartinM1),
            "pd120" => Some(Self::Pd120),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Robot36 => "Robot36",
            Self::ScottieS1 => "Scottie S1",
            Self::MartinM1 => "Martin M1",
            Self::Pd120 => "PD120",
        }
    }
    pub fn dimensions(self) -> (usize, usize) {
        match self {
            Self::Robot36 => (320, 240),
            Self::Pd120 => (640, 496),
            _ => (320, 256),
        }
    }
    fn timing(self) -> Timing {
        let (period, sync, position) = match self {
            Self::Robot36 => (150., 9., 0.),
            Self::MartinM1 => (446.446, 4.862, 0.),
            Self::ScottieS1 => (428.22, 9., 279.48),
            Self::Pd120 => (508.48, 20., 0.),
        };
        Timing {
            period: period * 12.,
            sync: sync * 12.,
            position: position * 12.,
        }
    }
}

struct Timing {
    period: f64,
    sync: f64,
    position: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scan {
    pub slice: String,
    pub dial_hz: i64,
    pub format: Format,
    pub start: OffsetDateTime,
    pub snr_db: i32,
    pub first_row: usize,
    pub rows: Vec<u8>,
    pub complete: Option<Vec<u8>>,
}

// Mix to 1800 Hz complex baseband. A symmetric Hann window rejects the
// negative-frequency image. The two-sample phase difference is centered
// six samples behind the input, including the window's group delay.
struct Discriminator {
    carrier: [Complex32; 20],
    taps: [f32; 11],
    history: [Complex32; 11],
    delayed: [Complex32; 2],
    phase: usize,
}
impl Default for Discriminator {
    fn default() -> Self {
        Self {
            carrier: std::array::from_fn(|i| Complex32::from_polar(1., -TAU * 3. * i as f32 / 20.)),
            taps: std::array::from_fn(|i| 1. - (TAU * i as f32 / 10.).cos()),
            history: Default::default(),
            delayed: Default::default(),
            phase: 0,
        }
    }
}
impl Discriminator {
    fn push(&mut self, x: f32) -> f32 {
        self.history.rotate_left(1);
        self.history[10] = self.carrier[self.phase] * x;
        let mut z = Complex32::default();
        for (h, t) in self.history.iter().zip(self.taps) {
            z += h * t;
        }
        let d = z * self.delayed[self.phase % 2].conj();
        self.delayed[self.phase % 2] = z;
        self.phase = (self.phase + 1) % 20;
        if d.norm_sqr() < 1e-35 {
            return 0.;
        }
        1800. + d.arg() * 6000. / TAU
    }
}

struct Picture {
    format: Format,
    start: OffsetDateTime,
    offset: f32,
    expected: f64,
    period: f64,
    row: usize,
    misses: usize,
    rgb: Vec<u8>,
    previous: Vec<f32>,
    snr: f32,
}

pub struct Decoder {
    anchor: OffsetDateTime,
    manual: Option<Format>,
    demod: Discriminator,
    audio: Vec<f32>,
    freq: Vec<f32>,
    base: u64,
    search: usize,
    picture: Option<Picture>,
}

impl Decoder {
    pub fn new(anchor: OffsetDateTime, manual: Option<Format>) -> Self {
        Self {
            anchor,
            manual,
            demod: Default::default(),
            audio: Vec::new(),
            freq: Vec::new(),
            base: 0,
            search: 0,
            picture: None,
        }
    }

    pub fn push(&mut self, audio: &[f32], slice: &str, dial_hz: i64, mut emit: impl FnMut(Scan)) {
        for chunk in audio.chunks(240) {
            self.audio.extend_from_slice(chunk);
            self.freq.extend(chunk.iter().map(|&x| self.demod.push(x)));
            self.acquire();
            if let Some(mut p) = self.picture.take() {
                let t = p.format.timing();
                let end = if p.format == Format::ScottieS1 {
                    // Allow for the optional extra 9 ms sync on the first row.
                    p.expected + (p.period - t.sync) / 3. + if p.row == 0 { 108. } else { 0. }
                } else {
                    p.expected + (t.period - t.sync) * p.period / t.period
                };
                if self.freq.len() as f64 + 10. < end {
                    self.picture = Some(p);
                } else if let Some(scan) = self.line(&mut p, slice, dial_hz) {
                    if scan.complete.is_none() {
                        self.picture = Some(p);
                    }
                    emit(scan);
                }
            }
            if self.freq.len() > 24000 {
                self.audio.drain(..6000);
                self.freq.drain(..6000);
                self.base += 6000;
                self.search -= 6000;
                if let Some(p) = &mut self.picture {
                    p.expected -= 6000.;
                }
            }
        }
    }

    fn begin(&mut self, format: Format, first: f64, expected: f64, offset: f32) {
        let start =
            self.anchor + Duration::seconds_f64(((self.base as f64 + first - 6.) / 12000.).max(0.));
        self.picture = Some(Picture {
            format,
            start,
            offset,
            expected,
            period: format.timing().period,
            row: 0,
            misses: 0,
            rgb: Vec::new(),
            previous: Vec::new(),
            snr: 0.,
        });
    }

    fn acquire(&mut self) {
        // Test the second leader's falling edge after the entire VIS word
        // has arrived. Keep looking during a picture so a new header resyncs.
        while self.search + 24 <= self.freq.len() {
            let n = self.search;
            self.search += 6;
            if n >= 10920 {
                let edge = n - 3600;
                if (self.freq[edge - 12] - 1900.).abs() < 110.
                    && (self.freq[edge + 12] - 1200.).abs() < 110.
                    && let Some((format, offset)) = self.vis(edge)
                {
                    let t = format.timing();
                    self.begin(
                        format,
                        (n - 10920) as f64,
                        n as f64 + t.position + t.sync,
                        offset,
                    );
                    self.search += 24;
                    break;
                }
            }
            if let Some(format) = self.manual
                && self.picture.is_none()
            {
                let t = format.timing();
                let len = t.sync as usize;
                if n >= len + t.position as usize
                    && (self.freq[n - 12] - 1200.).abs() < 100.
                    && (self.freq[n + 6] - 1500.).abs() < 125.
                {
                    let offset = mean(&self.freq[n - len + 10..n - 8]) - 1200.;
                    if offset.abs() < 90.
                        && self.freq[n - len + 10..n - 8]
                            .iter()
                            .all(|v| (v - offset - 1200.).abs() < 160.)
                    {
                        self.begin(format, n as f64 - t.position - t.sync, n as f64, offset);
                    }
                }
            }
        }
    }

    fn vis(&self, e: usize) -> Option<(Format, f32)> {
        let offset = mean(&self.freq[e - 3300..e - 120]) - 1900.;
        if offset.abs() > 85.
            || (mean(&self.freq[e - 7000..e - 4000]) - 1900. - offset).abs() > 35.
            || (mean(&self.freq[e - 3690..e - 3630]) - 1200. - offset).abs() > 45.
        {
            return None;
        }
        let tone = |i: usize| mean(&self.freq[e + i * 360 + 65..e + i * 360 + 295]) - offset;
        if (tone(0) - 1200.).abs() > 40. || (tone(9) - 1200.).abs() > 40. {
            return None;
        }
        let mut code = 0u8;
        for i in 0..8 {
            let f = tone(i + 1);
            if (f - 1100.).abs() < 45. {
                code |= 1 << i;
            } else if (f - 1300.).abs() >= 45. {
                return self.manual.map(|m| (m, offset));
            }
        }
        let detected = match code & 127 {
            8 => Some(Format::Robot36),
            44 => Some(Format::MartinM1),
            60 => Some(Format::ScottieS1),
            95 => Some(Format::Pd120),
            _ => None,
        };
        Some((
            self.manual
                .or(detected.filter(|_| code.count_ones().is_multiple_of(2)))?,
            offset,
        ))
    }

    fn line(&self, p: &mut Picture, slice: &str, dial_hz: i64) -> Option<Scan> {
        let t = p.format.timing();
        let (width, height) = p.format.dimensions();
        // Scottie may have an extra start sync before the first green scan.
        let radius = if p.row == 0 && p.format == Format::ScottieS1 {
            150
        } else {
            42
        };
        let center = p.expected.round() as usize;
        let sync = t.sync.round() as usize;
        let mut edge = p.expected;
        let lo = center.saturating_sub(radius).max(sync);
        let hi = (center + radius).min(self.freq.len() - 5);
        let f = |i: usize| self.freq[i] - p.offset;
        let found = (lo..=hi)
            .filter(|&i| {
                f(i - 1) < 1350.
                    && f(i) >= 1350.
                    && (mean(&self.freq[i - sync + 8..i - 7]) - p.offset - 1200.).abs() < 60.
                    && mean(&self.freq[i + 2..i + 5]) - p.offset > 1370.
            })
            .min_by_key(|i| i.abs_diff(center));
        if let Some(i) = found {
            edge = i as f64;
            let hz = mean(&self.freq[i - sync + 8..i - 7]);
            p.offset = 0.85 * p.offset + 0.15 * (hz - 1200.);
            let snr = estimate_snr(&self.audio[i - sync + 5..i - 12], hz);
            p.snr = if p.row == 0 {
                snr
            } else {
                (p.snr * 3. + snr) / 4.
            };
            if p.row == 0 && p.format == Format::ScottieS1 && edge - p.expected < -18. {
                // Some encoders count each separator within the scan.
                p.period = 423.72 * 12.;
            }
            if p.row > 0 {
                p.period = (p.period + 0.15 * (edge - p.expected))
                    .clamp(t.period * 0.983, t.period * 1.005);
            }
            p.misses = 0;
        } else {
            p.misses += 1;
            if p.misses > 3 {
                return None;
            }
        }
        p.expected = edge + p.period;
        let short = p.format == Format::ScottieS1 && p.period < 426. * 12.;
        let scale = p.period / if short { 423.72 * 12. } else { t.period };
        let channel = |start: f64, length: f64| -> Vec<f32> {
            (0..width)
                .map(|x| {
                    // Near a separator the discriminator window also sees the
                    // adjacent tone. Stay inside the scan at both edges.
                    let sample = ((x as f64 + 0.5) * length * 12. / width as f64)
                        .clamp(4., length * 12. - 6.);
                    let pos = edge + scale * (start * 12. + sample);
                    let i = (pos as usize).min(self.freq.len() - 2);
                    let v = self.freq[i] + (self.freq[i + 1] - self.freq[i]) * pos.fract() as f32;
                    ((v - p.offset - 1500.) * (255. / 800.)).clamp(0., 255.)
                })
                .collect()
        };
        let mut rows = Vec::with_capacity(width * 6);
        let mut first_row = p.row;
        match p.format {
            Format::Robot36 => {
                let y = channel(3., 88.);
                let chroma = channel(97., 44.);
                if p.row.is_multiple_of(2) {
                    p.previous = y;
                    p.previous.extend(chroma);
                } else {
                    first_row -= 1;
                    let (y0, cr) = p.previous.split_at(width);
                    yuv(&mut rows, y0, cr, &chroma);
                    yuv(&mut rows, &y, cr, &chroma);
                }
                p.row += 1;
            }
            Format::Pd120 => {
                let cr = channel(123.68, 121.6);
                let cb = channel(245.28, 121.6);
                yuv(&mut rows, &channel(2.08, 121.6), &cr, &cb);
                yuv(&mut rows, &channel(366.88, 121.6), &cr, &cb);
                p.row += 2;
            }
            Format::ScottieS1 | Format::MartinM1 => {
                let (g, b, r) = if p.format == Format::ScottieS1 {
                    let scan = if short { 136.74 } else { 138.24 };
                    (
                        channel(-10.5 - 2. * scan, scan),
                        channel(-9. - scan, scan),
                        channel(1.5, scan),
                    )
                } else {
                    (
                        channel(0.572, 146.432),
                        channel(147.576, 146.432),
                        channel(294.58, 146.432),
                    )
                };
                for x in 0..width {
                    rows.extend([r[x] as u8, g[x] as u8, b[x] as u8]);
                }
                p.row += 1;
            }
        }
        p.rgb.extend_from_slice(&rows);
        Some(Scan {
            slice: slice.to_owned(),
            dial_hz,
            format: p.format,
            start: p.start,
            snr_db: p.snr.round() as i32,
            first_row,
            rows,
            complete: (p.row == height).then(|| std::mem::take(&mut p.rgb)),
        })
    }
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len() as f32
}

fn estimate_snr(samples: &[f32], hz: f32) -> f32 {
    // Sync rarely covers an integer number of cycles. Fit both quadratures
    // by least squares so their cross term does not bias the residual.
    let (mut ss, mut cc, mut sc, mut ys, mut yc, mut power) = (0., 0., 0., 0., 0., 0.);
    for (i, &v) in samples.iter().enumerate() {
        let (s, c) = (TAU * hz * i as f32 / 12000.).sin_cos();
        ss += s * s;
        cc += c * c;
        sc += s * c;
        ys += v * s;
        yc += v * c;
        power += v * v;
    }
    let signal = (ys * ys * cc + yc * yc * ss - 2. * ys * yc * sc) / (ss * cc - sc * sc);
    (10. * (signal / (power - signal).max(power * 1e-5)).log10()).clamp(-30., 50.)
}

fn yuv(rgb: &mut Vec<u8>, y: &[f32], cr: &[f32], cb: &[f32]) {
    for ((&y, &r), &b) in y.iter().zip(cr).zip(cb) {
        let (r, b) = (r - 128., b - 128.);
        rgb.extend([
            (y + 1.402 * r) as u8,
            (y - 0.714136 * r - 0.344136 * b) as u8,
            (y + 1.772 * b) as u8,
        ]);
    }
}
