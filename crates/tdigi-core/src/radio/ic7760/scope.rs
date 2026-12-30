//! IC-7760 display-scope waveform assembly, not an I/Q sample stream.
//! Icom CI-V guide p. 23: <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
use super::{Ic7760, SharedRadio, Transport};
use crate::{
    Result,
    civ::{self, Frame},
    radio::interfaces::ReceiverId,
};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeLine {
    pub receiver: u8,
    pub header: [u8; 15],
    pub amplitudes: Vec<u8>,
}

#[derive(Default)]
struct Pending {
    header: Option<[u8; 15]>,
    next: u8,
    amplitudes: Vec<u8>,
}

#[derive(Default)]
pub struct ScopeAssembler {
    bands: [Pending; 2],
}

fn decimal(byte: u8) -> Option<u8> {
    let hi = byte >> 4;
    let lo = byte & 15;
    (hi < 10 && lo < 10).then_some(hi * 10 + lo)
}

impl ScopeAssembler {
    pub fn push(&mut self, frame: &Frame) -> Result<Option<ScopeLine>> {
        let Some(data) = frame.body.strip_prefix(&[0x27, 0x00]) else {
            return Ok(None);
        };
        if data.is_empty() || data[0] > 1 {
            self.bands = Default::default();
            return Err("invalid IC-7760 scope tag".into());
        }
        let band = data[0];
        let state = &mut self.bands[band as usize];
        let (Some(current), Some(total)) = (
            data.get(1).copied().and_then(decimal),
            data.get(2).copied().and_then(decimal),
        ) else {
            *state = Pending::default();
            return Err("invalid IC-7760 scope frame".into());
        };
        if current == 1 {
            *state = Pending::default();
            if !matches!(total, 1 | 15) || data.len() < 15 || data[3] > 3 || data[14] > 1 {
                return Err("invalid scope header".into());
            }
            let header: [u8; 15] = data[..15].try_into()?;
            if data[14] == 1 {
                return Ok(None);
            }
            if total == 1 {
                let samples = &data[15..];
                if samples.len() != 689 || samples.iter().any(|&value| value > 200) {
                    return Err("invalid scope waveform".into());
                }
                return Ok(Some(ScopeLine {
                    receiver: band,
                    header,
                    amplitudes: samples.to_vec(),
                }));
            }
            if data.len() != 15 {
                return Err("invalid multipart scope header".into());
            }
            state.header = Some(header);
            state.next = 2;
            return Ok(None);
        }
        let expected_len = if current == 15 { 39 } else { 50 };
        if total != 15
            || !(2..=15).contains(&current)
            || state.header.is_none()
            || current != state.next
            || data.len() != expected_len + 3
            || data[3..].iter().any(|&value| value > 200)
        {
            *state = Pending::default();
            return Err("missing or invalid scope division".into());
        }
        state.amplitudes.extend_from_slice(&data[3..]);
        state.next += 1;
        if current == 15 {
            let header = state.header.take().ok_or("scope header missing")?;
            let amplitudes = std::mem::take(&mut state.amplitudes);
            state.next = 0;
            return Ok(Some(ScopeLine {
                receiver: band,
                header,
                amplitudes,
            }));
        }
        Ok(None)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScopeMode {
    Center,
    Fixed,
    ScrollC,
    ScrollF,
}

fn mode(bytes: &[u8]) -> Result<ScopeMode> {
    match bytes {
        [0] => Ok(ScopeMode::Center),
        [1] => Ok(ScopeMode::Fixed),
        [2] => Ok(ScopeMode::ScrollC),
        [3] => Ok(ScopeMode::ScrollF),
        _ => Err("Invalid IC-7760 scope mode".into()),
    }
}

fn span(bytes: &[u8]) -> Result<i64> {
    match civ::decode_frequency(bytes)? {
        hz @ (2500 | 5000 | 10000 | 25000 | 50000 | 100000 | 250000 | 500000) => Ok(hz as i64),
        _ => Err("Invalid IC-7760 scope span".into()),
    }
}

fn edges(bytes: &[u8]) -> Result<(i64, i64)> {
    let [lo @ .., a, b, c, d, e] = bytes else {
        return Err("Invalid IC-7760 scope edges".into());
    };
    let mut lower: [u8; 5] = lo.try_into()?;
    let negative = lower[4] == 0xf0;
    if negative {
        lower[4] = 0;
    }
    let low = civ::decode_frequency(&lower)? as i64 * if negative { -1 } else { 1 };
    let high = civ::decode_frequency(&[*a, *b, *c, *d, *e])? as i64;
    if low >= high || low < -500_000 || high > 60_500_000 {
        return Err("Invalid IC-7760 scope edges".into());
    }
    Ok((low, high))
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
pub struct ScopeRow {
    pub receiver: u8,
    pub mode: ScopeMode,
    pub low_hz: i64,
    pub high_hz: i64,
    pub amplitudes: Vec<u8>,
}

impl ScopeLine {
    pub fn into_row(self) -> Result<ScopeRow> {
        let mode = mode(&self.header[3..4])?;
        // Only Center sends a centre and a ± span. Both scroll modes send edges.
        let (low_hz, high_hz) = if mode == ScopeMode::Center {
            let center = super::decode_frequency(&self.header[4..9])? as i64;
            let half = span(&self.header[9..14])?;
            (center - half, center + half)
        } else {
            edges(&self.header[4..14])?
        };
        Ok(ScopeRow {
            receiver: self.receiver,
            mode,
            low_hz,
            high_hz,
            amplitudes: self.amplitudes,
        })
    }
}

fn fixed_range(dial: u64) -> u8 {
    // Table 27 1E uses packed decimal range numbers, independent of Main/Sub.
    let boundaries = [
        1_600_000, 2_000_000, 6_000_000, 8_000_000, 11_000_000, 15_000_000, 20_000_000, 22_000_000,
        26_000_000, 30_000_000, 45_000_000,
    ];
    let n = boundaries.partition_point(|&hz| hz <= dial) as u8 + 1;
    (n / 10) << 4 | (n % 10)
}

impl<T: Transport> Ic7760<T> {
    fn scope_switch(&mut self, command: u8) -> Result<bool> {
        self.bus
            .read_checked(&[0x27, command], |bytes| match bytes {
                [0] => Ok(false),
                [1] => Ok(true),
                _ => Err("Invalid IC-7760 scope switch".into()),
            })
    }

    pub fn scope_settings(&mut self, receiver: &ReceiverId) -> Result<(ScopeMode, i64, i64)> {
        let band = super::receiver_byte(receiver)?;
        let mode = self.bus.read_checked(&[0x27, 0x14, band], mode)?;
        let dial = self.frequency(receiver)?;
        let (low, high) = match mode {
            ScopeMode::Center | ScopeMode::ScrollC => {
                let half = self.bus.read_checked(&[0x27, 0x15, band], span)?;
                (dial as i64 - half, dial as i64 + half)
            }
            ScopeMode::Fixed | ScopeMode::ScrollF => {
                let edge = self
                    .bus
                    .read_checked(&[0x27, 0x16, band], |bytes| match bytes {
                        &[edge @ 1..=4] => Ok(edge),
                        _ => Err("Invalid IC-7760 scope edge number".into()),
                    })?;
                self.bus
                    .read_checked(&[0x27, 0x1e, fixed_range(dial), edge], edges)?
            }
        };
        Ok((mode, low, high))
    }
}

/// Own the changes made to the two independent switches, including partial startup.
pub struct ScopeStream<T: Transport> {
    radio: SharedRadio<T>,
    restore: Vec<u8>,
    assembler: ScopeAssembler,
}

impl<T: Transport> ScopeStream<T> {
    pub fn start(radio: SharedRadio<T>, receiver: &ReceiverId) -> Result<Self> {
        let mut stream = Self {
            radio,
            restore: Vec::new(),
            assembler: ScopeAssembler::default(),
        };
        stream.radio.with_radio(|radio| {
            let scope = radio.scope_switch(0x10)?;
            let output = radio.scope_switch(0x11)?;
            // Check the configured range before streaming. Each complete sweep's
            // header is authoritative even when the operator changes the span.
            radio.scope_settings(receiver)?;
            for (command, on) in [(0x10, scope), (0x11, output)] {
                if !on {
                    stream.restore.push(command);
                    radio.bus.set(&[0x27, command, 1])?;
                }
            }
            Ok(())
        })?;
        Ok(stream)
    }

    pub fn next_row(&mut self, deadline: Instant) -> Result<Option<ScopeRow>> {
        self.read_until(deadline, true)
    }

    fn read_until(&mut self, deadline: Instant, wait: bool) -> Result<Option<ScopeRow>> {
        self.radio.with_radio(|radio| {
            while Instant::now() < deadline {
                let frame = if let Some(frame) = radio.next_broadcast() {
                    frame
                } else {
                    if !wait && radio.bus.transport.buffered_bytes()? == 0 {
                        break;
                    }
                    let Some(frame) = radio.poll_broadcast(deadline)? else {
                        break;
                    };
                    frame
                };
                if frame.from != radio.bus.address
                    || !matches!(frame.to, civ::BROADCAST | civ::DEFAULT_CONTROLLER)
                {
                    continue;
                }
                // A damaged sweep is disposable. Resume at the next header.
                if let Ok(Some(line)) = self.assembler.push(&frame)
                    && let Ok(row) = line.into_row()
                {
                    return Ok(Some(row));
                }
            }
            Ok(None)
        })
    }

    pub fn restore(&mut self) -> Result<()> {
        self.radio.with_radio(|radio| {
            let mut result = Ok(());
            while let Some(command) = self.restore.pop() {
                let off = [0x27, command, 0];
                let sent = radio.bus.set(&off);
                if sent.is_err() && !radio.bus.is_ready() {
                    // No further exchanges are safe after a timeout. Only send
                    // the idempotent cleanup, never consume an ambiguous ACK.
                    let frame = Frame {
                        to: radio.bus.address,
                        from: civ::DEFAULT_CONTROLLER,
                        body: off.to_vec(),
                    };
                    let _ = radio.bus.transport.write_frame(
                        &frame.encode()?,
                        Instant::now() + Duration::from_millis(200),
                    );
                }
                result = result.and(sent);
            }
            result
        })
    }
}

impl<T: Transport> Drop for ScopeStream<T> {
    fn drop(&mut self) {
        if !self.restore.is_empty()
            && let Err(error) = self.restore()
        {
            eprintln!("Could not confirm IC-7760 scope restoration: {error}");
        }
    }
}

#[derive(Default)]
struct DisplayState {
    revision: u64,
    edges: Option<(i64, i64)>,
    updated: Option<Instant>,
    latest: Option<(u64, ScopeRow)>,
    tune: Option<u64>,
}

/// A single replaceable sweep and a single pending click. Only the capture
/// owner accesses the CI-V bus or changes the audio clock.
#[derive(Clone, Default)]
pub struct ScopeDisplay(std::sync::Arc<std::sync::Mutex<DisplayState>>);

impl ScopeDisplay {
    pub fn take_row(&self, dial_hz: u64) -> Option<(u64, ScopeRow)> {
        let mut state = self.0.lock().unwrap();
        if state.latest.as_ref()?.0 != dial_hz {
            return None;
        }
        let (_, row) = state.latest.take()?;
        Some((state.revision, row))
    }

    pub fn request_tune(&self, revision: u64, hz: u64) -> Result<()> {
        super::receive_frequency(hz)?;
        let mut state = self.0.lock().unwrap();
        if revision != state.revision
            || state.tune.is_some()
            || !state
                .updated
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
            || !state
                .edges
                .is_some_and(|(low, high)| (low..=high).contains(&(hz as i64)))
        {
            return Err("Scope changed. Click the current waterfall again.".into());
        }
        state.tune = Some(hz);
        Ok(())
    }

    #[cfg(any(feature = "audio-input", test))]
    fn publish(&self, dial: u64, row: ScopeRow) {
        let mut state = self.0.lock().unwrap();
        let edges = Some((row.low_hz, row.high_hz));
        if state.edges != edges {
            state.revision += 1;
            state.edges = edges;
            state.tune = None;
        }
        state.updated = Some(Instant::now());
        state.latest = Some((dial, row));
    }
}

#[cfg(feature = "audio-input")]
pub(in crate::radio) struct AudioScope {
    pub display: ScopeDisplay,
    pub stream: ScopeStream<super::SerialTransport>,
    pub cancel: crate::Cancel,
}

#[cfg(feature = "audio-input")]
impl AudioScope {
    pub fn poll(&mut self, receiver: &ReceiverId, dial: u64) -> Result<Option<u64>> {
        let band = super::receiver_byte(receiver)?;
        let deadline = Instant::now() + Duration::from_millis(3);
        while let Some(row) = self.stream.read_until(deadline, false)? {
            if row.receiver == band {
                self.display.publish(dial, row);
            }
        }
        let target = {
            let mut state = self.display.0.lock().unwrap();
            let Some(hz) = state.tune.take() else {
                return Ok(None);
            };
            state.latest = None;
            state.edges = None;
            hz
        };
        if self.cancel.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        self.stream.radio.with_radio(|radio| {
            super::verify_audio_receiver(&radio.read_mode(receiver)?, dial)?;
            if self.cancel.is_cancelled() {
                return Err(crate::Cancelled.into());
            }
            radio.set_frequency_for(receiver, target)?;
            super::verify_audio_receiver(&radio.read_mode(receiver)?, target)?;
            // Never tag pre-tune sweeps with the new audio epoch.
            while radio.next_broadcast().is_some() {}
            Ok(())
        })?;
        self.stream.assembler = ScopeAssembler::default();
        Ok(Some(target))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(data: &[u8]) -> Frame {
        Frame {
            to: 0xe0,
            from: 0xb2,
            body: [vec![0x27, 0x00], data.to_vec()].concat(),
        }
    }
    #[test]
    fn assembles_interleaved_receivers_and_rejects_missing_parts() {
        let mut parser = ScopeAssembler::default();
        for band in 0..=1 {
            let mut header = [0; 15];
            header[..3].copy_from_slice(&[band, 1, 0x15]);
            assert_eq!(parser.push(&frame(&header)).unwrap(), None);
        }
        for part in 2..=15 {
            let bcd = ((part / 10) << 4) | (part % 10);
            for band in 0..=1 {
                let mut data = vec![band, bcd, 0x15];
                data.extend(std::iter::repeat_n(
                    band + part,
                    if part == 15 { 39 } else { 50 },
                ));
                let result = parser.push(&frame(&data)).unwrap();
                if part == 15 {
                    let line = result.unwrap();
                    assert_eq!(line.receiver, band);
                    assert_eq!(line.amplitudes.len(), 689);
                    assert_eq!(line.amplitudes[0], band + 2);
                } else {
                    assert!(result.is_none());
                }
            }
        }
        let mut header = [0; 15];
        header[..3].copy_from_slice(&[0, 1, 0x15]);
        parser.push(&frame(&header)).unwrap();
        assert!(parser.push(&frame(&[0, 3, 0x15])).is_err());
        let mut late = vec![0, 2, 0x15];
        late.extend([3; 50]);
        assert!(parser.push(&frame(&late)).is_err());
    }

    const CENTER: [u8; 15] = [
        0, 1, 0x15, 0, 0x00, 0x40, 0x07, 0x14, 0, 0, 0x50, 0x02, 0, 0, 0,
    ];
    const FIXED: [u8; 15] = [1, 1, 0x15, 1, 0, 0, 0, 0x07, 0, 0, 0, 0x10, 0x07, 0, 0];

    fn waveform(header: [u8; 15]) -> Vec<Vec<u8>> {
        let mut frames = vec![[&[0xfe, 0xfe, 0xe0, 0xb2, 0x27, 0][..], &header, &[0xfd]].concat()];
        for index in [2, 3, 4, 5, 6, 7, 8, 9, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15] {
            let mut bytes = vec![0xfe, 0xfe, 0xe0, 0xb2, 0x27, 0, header[0], index, 0x15];
            bytes.extend(std::iter::repeat_n(
                index,
                if index == 0x15 { 39 } else { 50 },
            ));
            bytes.push(0xfd);
            frames.push(bytes);
        }
        frames
    }

    fn parse(bytes: &[u8]) -> Frame {
        let mut parser = civ::Parser::default();
        let Some(civ::Parsed::Frame(frame)) = bytes.iter().find_map(|b| parser.push(*b)) else {
            panic!("missing frame")
        };
        frame
    }

    #[test]
    fn usb_center_span_and_sub_fixed_edges_follow_the_wire() {
        for (header, expected) in [
            (CENTER, (14_049_000, 14_099_000)),
            (FIXED, (7_000_000, 7_100_000)),
        ] {
            let mut parser = ScopeAssembler::default();
            let mut bytes = waveform(header);
            bytes[1][9] = 0;
            bytes[14][47] = 0xc8;
            let mut rows = bytes
                .iter()
                .filter_map(|frame| parser.push(&parse(frame)).unwrap());
            let row = rows.next().unwrap().into_row().unwrap();
            assert!(rows.next().is_none());
            assert_eq!((row.low_hz, row.high_hz), expected);
            assert_eq!(row.receiver, header[0]);
            assert_eq!(row.amplitudes.len(), 689);
            assert_eq!(row.amplitudes[0], 0);
            assert_eq!(row.amplitudes[400], 0x10);
            assert_eq!(row.amplitudes[688], 200);
        }
    }

    #[test]
    fn damaged_sweep_never_splices_into_a_later_sweep() {
        for bad in [0, 1, 2, 3, 4] {
            let mut frames = waveform(CENTER);
            match bad {
                0 => {
                    frames.remove(3);
                }
                1 => frames.insert(3, frames[2].clone()),
                2 => frames[2][9] = 201,
                3 => {
                    let mut corrupt = frames[2].clone();
                    corrupt[7] = 0xfa;
                    frames.insert(2, corrupt);
                }
                _ => frames[0][20] = 1,
            }
            let mut parser = ScopeAssembler::default();
            for bytes in frames {
                assert!(parser.push(&parse(&bytes)).ok().flatten().is_none());
            }
            assert_eq!(
                waveform(CENTER)
                    .iter()
                    .filter_map(|bytes| parser.push(&parse(bytes)).unwrap())
                    .count(),
                1
            );
        }
    }

    #[test]
    fn rejects_stale_clicks_and_out_of_view_tuning() {
        let display = ScopeDisplay::default();
        display.publish(
            14_074_000,
            ScopeRow {
                receiver: 0,
                mode: ScopeMode::Fixed,
                low_hz: 14_000_000,
                high_hz: 14_100_000,
                amplitudes: vec![0; 689],
            },
        );
        assert!(display.take_row(7_074_000).is_none());
        let (revision, _) = display.take_row(14_074_000).unwrap();
        assert!(display.request_tune(revision - 1, 14_050_000).is_err());
        assert!(display.request_tune(revision, 14_101_000).is_err());
        display.request_tune(revision, 14_050_000).unwrap();
        assert!(display.request_tune(revision, 14_060_000).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn serial_scope_restores_only_changed_switches_and_never_keys() {
        use serialport::SerialPort;
        use std::io::{Read, Write};
        for (scope, output) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let (mut master, mut slave) = serialport::TTYPort::pair().unwrap();
            slave.set_exclusive(false).unwrap();
            master.set_timeout(Duration::from_secs(3)).unwrap();
            let serial =
                super::super::SerialTransport::open_scope(&slave.name().unwrap(), 19_200).unwrap();
            let (done, release) = std::sync::mpsc::channel();
            let server = std::thread::spawn(move || {
                let exchange = |port: &mut serialport::TTYPort, command: &[u8], reply: &[u8]| {
                    let mut buf = vec![0; command.len() + 5];
                    port.read_exact(&mut buf).unwrap();
                    assert_eq!(
                        buf,
                        [&[0xfe, 0xfe, 0xb2, 0xe0][..], command, &[0xfd]].concat()
                    );
                    port.write_all(&[&[0xfe, 0xfe, 0xe0, 0xb2][..], reply, &[0xfd]].concat())
                        .unwrap();
                };
                exchange(&mut master, &[0x27, 0x10], &[0x27, 0x10, scope]);
                exchange(&mut master, &[0x27, 0x11], &[0x27, 0x11, output]);
                exchange(&mut master, &[0x27, 0x14, 1], &[0x27, 0x14, 1, 1]);
                exchange(&mut master, &[0x25, 1], &[0x25, 1, 0, 0x40, 7, 7, 0]);
                exchange(&mut master, &[0x27, 0x16, 1], &[0x27, 0x16, 1, 2]);
                exchange(
                    &mut master,
                    &[0x27, 0x1e, 4, 2],
                    &[0x27, 0x1e, 4, 2, 0, 0, 0, 7, 0, 0, 0, 0x10, 7, 0],
                );
                if scope == 0 {
                    exchange(&mut master, &[0x27, 0x10, 1], &[0xfb]);
                }
                if output == 0 {
                    exchange(&mut master, &[0x27, 0x11, 1], &[0xfb]);
                }
                master.write_all(&waveform(FIXED).concat()).unwrap();
                if output == 0 {
                    exchange(&mut master, &[0x27, 0x11, 0], &[0xfb]);
                }
                if scope == 0 {
                    exchange(&mut master, &[0x27, 0x10, 0], &[0xfb]);
                }
                release.recv_timeout(Duration::from_secs(3)).unwrap();
                assert_eq!(master.bytes_to_read().unwrap(), 0);
            });
            let radio = SharedRadio::new(Ic7760::new(serial, 0xb2));
            let mut stream = ScopeStream::start(radio, &ReceiverId("sub".into())).unwrap();
            let row = stream
                .next_row(Instant::now() + Duration::from_secs(2))
                .unwrap()
                .unwrap();
            assert_eq!(
                (row.receiver, row.low_hz, row.high_hz),
                (1, 7_000_000, 7_100_000)
            );
            drop(stream);
            done.send(()).unwrap();
            server.join().unwrap();
        }
    }
}
