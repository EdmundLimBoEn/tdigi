//! Separate receive, control and sample-output interfaces.
use crate::{Cancel, Result, source::IqSource};
use num_complex::Complex32;

/// An ID is scoped to a single radio and must remain stable while it is open.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReceiverId(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiverDescriptor {
    pub id: ReceiverId,
    pub rx_iq: bool,
    pub rx_audio: bool,
}

/// Each opened stream is owned by one receiver session. Drivers must reject
/// combinations their hardware cannot run concurrently instead of assuming
/// that all advertised receivers can stream at once.
pub trait ReceiverBank: Send {
    fn receivers(&self) -> Vec<ReceiverDescriptor>;
    fn open_iq(&mut self, receiver: &ReceiverId, cancel: &Cancel) -> Result<Box<dyn IqSource>>;
    fn open_audio(
        &mut self,
        receiver: &ReceiverId,
        cancel: &Cancel,
    ) -> Result<Box<dyn AudioSource>>;
}

pub struct AudioBlock {
    pub first_index: u64,
    pub samples: Vec<f32>,
}

pub trait AudioSource: Send {
    fn rate_hz(&self) -> u32;
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RigState {
    pub frequency_hz: u64,
    pub mode: String,
    pub split: bool,
    pub power_milliwatts: u32,
    pub ptt: bool,
}

/// CAT describes the rig's control state, not its receive sample stream.
pub trait RigControl: Send {
    fn state(&mut self) -> Result<RigState>;
    fn set_frequency(&mut self, hz: u64) -> Result<()>;
    fn set_mode(&mut self, mode: &str) -> Result<()>;
    fn set_split(&mut self, enabled: bool) -> Result<()>;
    fn set_power(&mut self, milliwatts: u32) -> Result<()>;
    fn set_ptt(&mut self, enabled: bool) -> Result<()>;
}

/// Operations for radios with separately controlled receivers, such as Main
/// and Sub. Unsupported filter or data-mode readback is represented by None.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiverState {
    pub frequency_hz: u64,
    pub mode: String,
    pub filter: Option<u8>,
    pub data_mode: Option<bool>,
}

pub trait ReceiverControl: Send {
    fn receiver_state(&mut self, receiver: &ReceiverId) -> Result<ReceiverState>;
    fn set_receiver_frequency(&mut self, receiver: &ReceiverId, hz: u64) -> Result<()>;
    fn set_receiver_mode(&mut self, receiver: &ReceiverId, state: &ReceiverState) -> Result<()>;
}

/// Raw meter values are device-specific and must not be presented as watts,
/// dB or SWR unless the driver has a verified conversion.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Meters {
    pub signal: Option<u32>,
    pub power: Option<u32>,
    pub alc: Option<u32>,
    pub swr: Option<u32>,
}

pub trait MeterControl: Send {
    fn meters(&mut self, receiver: &ReceiverId) -> Result<Meters>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PttKind {
    Cat,
    SerialRts,
    SerialDtr,
    Vox,
    Loopback,
}

/// PTT release must be idempotent. An error means the physical state is
/// unknown, not that the rig has released. Callers must disarm, report the
/// failure and retry release as appropriate. A process crash cannot guarantee
/// a remote radio releases PTT; independent hardware timeouts remain necessary.
pub trait PttControl: Send {
    fn kind(&self) -> PttKind;
    fn key(&mut self) -> Result<()>;
    fn release(&mut self) -> Result<()>;
}

/// A write queues the entire block or returns an error; an error can occur
/// after partial delivery. Implementations must surface underruns and device
/// loss via write or finish. On any error the owner must immediately release
/// PTT and abort the sink. Abort discards queued samples and is idempotent;
/// finish drains normally and reports late errors. Neither operation keys PTT.
pub trait TxAudioSink: Send {
    fn rate_hz(&self) -> u32;
    fn write_audio(&mut self, samples: &[f32]) -> Result<()>;
    fn finish(&mut self) -> Result<()>;
    fn abort(&mut self) -> Result<()>;
}

/// The audio sink's failure, finish and abort contract also applies to IQ.
pub trait TxIqSink: Send {
    fn rate_hz(&self) -> u32;
    fn write_iq(&mut self, samples: &[Complex32]) -> Result<()>;
    fn finish(&mut self) -> Result<()>;
    fn abort(&mut self) -> Result<()>;
}
