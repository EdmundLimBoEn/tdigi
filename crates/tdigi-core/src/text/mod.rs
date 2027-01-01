//! Persistent tuned text receivers sharing the capture sample clock.
mod olivia;
use olivia::Olivia;
mod psk;
pub(crate) mod rtty;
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
    Olivia(Box<Olivia>),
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
            Mode::Olivia => Receiver::Olivia(Box::new(Olivia::new(8)?)),
            Mode::Olivia8Narrow => Receiver::Olivia(Box::new(Olivia::profile(8, 250)?)),
            Mode::Olivia32 => Receiver::Olivia(Box::new(Olivia::profile(32, 1000)?)),
            Mode::Olivia16 => Receiver::Olivia(Box::new(Olivia::new(16)?)),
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
            let text = match &mut self.receiver {
                Receiver::Rtty(rx) => rx.push(sample).map(|ch| ch.to_string()),
                Receiver::Psk31(rx) => rx.push(sample).map(|ch| ch.to_string()),
                Receiver::Olivia(rx) => rx.push(sample)?,
            };
            if let Some(text) = text {
                events.push(TextEvent {
                    utc: self.anchor
                        + Duration::nanoseconds(
                            (i128::from(self.next) * 1_000_000_000 / i128::from(AUDIO_RATE_HZ))
                                as i64,
                        ),
                    audio_hz: 1500,
                    fragment_index: self.fragment_index,
                    text,
                });
                self.fragment_index += 1;
            }
            self.next += 1;
        }
        Ok(events)
    }
}
