//! Flex VITA-49 IF data and extended discovery packets.
use crate::{Result, source::validate_iq_sample};
use num_complex::Complex32;

pub(super) const INVALID: &str = "Invalid SmartSDR packet. Check the DAX stream and sample rate.";
pub(super) const AUDIO: u16 = 0x03e3;
pub(super) const DISCOVERY: u16 = 0xffff;

pub(super) struct Packet<'a> {
    pub id: u32,
    pub count: u8,
    pub class: u16,
    pub payload: &'a [u8],
}

impl<'a> Packet<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < 16 {
            return Err(INVALID.into());
        }
        let word = |i| u32::from_be_bytes(bytes[i..i + 4].try_into().unwrap());
        let header = word(0);
        let class = word(12) as u16;
        let kind = if class == DISCOVERY { 3 } else { 1 };
        if header >> 28 != kind
            || header & 0x08000000 == 0
            || (header & 0xffff) as usize * 4 != bytes.len()
            || word(8) != 0x1c2d
            || word(12) >> 16 != 0x534c
        {
            return Err(INVALID.into());
        }
        let start =
            16 + 4 * usize::from(header & 0xc00000 != 0) + 8 * usize::from(header & 0x300000 != 0);
        let end = bytes.len() - 4 * usize::from(header & 0x04000000 != 0);
        if start >= end {
            return Err(INVALID.into());
        }
        Ok(Self {
            id: word(4),
            count: bytes[1] & 15,
            class,
            payload: &bytes[start..end],
        })
    }

    pub fn samples(&self, audio: bool, rate: u32) -> Result<Vec<Complex32>> {
        let expected = if audio {
            AUDIO
        } else {
            match rate {
                24000 => 0x02e3,
                48000 => 0x02e4,
                96000 => 0x02e5,
                192000 => 0x02e6,
                _ => return Err(INVALID.into()),
            }
        };
        let (pairs, remainder) = self.payload.as_chunks::<8>();
        if self.class != expected || !remainder.is_empty() {
            return Err(INVALID.into());
        }
        pairs
            .iter()
            .map(|pair| {
                // IQ floats are little-endian in ADC units. Stereo AF uses network byte order.
                let decode = |bytes: &[u8]| {
                    let bits = bytes.try_into().unwrap();
                    if audio {
                        f32::from_be_bytes(bits)
                    } else {
                        f32::from_le_bytes(bits) / 32768.0
                    }
                };
                let sample = Complex32::new(decode(&pair[..4]), decode(&pair[4..]));
                validate_iq_sample(&sample).map_err(|_| INVALID)?;
                Ok(if audio {
                    Complex32::new((sample.re + sample.im) * 0.5, 0.0)
                } else {
                    sample
                })
            })
            .collect()
    }
}

pub(super) fn encode(id: u32, count: u8, samples: &[f32]) -> Result<Vec<u8>> {
    if samples.is_empty() || samples.len() > 128 {
        return Err(INVALID.into());
    }
    let mut data = Vec::with_capacity(28 + samples.len() * 8);
    let header = 0x18d00000 | (u32::from(count & 15) << 16) | (7 + 2 * samples.len() as u32);
    for word in [header, id, 0x1c2d, 0x534c0000 | u32::from(AUDIO), 0, 0, 0] {
        data.extend(word.to_be_bytes());
    }
    for &value in samples {
        if !(-1.0..=1.0).contains(&value) {
            return Err(INVALID.into());
        }
        data.extend(value.to_be_bytes());
        data.extend(value.to_be_bytes());
    }
    Ok(data)
}
