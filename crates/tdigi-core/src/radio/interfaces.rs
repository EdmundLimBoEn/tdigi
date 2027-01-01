//! Separate receive, control and sample-output interfaces.
use crate::{Cancel, Result, source::IqSource};
use num_complex::Complex32;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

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
    /// Return the producer's permanent loss signal, if capture runs asynchronously.
    fn capture_loss(&self) -> Option<crate::CaptureLoss> {
        None
    }
    fn discard_pending(&self) -> u64 {
        0
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RigState {
    pub frequency_hz: u64,
    pub mode: String,
    pub split: bool,
    pub power: Option<PowerSetting>,
    pub ptt: Option<bool>,
}

/// A device's native scale is not a calibrated RF output measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerSetting {
    Native { value: u32, maximum: u32 },
    Milliwatts(u32),
}

/// CAT describes the rig's control state, not its receive sample stream.
pub trait RigControl: Send {
    fn state(&mut self) -> Result<RigState>;
    fn set_frequency(&mut self, hz: u64) -> Result<()>;
    fn set_mode(&mut self, mode: &str) -> Result<()>;
    fn set_split(&mut self, enabled: bool) -> Result<()>;
    fn set_power(&mut self, power: PowerSetting) -> Result<()>;
}

/// Operations for radios with separately controlled receivers, such as Main
/// and Sub. Unsupported filter or data-mode readback is represented by None.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiverState {
    pub frequency_hz: u64,
    pub mode: String,
    pub filter: Option<u8>,
    pub data_mode: Option<DataMode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataMode {
    Off,
    Data1,
    Data2,
    Data3,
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
    Network,
    Loopback,
}

/// Issued by one PTT controller and invalidated when it is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PttPermit {
    pub controller_id: PttControllerId,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PttControllerId(u64);

/// Allocate IDs from one process-wide sequence for all PTT implementations.
pub fn allocate_ptt_controller_id() -> Result<PttControllerId> {
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);
    NEXT_ID
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map(PttControllerId)
        .map_err(|_| "PTT controller ID exhausted".into())
}

/// PTT is separately shareable from a sample sink. Key and release must
/// complete by their deadlines, even when another operation is stalled. The
/// owner obtains a local permit before scheduling key, serialized with its
/// stop/arm gate. Release invalidates all previously issued permits before
/// attempting physical release, even if that attempt fails. It is idempotent.
/// An error means physical state is unknown; callers must disarm, report the
/// failure and retry as appropriate. Process death cannot guarantee remote
/// release; use a hardware timeout as well.
pub trait PttControl: Send + Sync {
    fn kind(&self) -> PttKind;
    fn prepare_key(&self) -> Result<PttPermit>;
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()>;

    /// Drivers with blocking preparation must recheck cancellation and the
    /// permit after that work, immediately before asserting PTT.
    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        if cancel.is_cancelled() {
            return Err("transmit cancelled".into());
        }
        self.key(permit, deadline)
    }

    fn release(&self, deadline: Instant) -> Result<()>;
}

pub struct RadioTx {
    pub ptt: Arc<dyn PttControl>,
    pub audio: Box<dyn TxAudioSink>,
}

/// Creates a guarded PTT handle for an already-open radio connection.
pub trait PttProvider: Send + Sync {
    fn acquire_iq(&self, _dial_hz: u64) -> Result<(Arc<dyn PttControl>, Box<dyn TxIqSink>)> {
        Err(crate::transmit::text::PTT_UNAVAILABLE.into())
    }
    fn acquire(&self) -> Result<Arc<dyn PttControl>>;
    /// Bind a new permit issuer to the dial confirmed by the operator.
    /// Providers with only a fixed capture-time dial cannot do this.
    fn acquire_for_dial(&self, _dial_hz: u64) -> Result<Arc<dyn PttControl>> {
        Err(crate::transmit::text::PTT_UNAVAILABLE.into())
    }
    fn acquire_rts_for_dial(&self, _dial_hz: u64) -> Result<Arc<dyn PttControl>> {
        Err(crate::transmit::text::PTT_UNAVAILABLE.into())
    }
    fn acquire_audio(&self, _dial: u64, _samples: &[f32]) -> Result<RadioTx> {
        Err("Radio audio output unavailable.".into())
    }
}

/// A write queues the entire block or returns an error; an error can occur
/// after partial delivery. Implementations must surface underruns and device
/// loss via write or finish. Writes and drains must honor cancellation and
/// finish by the deadline. On any error the owner must immediately release PTT
/// through its independent handle and abort the sink. Abort discards queued
/// samples, is idempotent and must finish by the deadline. Finish drains
/// normally and reports late errors. Neither operation keys PTT.
pub trait TxAudioSink: Send {
    fn rate_hz(&self) -> u32;
    fn stop_handle(&self) -> Arc<dyn TxAudioStop>;
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()>;
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()>;
    fn abort(&mut self, deadline: Instant) -> Result<()>;
}

/// A stop handle is independently usable while the sink is writing or draining.
/// Stop permanently invalidates that sink, including writes that begin later.
/// Success means queued output has been discarded or muted; if a backend cannot
/// establish that, it must return an error and the output state is unknown.
/// A new transmission requires a new sink. Stop must finish by its deadline.
pub trait TxAudioStop: Send + Sync {
    /// Silence autonomous callbacks before PTT release. Must never block.
    /// The subsequent stop still has to confirm teardown.
    fn mute(&self) {}

    fn stop(&self, deadline: Instant) -> Result<()>;
}

/// The audio sink's failure, finish and abort contract also applies to IQ.
pub trait TxIqSink: Send {
    fn rate_hz(&self) -> u32;
    fn write_iq(&mut self, samples: &[Complex32], cancel: &Cancel, deadline: Instant)
    -> Result<()>;
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()>;
    fn abort(&mut self, deadline: Instant) -> Result<()>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_ids_are_unique_across_threads() {
        let ids = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        (0..128)
                            .map(|_| allocate_ptt_controller_id().unwrap())
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            threads
                .into_iter()
                .flat_map(|thread| thread.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            ids.iter()
                .copied()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            ids.len()
        );
    }
}
