//! Receive-only IC-7760 RF deck. Icom I/Q Output Reference Guide, pp. 3–8.
use num_complex::Complex32;
use std::{
    io::Write,
    time::{Duration, Instant},
};

#[cfg(any(windows, target_os = "macos"))]
mod d3xx;
mod usb;

type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;
pub const RATE: u32 = 1_920_000;
pub const BLOCK_BYTES: usize = 65536;
const PRODUCT: &str = "IC-7760 SuperSpeed-FIFO Bridge";
const CMD: u8 = 0x02;
const ACK: u8 = 0x82;
const IQ: u8 = 0x84;
const TIMEOUT_MS: u32 = 1000;

trait Transport: Send {
    fn write(&mut self, frame: &[u8]) -> Result<()>;
    fn read(&mut self, endpoint: u8, length: usize) -> Result<Vec<u8>>;
}

#[derive(Debug, Clone, Copy)]
enum Command {
    Status,
    Main,
    Off,
}

impl Command {
    fn frame(self) -> Vec<u8> {
        let mut bytes = vec![0xfe, 0xfe, 0xb2, 0xe0, 0x1a, 0x0b];
        match self {
            Self::Status => (),
            Self::Main => bytes.push(1),
            Self::Off => bytes.push(0),
        }
        bytes.push(0xfd);
        bytes.resize(bytes.len().next_multiple_of(4), 0xff);
        bytes
    }
}

pub struct Receiver {
    io: Box<dyn Transport>,
    active: bool,
}

impl Receiver {
    pub fn open(out: &mut dyn Write) -> Result<Self> {
        Self::start(usb::open(out)?)
    }

    fn start(io: Box<dyn Transport>) -> Result<Self> {
        let mut rx = Self { io, active: false };
        rx.command(Command::Status)?;
        rx.active = true;
        if let Err(error) = rx.command(Command::Main) {
            return Err(rx.cleanup_error(error));
        }
        Ok(rx)
    }

    fn command(&mut self, command: Command) -> Result<()> {
        let frame = command.frame();
        self.io
            .write(&frame)
            .map_err(|e| format!("{command:?} OUT 0x02 {frame:02X?}: {e}"))?;
        let ack = self
            .io
            .read(ACK, 8)
            .map_err(|e| format!("{command:?} ACK 0x82: {e}"))?;
        match (command, ack.as_slice()) {
            (Command::Status, [0xfe, 0xfe, 0xe0, 0xb2, 0x1a, 0x0b, 0, 0xfd])
            | (Command::Main | Command::Off, [0xfe, 0xfe, 0xe0, 0xb2, 0xfb, 0xfd, 0xff, 0xff]) => {
                Ok(())
            }
            (Command::Status, [0xfe, 0xfe, 0xe0, 0xb2, 0x1a, 0x0b, 1 | 2, 0xfd]) => Err(
                "I/Q already active. Stop the other receiver first. No settings changed.".into(),
            ),
            (_, [0xfe, 0xfe, 0xe0, 0xb2, 0xfa, 0xfd, 0xff, 0xff]) => {
                Err(format!("IC-7760 rejected {command:?} (FA)").into())
            }
            _ => Err(format!("unexpected {command:?} ACK 0x82: {ack:02X?}").into()),
        }
    }

    pub fn read(&mut self) -> Result<Vec<Complex32>> {
        if !self.active {
            return Err("I/Q is stopped".into());
        }
        let result = self.io.read(IQ, BLOCK_BYTES).and_then(|b| samples(&b));
        result.map_err(|e| self.cleanup_error(format!("IC-7760 I/Q IN 0x84: {e}").into()))
    }

    fn cleanup_error(&mut self, error: crate::Error) -> crate::Error {
        match self.stop() {
            Ok(()) => error,
            Err(stop) => format!("{error}. {stop}").into(),
        }
    }

    pub fn stop(&mut self) -> Result<()> {
        if std::mem::take(&mut self.active) {
            self.command(Command::Off)
                .map_err(|e| format!("could not confirm I/Q off: {e}"))?;
        }
        Ok(())
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn samples(bytes: &[u8]) -> Result<Vec<Complex32>> {
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(format!("invalid I/Q byte count {}", bytes.len()).into());
    }
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| {
            Complex32::new(
                i16::from_le_bytes([b[0], b[1]]) as f32,
                i16::from_le_bytes([b[2], b[3]]) as f32,
            ) / 32768.0
        })
        .collect())
}

pub fn probe(out: &mut dyn Write, cancelled: impl Fn() -> bool) -> Result<()> {
    const N: usize = 4096;
    let mut fft = Vec::with_capacity(N);
    let mut count = 0u64;
    let (mut i, mut q, mut power) = (0., 0., 0.);
    let mut rx = Receiver::open(out)?;
    writeln!(
        out,
        "Main I/Q on (ACK). Reading 0x84 for 5 s at {RATE} samples/s..."
    )?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) && !cancelled() {
        let block = rx.read()?;
        fft.extend(block.iter().take(N - fft.len()).copied());
        count += block.len() as u64;
        for s in block {
            i += f64::from(s.re);
            q += f64::from(s.im);
            power += f64::from(s.norm_sqr());
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    rx.stop()?;
    writeln!(out, "I/Q off (ACK).")?;
    if count == 0 {
        return Err("no samples received".into());
    }
    let n = count as f64;
    writeln!(
        out,
        "{count} samples in {elapsed:.3} s, {:.0} bytes/s (expected 7680000), RMS {:.7}, DC I {:+.7} Q {:+.7}",
        4. * n / elapsed,
        (power / n).sqrt(),
        i / n,
        q / n
    )?;
    if fft.len() == N {
        rustfft::FftPlanner::new()
            .plan_fft_forward(N)
            .process(&mut fft);
        let bin = (0..N)
            .max_by(|&a, &b| fft[a].norm_sqr().total_cmp(&fft[b].norm_sqr()))
            .unwrap();
        let signed = (bin + N / 2) % N;
        let offset = (signed as f64 - (N / 2) as f64) * RATE as f64 / N as f64;
        writeln!(out, "Peak FFT bin {bin}/{N} ({offset:+.1} Hz from centre)")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn frames_and_samples() {
        assert_eq!(
            Command::Status.frame(),
            [0xfe, 0xfe, 0xb2, 0xe0, 0x1a, 0x0b, 0xfd, 0xff]
        );
        assert_eq!(
            Command::Main.frame(),
            [0xfe, 0xfe, 0xb2, 0xe0, 0x1a, 0x0b, 1, 0xfd]
        );
        assert_eq!(
            Command::Off.frame(),
            [0xfe, 0xfe, 0xb2, 0xe0, 0x1a, 0x0b, 0, 0xfd]
        );
        assert_eq!(
            samples(&[0, 0x80, 0xff, 0x7f, 1, 0, 0, 0xc0]).unwrap(),
            [
                Complex32::new(-1., 32767. / 32768.),
                Complex32::new(1. / 32768., -0.5)
            ]
        );
        assert!(samples(&[0; 3]).is_err());
    }

    struct Fake(Arc<Mutex<Vec<Vec<u8>>>>);
    impl Transport for Fake {
        fn write(&mut self, bytes: &[u8]) -> Result<()> {
            self.0.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }
        fn read(&mut self, ep: u8, length: usize) -> Result<Vec<u8>> {
            let mut log = self.0.lock().unwrap();
            log.push(vec![ep]);
            if ep == IQ {
                return Err("unplugged".into());
            }
            assert_eq!(length, 8);
            if log.len() == 2 {
                Ok(vec![0xfe, 0xfe, 0xe0, 0xb2, 0x1a, 0x0b, 0, 0xfd])
            } else {
                Ok(vec![0xfe, 0xfe, 0xe0, 0xb2, 0xfb, 0xfd, 0xff, 0xff])
            }
        }
    }

    #[test]
    fn waits_for_ack_and_stops_once_even_on_read_error() {
        for disconnect in [true, false] {
            let log = Arc::default();
            let mut rx = Receiver::start(Box::new(Fake(Arc::clone(&log)))).unwrap();
            let mut expected = vec![
                Command::Status.frame(),
                vec![ACK],
                Command::Main.frame(),
                vec![ACK],
            ];
            if disconnect {
                assert!(rx.read().is_err());
                expected.push(vec![IQ]);
            }
            drop(rx);
            expected.extend([Command::Off.frame(), vec![ACK]]);
            assert_eq!(*log.lock().unwrap(), expected);
        }
    }
}
