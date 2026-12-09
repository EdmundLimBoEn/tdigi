//! In-memory radio for exercising the interfaces without hardware.
use crate::{
    Cancel, Result,
    radio::interfaces::{
        AudioSource, PowerSetting, PttControl, PttControllerId, PttKind, PttPermit, ReceiverBank,
        ReceiverDescriptor, ReceiverId, RigControl, RigState, TxAudioSink, TxAudioStop, TxIqSink,
        allocate_ptt_controller_id,
    },
    source::{IqBlock, IqSource, SourceInfo, validate_rate},
};
use num_complex::Complex32;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Instant,
};

fn ready(cancel: &Cancel, deadline: Instant) -> Result<()> {
    if cancel.is_cancelled() || Instant::now() >= deadline {
        return Err("loopback operation cancelled or timed out".into());
    }
    Ok(())
}

/// Independently owned sample and PTT handles backed by the same fake radio.
#[derive(Clone)]
pub struct LoopbackTx {
    ptt: Arc<LoopbackPttState>,
    audio: Arc<Mutex<Vec<f32>>>,
}

struct LoopbackPttState {
    id: PttControllerId,
    value: AtomicU64,
}

impl Default for LoopbackTx {
    fn default() -> Self {
        Self {
            ptt: Arc::new(LoopbackPttState {
                id: allocate_ptt_controller_id().expect("PTT controller IDs exhausted"),
                value: AtomicU64::new(0),
            }),
            audio: Arc::default(),
        }
    }
}

impl LoopbackTx {
    pub fn ptt(&self) -> LoopbackPtt {
        LoopbackPtt(self.ptt.clone())
    }
    pub fn audio_sink(&self, rate_hz: u32) -> Result<LoopbackAudioSink> {
        if rate_hz == 0 {
            return Err("invalid audio rate".into());
        }
        Ok(LoopbackAudioSink {
            rate_hz,
            audio: self.audio.clone(),
            stopped: Arc::default(),
        })
    }
    pub fn is_keyed(&self) -> bool {
        self.ptt.value.load(Ordering::Acquire) & 1 != 0
    }
    pub fn captured_audio(&self) -> Result<Vec<f32>> {
        Ok(self
            .audio
            .try_lock()
            .map_err(|_| "loopback capture busy")?
            .clone())
    }
}

pub struct LoopbackPtt(Arc<LoopbackPttState>);

impl PttControl for LoopbackPtt {
    fn kind(&self) -> PttKind {
        PttKind::Loopback
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        Ok(PttPermit {
            controller_id: self.0.id,
            generation: self.0.value.load(Ordering::Acquire) & !1,
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        if Instant::now() >= deadline {
            return Err("PTT key timed out".into());
        }
        if permit.controller_id != self.0.id || permit.generation & 1 != 0 {
            return Err("invalid PTT permit".into());
        }
        self.0
            .value
            .compare_exchange(
                permit.generation,
                permit.generation | 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| "PTT key superseded")?;
        Ok(())
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.0
            .value
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                Some((state & !1).wrapping_add(2))
            })
            .unwrap();
        if Instant::now() >= deadline {
            return Err("PTT release timed out".into());
        }
        Ok(())
    }
}

pub struct LoopbackAudioSink {
    rate_hz: u32,
    audio: Arc<Mutex<Vec<f32>>>,
    stopped: Arc<AtomicBool>,
}

pub struct LoopbackAudioStop {
    stopped: Arc<AtomicBool>,
    audio: Arc<Mutex<Vec<f32>>>,
}

impl TxAudioStop for LoopbackAudioStop {
    fn stop(&self, deadline: Instant) -> Result<()> {
        self.stopped.store(true, Ordering::Release);
        if Instant::now() >= deadline {
            return Err("audio stop timed out".into());
        }
        let _guard = self.audio.try_lock().map_err(|_| "audio stop busy")?;
        Ok(())
    }
}

/// A set of independently opened fake receivers, including injected failures.
pub struct LoopbackReceiver {
    pub id: ReceiverId,
    pub info: SourceInfo,
    pub samples: Vec<Complex32>,
    pub fail_after_blocks: Option<usize>,
}

pub struct LoopbackBank {
    receivers: Vec<LoopbackReceiver>,
}

impl LoopbackBank {
    pub fn new(receivers: Vec<LoopbackReceiver>) -> Result<Self> {
        let mut ids = std::collections::HashSet::new();
        for receiver in &receivers {
            if receiver.id.0.is_empty() || !ids.insert(&receiver.id) {
                return Err("empty or duplicate loopback receiver ID".into());
            }
            validate_rate(receiver.info.rate_hz)?;
            if receiver.info.rf_center_hz <= 0
                || receiver
                    .samples
                    .iter()
                    .any(|s| !s.re.is_finite() || !s.im.is_finite())
            {
                return Err("invalid loopback receiver input".into());
            }
        }
        Ok(Self { receivers })
    }
}

struct LoopbackInput {
    radio: LoopbackRadio,
    blocks: usize,
    fail_after_blocks: Option<usize>,
}

impl IqSource for LoopbackInput {
    fn info(&self) -> SourceInfo {
        self.radio.info()
    }
    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if self.fail_after_blocks.is_some_and(|n| self.blocks >= n) {
            return Err("injected loopback receive failure".into());
        }
        let block = self.radio.read_block(cancel)?;
        if block.is_some() {
            self.blocks += 1;
        }
        Ok(block)
    }
}

impl ReceiverBank for LoopbackBank {
    fn receivers(&self) -> Vec<ReceiverDescriptor> {
        self.receivers
            .iter()
            .map(|receiver| ReceiverDescriptor {
                id: receiver.id.clone(),
                rx_iq: true,
                rx_audio: false,
            })
            .collect()
    }

    fn open_iq(&mut self, receiver: &ReceiverId, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
        if cancel.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        let receiver = self
            .receivers
            .iter()
            .find(|entry| &entry.id == receiver)
            .ok_or("unknown loopback receiver")?;
        Ok(Box::new(LoopbackInput {
            radio: LoopbackRadio::new(receiver.info, receiver.samples.clone())?,
            blocks: 0,
            fail_after_blocks: receiver.fail_after_blocks,
        }))
    }

    fn open_audio(&mut self, _: &ReceiverId, _: &Cancel) -> Result<Box<dyn AudioSource>> {
        Err("loopback audio receiver unavailable".into())
    }
}

impl TxAudioSink for LoopbackAudioSink {
    fn rate_hz(&self) -> u32 {
        self.rate_hz
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        Arc::new(LoopbackAudioStop {
            stopped: self.stopped.clone(),
            audio: self.audio.clone(),
        })
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        ready(cancel, deadline)?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("audio sink stopped".into());
        }
        if samples.iter().any(|s| !s.is_finite()) {
            return Err("nonfinite audio sample".into());
        }
        let mut audio = self.audio.try_lock().map_err(|_| "loopback capture busy")?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("audio sink stopped".into());
        }
        audio.extend_from_slice(samples);
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        ready(cancel, deadline)?;
        if self.stopped.load(Ordering::Acquire) {
            return Err("audio sink stopped".into());
        }
        Ok(())
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        ready(&Cancel::new(), deadline)
    }
}

pub struct LoopbackRadio {
    info: SourceInfo,
    input: Vec<Complex32>,
    position: usize,
    rig: RigState,
    tx: LoopbackTx,
    audio: LoopbackAudioSink,
    iq: Vec<Complex32>,
}

impl LoopbackRadio {
    pub fn new(info: SourceInfo, input: Vec<Complex32>) -> Result<Self> {
        validate_rate(info.rate_hz)?;
        if info.rf_center_hz <= 0 || input.iter().any(|v| !v.re.is_finite() || !v.im.is_finite()) {
            return Err("invalid loopback input".into());
        }
        let tx = LoopbackTx::default();
        let audio = tx.audio_sink(info.rate_hz)?;
        Ok(Self {
            info,
            input,
            position: 0,
            rig: RigState {
                frequency_hz: info.rf_center_hz as u64,
                mode: "USB".into(),
                split: false,
                power: Some(PowerSetting::Milliwatts(0)),
                ptt: Some(false),
            },
            tx,
            audio,
            iq: Vec::new(),
        })
    }

    pub fn captured_audio(&self) -> Result<Vec<f32>> {
        Ok(self
            .audio
            .audio
            .try_lock()
            .map_err(|_| "loopback capture busy")?
            .clone())
    }
    pub fn ptt(&self) -> LoopbackPtt {
        self.tx.ptt()
    }
    pub fn captured_iq(&self) -> &[Complex32] {
        &self.iq
    }
}

impl IqSource for LoopbackRadio {
    fn info(&self) -> SourceInfo {
        self.info
    }

    fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
        if cancel.is_cancelled() || self.position == self.input.len() {
            return Ok(None);
        }
        let first_index = self.position;
        let end = self.position.saturating_add(16_384).min(self.input.len());
        self.position = end;
        Ok(Some(IqBlock {
            first_index: first_index as u64,
            samples: self.input[first_index..end].to_vec(),
        }))
    }
}

impl RigControl for LoopbackRadio {
    fn state(&mut self) -> Result<RigState> {
        let mut state = self.rig.clone();
        state.ptt = Some(self.tx.is_keyed());
        Ok(state)
    }
    fn set_frequency(&mut self, hz: u64) -> Result<()> {
        if hz == 0 {
            return Err("frequency must be positive".into());
        }
        self.rig.frequency_hz = hz;
        Ok(())
    }
    fn set_mode(&mut self, mode: &str) -> Result<()> {
        if mode.is_empty() || mode.len() > 32 || mode.chars().any(char::is_control) {
            return Err("invalid mode".into());
        }
        self.rig.mode = mode.to_owned();
        Ok(())
    }
    fn set_split(&mut self, enabled: bool) -> Result<()> {
        self.rig.split = enabled;
        Ok(())
    }
    fn set_power(&mut self, power: PowerSetting) -> Result<()> {
        if matches!(power, PowerSetting::Native { value, maximum } if maximum == 0 || value > maximum)
        {
            return Err("invalid native power level".into());
        }
        self.rig.power = Some(power);
        Ok(())
    }
}

impl TxAudioSink for LoopbackRadio {
    fn rate_hz(&self) -> u32 {
        self.info.rate_hz
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.audio.stop_handle()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        self.audio.write_audio(samples, cancel, deadline)
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        self.audio.finish(cancel, deadline)
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.audio.abort(deadline)
    }
}

impl TxIqSink for LoopbackRadio {
    fn rate_hz(&self) -> u32 {
        self.info.rate_hz
    }
    fn write_iq(
        &mut self,
        samples: &[Complex32],
        cancel: &Cancel,
        deadline: Instant,
    ) -> Result<()> {
        ready(cancel, deadline)?;
        if samples
            .iter()
            .any(|s| !s.re.is_finite() || !s.im.is_finite())
        {
            return Err("nonfinite IQ sample".into());
        }
        self.iq.extend_from_slice(samples);
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        ready(cancel, deadline)
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        ready(&Cancel::new(), deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use time::macros::datetime;

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(1)
    }

    #[test]
    fn separate_ptt_and_audio_handles_can_release_and_cancel() {
        let radio = LoopbackTx::default();
        let ptt = radio.ptt();
        let mut sink = radio.audio_sink(48_000).unwrap();
        let stop = sink.stop_handle();
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        assert!(radio.is_keyed());
        let cancel = Cancel::new();
        sink.write_audio(&[0.1, -0.1], &cancel, deadline()).unwrap();
        cancel.cancel();
        ptt.release(deadline()).unwrap();
        ptt.release(deadline()).unwrap();
        assert!(!radio.is_keyed());
        assert!(sink.write_audio(&[0.2], &cancel, deadline()).is_err());
        assert!(sink.finish(&cancel, deadline()).is_err());
        sink.abort(deadline()).unwrap();
        assert_eq!(radio.captured_audio().unwrap(), [0.1, -0.1]);
        stop.stop(deadline()).unwrap();
        assert!(
            sink.write_audio(&[0.3], &Cancel::new(), deadline())
                .is_err()
        );
        assert_eq!(radio.captured_audio().unwrap(), [0.1, -0.1]);
        stop.stop(deadline()).unwrap();
        let mut next: Box<dyn TxAudioSink> = Box::new(radio.audio_sink(48_000).unwrap());
        next.write_audio(&[0.4], &Cancel::new(), deadline())
            .unwrap();
        next.stop_handle().stop(deadline()).unwrap();
        assert!(
            next.write_audio(&[0.5], &Cancel::new(), deadline())
                .is_err()
        );
        assert_eq!(radio.captured_audio().unwrap(), [0.1, -0.1, 0.4]);
        let old = ptt.prepare_key().unwrap();
        ptt.release(deadline()).unwrap();
        assert!(ptt.key(old, deadline()).is_err());
        let expired = ptt.prepare_key().unwrap();
        assert!(ptt.release(Instant::now()).is_err());
        assert!(ptt.key(expired, deadline()).is_err());
        let other = LoopbackTx::default().ptt();
        assert!(ptt.key(other.prepare_key().unwrap(), deadline()).is_err());
        assert!(ptt.key(ptt.prepare_key().unwrap(), Instant::now()).is_err());
        assert!(!radio.is_keyed());
    }

    #[test]
    fn delayed_key_and_busy_audio_stop_leave_no_new_output() {
        let radio = LoopbackTx::default();
        let ptt = radio.ptt();
        let stale = ptt.prepare_key().unwrap();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| {
                barrier.wait();
                ptt.key(stale, deadline())
            });
            ptt.release(deadline()).unwrap();
            barrier.wait();
            assert!(worker.join().unwrap().is_err());
        });
        assert!(!radio.is_keyed());

        let mut sink = radio.audio_sink(48_000).unwrap();
        let stop = sink.stop_handle();
        let held = radio.audio.lock().unwrap();
        assert!(stop.stop(deadline()).is_err());
        drop(held);
        assert!(
            sink.write_audio(&[0.5], &Cancel::new(), deadline())
                .is_err()
        );
        assert!(radio.captured_audio().unwrap().is_empty());
    }

    #[test]
    fn randomized_key_release_sequences_never_revive_an_old_permit() {
        let radio = LoopbackTx::default();
        let ptt = radio.ptt();
        let mut seed = 7_u64;
        let mut permits = Vec::new();
        let mut generation = 0_u64;
        let mut keyed = false;
        for _ in 0..10_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            match (seed >> 32) % 3 {
                0 => permits.push((ptt.prepare_key().unwrap(), generation)),
                1 => {
                    ptt.release(deadline()).unwrap();
                    generation += 1;
                    keyed = false;
                }
                _ if !permits.is_empty() => {
                    let (permit, issued) = permits[(seed as usize) % permits.len()];
                    let expected = issued == generation && !keyed;
                    assert_eq!(ptt.key(permit, deadline()).is_ok(), expected);
                    keyed |= expected;
                }
                _ => {}
            }
            assert_eq!(radio.is_keyed(), keyed);
        }
    }

    #[test]
    fn receiver_failure_does_not_stop_another_band() {
        let info = SourceInfo {
            rate_hz: 48_000,
            rf_center_hz: 7_074_000,
            start_utc: datetime!(2026-12-04 12:00 UTC),
        };
        let make = |id: &str, hz, fail| LoopbackReceiver {
            id: ReceiverId(id.into()),
            info: SourceInfo {
                rf_center_hz: hz,
                ..info
            },
            samples: vec![Complex32::new(0.25, 0.5); 16_385],
            fail_after_blocks: fail,
        };
        let mut bank = LoopbackBank::new(vec![
            make("main", 7_074_000, Some(1)),
            make("sub", 14_074_000, None),
        ])
        .unwrap();
        let cancel = Cancel::new();
        let mut main = bank.open_iq(&ReceiverId("main".into()), &cancel).unwrap();
        let mut sub = bank.open_iq(&ReceiverId("sub".into()), &cancel).unwrap();
        assert_eq!(main.info().rf_center_hz, 7_074_000);
        assert_eq!(sub.info().rf_center_hz, 14_074_000);
        assert_eq!(
            main.read_block(&cancel).unwrap().unwrap().samples.len(),
            16_384
        );
        assert!(main.read_block(&cancel).is_err());
        assert_eq!(
            sub.read_block(&cancel).unwrap().unwrap().samples.len(),
            16_384
        );
        assert_eq!(
            sub.read_block(&cancel).unwrap().unwrap().first_index,
            16_384
        );
        assert!(sub.read_block(&cancel).unwrap().is_none());
        assert!(
            bank.open_iq(&ReceiverId("missing".into()), &cancel)
                .is_err()
        );
    }

    #[test]
    fn receiver_control_and_sample_capture_keep_independent_state() {
        let sample = Complex32::new(0.25, -0.5);
        let info = SourceInfo {
            rate_hz: 48_000,
            rf_center_hz: 14_074_000,
            start_utc: datetime!(2026-12-04 12:00 UTC),
        };
        let mut radio = LoopbackRadio::new(info, vec![sample; 16_385]).unwrap();
        let cancel = Cancel::new();
        let block = radio.read_block(&cancel).unwrap().unwrap();
        assert_eq!((block.first_index, block.samples.len()), (0, 16_384));
        radio.set_frequency(7_074_000).unwrap();
        radio.set_split(true).unwrap();
        let ptt = radio.ptt();
        ptt.key(ptt.prepare_key().unwrap(), deadline()).unwrap();
        radio
            .write_audio(&[0.25, -0.5], &cancel, deadline())
            .unwrap();
        radio.write_iq(&[sample], &cancel, deadline()).unwrap();
        assert_eq!(
            radio.read_block(&cancel).unwrap().unwrap().first_index,
            16_384
        );
        assert!(radio.read_block(&cancel).unwrap().is_none());
        assert_eq!(radio.info(), info);
        assert_eq!(radio.state().unwrap().frequency_hz, 7_074_000);
        assert!(radio.state().unwrap().split && radio.state().unwrap().ptt == Some(true));
        assert_eq!(radio.captured_audio().unwrap(), [0.25, -0.5]);
        assert_eq!(radio.captured_iq(), &[sample]);
    }

    #[test]
    fn invalid_operations_do_not_mutate_capture_or_control() {
        let info = SourceInfo {
            rate_hz: 48_000,
            rf_center_hz: 14_074_000,
            start_utc: datetime!(2026-12-04 12:00 UTC),
        };
        let mut radio = LoopbackRadio::new(info, vec![Complex32::new(0.0, 0.0)]).unwrap();
        let initial = radio.state().unwrap();
        assert!(radio.set_frequency(0).is_err());
        assert!(radio.set_mode("USB\nT 1").is_err());
        assert_eq!(radio.state().unwrap(), initial);
        assert!(
            radio
                .write_audio(&[1.0, f32::NAN], &Cancel::new(), deadline())
                .is_err()
        );
        assert!(radio.captured_audio().unwrap().is_empty());
        assert!(
            radio
                .write_iq(
                    &[Complex32::new(f32::INFINITY, 0.0)],
                    &Cancel::new(),
                    deadline()
                )
                .is_err()
        );
        assert!(radio.captured_iq().is_empty());
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(radio.read_block(&cancel).unwrap().is_none());
        assert_eq!(
            radio
                .read_block(&Cancel::new())
                .unwrap()
                .unwrap()
                .first_index,
            0
        );
    }
}
