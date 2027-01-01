use super::{wire::Link, *};
use crate::radio::interfaces::{
    PttControl, PttControllerId, PttKind, PttPermit, TxAudioSink, TxAudioStop, TxIqSink,
    allocate_ptt_controller_id,
};
use std::sync::atomic::{AtomicU64, Ordering};

const UNAVAILABLE: &str = crate::transmit::text::PTT_UNAVAILABLE;
pub(super) struct Provider(pub Arc<Mutex<Link>>);
impl PttProvider for Provider {
    fn acquire(&self) -> Result<Arc<dyn PttControl>> {
        Err(UNAVAILABLE.into())
    }
    fn acquire_iq(&self, dial: u64) -> Result<(Arc<dyn PttControl>, Box<dyn TxIqSink>)> {
        let mut l = self.0.lock().unwrap();
        if !l.running
            || l.lease.is_some()
            || l.settings.drive == 0
            || dial != l.info.rf_center_hz as u64
        {
            return Err(UNAVAILABLE.into());
        }
        let id = allocate_ptt_controller_id()?;
        l.lease = Some(id);
        let handle = Arc::new(Handle {
            link: self.0.clone(),
            id,
            generation: AtomicU64::new(0),
        });
        let rate = if l.settings.protocol == 1 {
            48000
        } else {
            192000
        };
        Ok((
            handle.clone(),
            Box::new(Sink {
                handle,
                rate,
                done: false,
                next: None,
                tail: Vec::new(),
            }),
        ))
    }
}
struct Handle {
    link: Arc<Mutex<Link>>,
    id: PttControllerId,
    generation: AtomicU64,
}
fn check(deadline: Instant) -> Result<()> {
    if Instant::now() >= deadline {
        return Err(UNAVAILABLE.into());
    }
    Ok(())
}
impl PttControl for Handle {
    fn kind(&self) -> PttKind {
        PttKind::Network
    }
    fn prepare_key(&self) -> Result<PttPermit> {
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(PttPermit {
            controller_id: self.id,
            generation,
        })
    }
    fn key(&self, permit: PttPermit, deadline: Instant) -> Result<()> {
        self.key_with_cancel(permit, deadline, &Cancel::new())
    }
    fn key_with_cancel(&self, permit: PttPermit, deadline: Instant, cancel: &Cancel) -> Result<()> {
        let mut l = self.link.lock().unwrap();
        check(deadline)?;
        if cancel.is_cancelled()
            || l.lease != Some(self.id)
            || l.keyed
            || permit.controller_id != self.id
            || l.last_rx.elapsed() > Duration::from_millis(500)
            || self
                .generation
                .compare_exchange(
                    permit.generation,
                    permit.generation + 1,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_err()
        {
            return Err(UNAVAILABLE.into());
        }
        l.keyed = true;
        l.control()?;
        check(deadline)
    }
    fn release(&self, deadline: Instant) -> Result<()> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let mut l = self.link.lock().unwrap();
        if l.lease != Some(self.id) {
            return Err(UNAVAILABLE.into());
        }
        l.keyed = false;
        l.streaming = false;
        l.control()?;
        check(deadline)
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        let mut l = self.link.lock().unwrap();
        if l.lease == Some(self.id) {
            l.lease = None;
            l.streaming = false;
            l.keyed = false;
            let _ = l.control();
        }
    }
}

struct Sink {
    handle: Arc<Handle>,
    rate: u32,
    done: bool,
    next: Option<Instant>,
    tail: Vec<Complex32>,
}
impl Sink {
    fn packet_size(&self) -> usize {
        if self.rate == 48000 { 126 } else { 240 }
    }
    fn flush(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        self.wait(cancel, deadline)?;
        let mut link = self.handle.link.lock().unwrap();
        if !link.keyed
            || link.lease != Some(self.handle.id)
            || link.last_rx.elapsed() > Duration::from_millis(500)
            || cancel.is_cancelled()
        {
            return Err(UNAVAILABLE.into());
        }
        check(deadline)?;
        link.streaming = true;
        let start = self.next.unwrap_or_else(Instant::now);
        link.transmit(&self.tail)?;
        self.tail.clear();
        self.next =
            Some(start + Duration::from_secs_f64(self.packet_size() as f64 / self.rate as f64));
        Ok(())
    }

    fn wait(&self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        loop {
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            check(deadline)?;
            let Some(next) = self.next else { return Ok(()) };
            if next.elapsed() > Duration::from_millis(30) {
                return Err("OpenHPSDR transmit underrun.".into());
            }
            let delay = next.saturating_duration_since(Instant::now());
            if delay.is_zero() {
                return Ok(());
            }
            std::thread::sleep(delay.min(Duration::from_millis(2)));
        }
    }
}
impl TxIqSink for Sink {
    fn rate_hz(&self) -> u32 {
        self.rate
    }
    fn write_iq(
        &mut self,
        samples: &[Complex32],
        cancel: &Cancel,
        deadline: Instant,
    ) -> Result<()> {
        if self.done
            || samples.is_empty()
            || samples
                .iter()
                .any(|s| !(s.re.abs() <= 1. && s.im.abs() <= 1.))
        {
            return Err(UNAVAILABLE.into());
        }
        self.wait(cancel, deadline)?;
        {
            let link = self.handle.link.lock().unwrap();
            if !link.keyed || link.lease != Some(self.handle.id) {
                return Err(UNAVAILABLE.into());
            }
        }
        let mut remaining = samples;
        while !remaining.is_empty() {
            let count = (self.packet_size() - self.tail.len()).min(remaining.len());
            self.tail.extend_from_slice(&remaining[..count]);
            remaining = &remaining[count..];
            if self.tail.len() == self.packet_size() {
                self.flush(cancel, deadline)?
            }
        }
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        if self.done {
            return Err(UNAVAILABLE.into());
        }
        self.done = true;
        if !self.tail.is_empty() {
            self.flush(cancel, deadline)?
        }
        self.wait(cancel, deadline)?;
        let l = self.handle.link.lock().unwrap();
        if !l.keyed || l.lease != Some(self.handle.id) {
            return Err(UNAVAILABLE.into());
        }
        Ok(())
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.done = true;
        self.tail.clear();
        check(deadline)
    }
}

// Prepare the analytic USB waveform before scheduling PTT. Zero padding the
// positive-frequency spectrum interpolates to the DUC rate without images.
pub struct Waveform {
    audio: Vec<f32>,
    iq: Vec<Complex32>,
    sink: Box<dyn TxIqSink>,
    stop: Arc<Stop>,
}
struct Stop(Cancel);
impl TxAudioStop for Stop {
    fn stop(&self, deadline: Instant) -> Result<()> {
        self.0.cancel();
        check(deadline)
    }
}
impl Waveform {
    pub fn prepare(sink: Box<dyn TxIqSink>, audio: &[f32]) -> Result<Self> {
        let n = audio.len();
        if n == 0 || n > 180000 || !matches!(sink.rate_hz(), 48000 | 192000) {
            return Err(UNAVAILABLE.into());
        }
        let mut planner = rustfft::FftPlanner::new();
        let mut iq = vec![Complex32::default(); n * (sink.rate_hz() / 12000) as usize];
        for (s, &v) in iq.iter_mut().zip(audio) {
            s.re = v * 2. / n as f32
        }
        planner.plan_fft_forward(n).process(&mut iq[..n]);
        iq[0] = Complex32::default();
        iq[n.div_ceil(2)..n].fill(Complex32::default());
        planner.plan_fft_inverse(iq.len()).process(&mut iq);
        if iq.iter().any(|v| !(v.re.abs() <= 1. && v.im.abs() <= 1.)) {
            return Err(UNAVAILABLE.into());
        }
        Ok(Self {
            audio: audio.to_vec(),
            iq,
            sink,
            stop: Arc::new(Stop(Cancel::new())),
        })
    }
}
impl TxAudioSink for Waveform {
    fn rate_hz(&self) -> u32 {
        12000
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.stop.clone()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        if samples != self.audio || cancel.is_cancelled() {
            return Err(UNAVAILABLE.into());
        }
        // Let both the controller and the independent Stop handle interrupt playback.
        for block in self.iq.chunks(self.sink.rate_hz() as usize / 100) {
            if cancel.is_cancelled() {
                return Err(Cancelled.into());
            }
            self.sink.write_iq(block, &self.stop.0, deadline)?;
        }
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        self.sink.finish(&self.stop.0, deadline)
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.sink.abort(deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radio::loopback::LoopbackRadio;

    #[test]
    fn analytic_waveform_has_a_positive_frequency_and_no_lower_image() {
        for rate_hz in [48000, 192000] {
            let info = SourceInfo {
                rate_hz,
                rf_center_hz: 14074000,
                start_utc: OffsetDateTime::UNIX_EPOCH,
            };
            let radio = LoopbackRadio::new(info, vec![Complex32::default()]).unwrap();
            let audio: Vec<_> = (0..120)
                .map(|i| 0.25 * (std::f32::consts::TAU * i as f32 / 12.).cos())
                .collect();
            let mut waveform = Waveform::prepare(Box::new(radio), &audio).unwrap();
            assert_eq!(waveform.iq.len(), rate_hz as usize / 100);
            for (i, &v) in waveform.iq.iter().enumerate() {
                let expected = Complex32::from_polar(
                    0.25,
                    std::f32::consts::TAU * 1000. * i as f32 / rate_hz as f32,
                );
                assert!((v - expected).norm() < 1e-5)
            }
            let end = Instant::now() + Duration::from_secs(1);
            waveform.stop_handle().stop(end).unwrap();
            assert!(waveform.write_audio(&audio, &Cancel::new(), end).is_err());
        }
    }
}
