//! Persistent tuned text receivers sharing the capture sample clock.
mod psk;
mod rtty;
use psk::Psk31;
pub use rtty::Rtty;

use crate::{
    Result,
    decoder::Mode,
    slice::{AUDIO_RATE_HZ, AudioBlock},
};
use time::{Duration, OffsetDateTime};

#[derive(Debug, Clone, PartialEq)]
pub struct TextEvent {
    pub utc: OffsetDateTime,
    pub audio_hz: u32,
    pub fragment_index: u64,
    pub text: String,
}

enum Receiver {
    Rtty(Box<Rtty>),
    Psk31(Box<Psk31>),
}

pub struct TextDecoder {
    receiver: Receiver,
    anchor: OffsetDateTime,
    next: u64,
    fragment_index: u64,
}

impl TextDecoder {
    pub fn new(mode: Mode, anchor: OffsetDateTime) -> Result<Self> {
        let receiver = match mode {
            Mode::Rtty => Receiver::Rtty(Box::default()),
            Mode::Psk31 => Receiver::Psk31(Box::default()),
            _ => return Err("not a streaming text mode".into()),
        };
        Ok(Self {
            receiver,
            anchor,
            next: 0,
            fragment_index: 0,
        })
    }

    pub fn push(&mut self, block: AudioBlock) -> Result<Vec<TextEvent>> {
        if block.rate_hz != AUDIO_RATE_HZ || block.first_index != self.next {
            return Err("text receiver requires contiguous 12 kHz audio".into());
        }
        let mut events = Vec::new();
        for sample in block.mono {
            let ch = match &mut self.receiver {
                Receiver::Rtty(rx) => rx.push(sample),
                Receiver::Psk31(rx) => rx.push(sample),
            };
            if let Some(ch) = ch {
                events.push(TextEvent {
                    utc: self.anchor
                        + Duration::nanoseconds(
                            (i128::from(self.next) * 1_000_000_000 / i128::from(AUDIO_RATE_HZ))
                                as i64,
                        ),
                    audio_hz: 1500,
                    fragment_index: self.fragment_index,
                    text: ch.to_string(),
                });
                self.fragment_index += 1;
            }
            self.next += 1;
        }
        Ok(events)
    }
}
