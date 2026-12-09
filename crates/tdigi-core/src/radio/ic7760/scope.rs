//! IC-7760 display-scope waveform assembly, not an I/Q sample stream.
//! Icom CI-V guide p. 23: <https://www.icomeurope.com/wp-content/uploads/2025/01/IC-7760_ENG_CI-V_0.pdf>.
use crate::{Result, civ::Frame};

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
        if data.len() < 3 || data[0] > 1 {
            return Err("invalid IC-7760 scope frame".into());
        }
        let band = data[0];
        let state = &mut self.bands[band as usize];
        let current = decimal(data[1]).ok_or("invalid scope division")?;
        let total = decimal(data[2]).ok_or("invalid scope division count")?;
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
}
