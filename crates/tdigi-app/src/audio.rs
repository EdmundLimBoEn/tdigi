//! Speaker output exclusively for already-demodulated receiver PCM.
use cpal::{
    BufferSize, Device, ErrorKind, FromSample, I24, SampleFormat, SizedSample, Stream,
    SupportedBufferSize, SupportedStreamConfig, U24,
    traits::{DeviceTrait, StreamTrait},
};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Result,
    listen::output::{self, pcm_supported},
    listen::{AudioSink, AudioSinkStats, WriteReport},
};

// A default SoapyRTLSDR transfer at 2.048 MS/s arrives as 64 ms of IQ.
// Leave a further 32 ms for scheduling and block conversion on either
// side of the live clock servo's target. File replay is paced per read.
const LIVE_TARGET_MS: usize = 96;
const REPLAY_TARGET_MS: usize = 25;
const REPLAY_CAPACITY_MS: usize = 60;
const PCM_CHUNK_MS: usize = 5;
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

struct Frame {
    sample: AtomicU32,
    generation: AtomicU64,
}

/// SPSC: only the DSP worker advances write, only the callback advances read.
/// The release/acquire index pairs keep the producer from replacing a frame
/// until the callback has copied it; neither participant waits.
struct PcmQueue {
    slots: Box<[Frame]>,
    read: AtomicU64,
    write: AtomicU64,
    generation: AtomicU64,
    overflow: AtomicBool,
    failed: Arc<AtomicBool>,
    stopped: AtomicBool,
    draining: AtomicBool,
    dropped: AtomicU64,
    underruns: AtomicU64,
    underrun_events: AtomicU64,
    device_xruns: AtomicU64,
    high_water: AtomicU64,
    target: usize,
}

impl PcmQueue {
    fn new(rate: u32, period: usize, failed: Arc<AtomicBool>, live: bool) -> Result<Self> {
        if period == 0 || period > rate as usize {
            return Err("Unsupported audio output period".into());
        }
        let (target, capacity) = if live {
            let target = (rate as usize * LIVE_TARGET_MS / 1000).max(period);
            (target, 2 * target)
        } else {
            (
                (rate as usize * REPLAY_TARGET_MS / 1000).max(period),
                (rate as usize * REPLAY_CAPACITY_MS / 1000).max(2 * period),
            )
        };
        let slots = (0..capacity)
            .map(|_| Frame {
                sample: AtomicU32::new(0),
                generation: AtomicU64::new(0),
            })
            .collect();
        Ok(Self {
            slots,
            read: AtomicU64::new(0),
            write: AtomicU64::new(0),
            generation: AtomicU64::new(1),
            overflow: AtomicBool::new(false),
            failed,
            stopped: AtomicBool::new(false),
            draining: AtomicBool::new(false),
            dropped: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            underrun_events: AtomicU64::new(0),
            device_xruns: AtomicU64::new(0),
            high_water: AtomicU64::new(0),
            target,
        })
    }

    fn fill(&self) -> usize {
        let read = self.read.load(Ordering::Acquire);
        let written = self.write.load(Ordering::Acquire);
        written.saturating_sub(read).min(self.slots.len() as u64) as usize
    }

    fn free(&self) -> usize {
        self.slots.len() - self.fill()
    }

    fn drain(&self, mut tail: &[f32], mut wait: impl FnMut() -> bool) {
        self.draining.store(true, Ordering::Release);
        while (!tail.is_empty() || self.fill() != 0) && !self.failed.load(Ordering::Acquire) {
            let n = tail.len().min(self.free());
            if n != 0 {
                self.push(&tail[..n]);
                tail = &tail[n..];
            }
            if !wait() {
                break;
            }
        }
        self.dropped.fetch_add(tail.len() as u64, Ordering::Relaxed);
    }

    fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    fn push(&self, frames: &[f32]) -> WriteReport {
        let read = self.read.load(Ordering::Acquire);
        let written = self.write.load(Ordering::Relaxed);
        let used = (written - read) as usize;
        let count = (self.slots.len() - used).min(frames.len());
        let generation = self.generation.load(Ordering::Acquire);
        for (i, &sample) in frames[..count].iter().enumerate() {
            let frame = &self.slots[(written as usize + i) % self.slots.len()];
            frame.sample.store(sample.to_bits(), Ordering::Relaxed);
            frame.generation.store(generation, Ordering::Relaxed);
        }
        self.write.store(written + count as u64, Ordering::Release);
        self.high_water
            .fetch_max((used + count) as u64, Ordering::Relaxed);
        let dropped = frames.len() - count;
        if dropped != 0 {
            self.dropped.fetch_add(dropped as u64, Ordering::Relaxed);
            self.overflow.store(true, Ordering::Release);
        }
        WriteReport {
            written: count,
            dropped,
        }
    }

    fn check_device(&self) -> Result<()> {
        if self.failed.load(Ordering::Acquire) {
            return Err("Audio output unavailable".into());
        }
        Ok(())
    }
}

struct Consumer {
    queue: Arc<PcmQueue>,
    generation: u64,
    ready: bool,
}

impl Consumer {
    fn new(queue: Arc<PcmQueue>) -> Self {
        Self {
            queue,
            generation: 0,
            ready: false,
        }
    }

    fn discard(&self, n: u64) {
        self.queue.read.fetch_add(n, Ordering::Release);
        self.queue.dropped.fetch_add(n, Ordering::Relaxed);
    }

    fn sync_generation(&mut self) {
        let generation = self.queue.generation.load(Ordering::Acquire);
        if generation != self.generation {
            self.rebuffer(generation);
        }
    }

    fn rebuffer(&mut self, generation: u64) {
        self.ready = false;
        let read = self.queue.read.load(Ordering::Relaxed);
        let write = self.queue.write.load(Ordering::Acquire);
        // Another retune can move the generation boundary across this write
        // snapshot. Leave the queue intact until the next sync in that case.
        if generation != self.queue.generation.load(Ordering::Acquire) {
            return;
        }
        self.generation = generation;
        let stale = (read..write)
            .take_while(|&i| {
                self.queue.slots[i as usize % self.queue.slots.len()]
                    .generation
                    .load(Ordering::Relaxed)
                    != generation
            })
            .count();
        self.discard(stale as u64);
    }

    fn pop(&mut self) -> Option<f32> {
        self.sync_generation();
        if !self.ready {
            return None;
        }
        self.pop_ready()
    }

    fn pop_ready(&mut self) -> Option<f32> {
        let read = self.queue.read.load(Ordering::Relaxed);
        if read == self.queue.write.load(Ordering::Acquire) {
            return None;
        }
        let frame = &self.queue.slots[read as usize % self.queue.slots.len()];
        let generation = frame.generation.load(Ordering::Relaxed);
        // A previously empty queue can refill after the readiness check.
        if generation != self.generation {
            self.rebuffer(generation);
            return None;
        }
        let value = f32::from_bits(frame.sample.load(Ordering::Relaxed));
        // Once the last slot is free, the draining worker can stop the stream
        // and invalidate the queue. Check the generation before releasing it.
        let current = self.queue.generation.load(Ordering::Acquire);
        self.queue.read.store(read + 1, Ordering::Release);
        if generation != current {
            self.queue.dropped.fetch_add(1, Ordering::Relaxed);
            self.ready = false;
            return None;
        }
        Some(if value.is_finite() {
            value.clamp(-1.0, 1.0 - f32::EPSILON)
        } else {
            0.0
        })
    }

    fn render<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], channels: usize) {
        self.sync_generation();
        let n = data.len().div_ceil(channels);
        if n > self.queue.slots.len() {
            self.queue.failed.store(true, Ordering::Release);
            data.fill(T::from_sample(0.0));
            return;
        }
        if self.queue.overflow.swap(false, Ordering::AcqRel) {
            let trim = self.queue.fill().saturating_sub(self.queue.target.max(n));
            self.discard(trim as u64);
        }
        let draining = self.queue.draining.load(Ordering::Acquire);
        if !self.ready {
            let target = if draining {
                1
            } else {
                self.queue.target.max(n)
            };
            self.ready = self.queue.fill() >= target;
        }

        let was_ready = self.ready;
        let generation = self.generation;
        let mut missing = 0;
        for frame in data.chunks_mut(channels) {
            let value = if self.queue.stopped.load(Ordering::Relaxed)
                || self.queue.failed.load(Ordering::Relaxed)
            {
                0.0
            } else if let Some(value) = self.pop() {
                value
            } else {
                missing += 1;
                0.0
            };
            frame.fill(T::from_sample(value));
        }
        if was_ready
            && missing > 0
            && !draining
            && generation == self.generation
            && !self.queue.failed.load(Ordering::Relaxed)
            && !self.queue.stopped.load(Ordering::Relaxed)
        {
            self.queue.underruns.fetch_add(missing, Ordering::Relaxed);
            self.queue.underrun_events.fetch_add(1, Ordering::Relaxed);
            self.ready = false;
        }
    }
}

#[derive(Default)]
struct ClockServo {
    filtered_ms: f64,
    integral: f64,
    ppm: f64,
}

impl ClockServo {
    fn update(&mut self, error_ms: f64, seconds: f64) -> f64 {
        self.filtered_ms += (1.0 - (-seconds / 2.0).exp()) * (error_ms - self.filtered_ms);
        self.integral = (self.integral - self.filtered_ms * seconds * 5.0).clamp(-300.0, 300.0);
        let target = (self.integral - self.filtered_ms * 100.0).clamp(-300.0, 300.0);
        self.ppm += (target - self.ppm).clamp(-30.0 * seconds, 30.0 * seconds);
        self.ppm
    }
}

/// The demodulator already emits nominal device-rate audio. The additional
/// fractional converter is for reconciling independent live sample clocks.
struct Drift {
    converter: SincFixedIn<f32>,
    pending: Vec<f32>,
    output: Vec<Vec<f32>>,
    rate: u32,
    chunk: usize,
    servo: ClockServo,
}

impl Drift {
    fn new(rate: u32) -> Result<Self> {
        let chunk = rate as usize * PCM_CHUNK_MS / 1000;
        let converter = SincFixedIn::new(
            1.0,
            1.0004,
            SincInterpolationParameters {
                sinc_len: 64,
                f_cutoff: 0.94,
                oversampling_factor: 64,
                interpolation: SincInterpolationType::Linear,
                window: WindowFunction::BlackmanHarris2,
            },
            chunk,
            1,
        )?;
        Ok(Self {
            output: converter.output_buffer_allocate(true),
            converter,
            pending: Vec::with_capacity(chunk),
            rate,
            chunk,
            servo: ClockServo::default(),
        })
    }

    fn reset(&mut self) {
        self.pending.clear();
        self.converter.reset();
        self.servo = ClockServo::default();
    }

    fn push(&mut self, queue: &PcmQueue, mut frames: &[f32]) -> Result<WriteReport> {
        let mut report = WriteReport {
            written: 0,
            dropped: 0,
        };
        while !frames.is_empty() {
            let n = frames.len().min(self.chunk - self.pending.len());
            self.pending.extend_from_slice(&frames[..n]);
            frames = &frames[n..];
            if self.pending.len() == self.chunk {
                let error_ms =
                    (queue.fill() as f64 - queue.target as f64) * 1000.0 / f64::from(self.rate);
                let ppm = self
                    .servo
                    .update(error_ms, self.chunk as f64 / f64::from(self.rate));
                self.converter
                    .set_resample_ratio_relative(1.0 + ppm / 1_000_000.0, true)?;
                let (_, count) = self.converter.process_into_buffer(
                    &[&self.pending[..]],
                    &mut self.output,
                    None,
                )?;
                let part = queue.push(&self.output[0][..count]);
                report.written += part.written;
                report.dropped += part.dropped;
                self.pending.clear();
            }
        }
        Ok(report)
    }
}

enum StreamClose {
    Open(mpsc::Sender<mpsc::Sender<()>>),
    Confirmed,
    Unconfirmed,
}

pub struct CpalSink {
    queue: Arc<PcmQueue>,
    rate: u32,
    epoch: Option<u64>,
    drift: Option<Drift>,
    close: StreamClose,
}

impl CpalSink {
    pub fn open(live: bool, output: String) -> Result<Self> {
        Self::open_with(live, move |live| open_stream(&output, live))
    }

    fn open_with<S>(
        live: bool,
        open: impl FnOnce(bool) -> Result<(Arc<PcmQueue>, u32, S)> + Send + 'static,
    ) -> Result<Self> {
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = mpsc::channel::<mpsc::Sender<()>>();

        // The stream stays on its owning backend thread (also on WASAPI).
        thread::Builder::new()
            .name("speaker-output".into())
            .spawn(move || match open(live) {
                Ok((queue, rate, stream)) => {
                    if ready_tx.send(Ok((queue, rate))).is_ok()
                        && let Ok(closed) = stop_rx.recv()
                    {
                        drop(stream);
                        let _ = closed.send(());
                    }
                }
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                }
            })?;
        let (queue, rate) = ready_rx.recv_timeout(Duration::from_secs(3))??;
        let drift = if live { Some(Drift::new(rate)?) } else { None };

        Ok(Self {
            queue,
            rate,
            epoch: None,
            drift,
            close: StreamClose::Open(stop_tx),
        })
    }

    fn stop(&mut self) -> Result<()> {
        if !self.queue.stopped.swap(true, Ordering::AcqRel) {
            self.queue.invalidate();
        }
        if let StreamClose::Open(stop) = &self.close {
            // CPAL can block in a native write even after the queue is silent.
            // Keep the first outcome so repeated finish and Drop never wait twice.
            let (closed, wait) = mpsc::channel();
            self.close = if stop.send(closed).is_ok() && wait.recv_timeout(CLOSE_TIMEOUT).is_ok() {
                StreamClose::Confirmed
            } else {
                StreamClose::Unconfirmed
            };
        }
        if matches!(self.close, StreamClose::Unconfirmed) {
            return Err("The audio device did not confirm shutdown.".into());
        }
        self.queue.check_device()
    }
}

impl AudioSink for CpalSink {
    fn stats(&self) -> AudioSinkStats {
        AudioSinkStats {
            rate_hz: self.rate,
            queued_frames: self.queue.fill(),
            dropped_frames: self.queue.dropped.load(Ordering::Relaxed),
            underruns: self.queue.underruns.load(Ordering::Relaxed),
            underrun_events: self.queue.underrun_events.load(Ordering::Relaxed),
            device_xruns: self.queue.device_xruns.load(Ordering::Relaxed),
            high_water: self.queue.high_water.load(Ordering::Relaxed) as usize,
            device_error: self.queue.failed.load(Ordering::Acquire),
            correction_ppm: self.drift.as_ref().map_or(0.0, |drift| drift.servo.ppm),
            ..Default::default()
        }
    }

    fn rate_hz(&self) -> u32 {
        self.rate
    }

    fn write_mono(&mut self, epoch: u64, frames: &[f32]) -> Result<WriteReport> {
        self.queue.check_device()?;
        if self.epoch.is_none_or(|old| epoch > old) {
            self.invalidate(epoch);
        }
        if self.epoch != Some(epoch) || self.queue.stopped.load(Ordering::Acquire) {
            self.queue
                .dropped
                .fetch_add(frames.len() as u64, Ordering::Relaxed);
            return Ok(WriteReport {
                written: 0,
                dropped: frames.len(),
            });
        }
        if let Some(drift) = &mut self.drift {
            drift.push(&self.queue, frames)
        } else {
            Ok(self.queue.push(frames))
        }
    }

    fn invalidate(&mut self, epoch: u64) {
        if self.epoch.is_some_and(|old| epoch < old) {
            return;
        }
        self.epoch = Some(epoch);
        self.queue.invalidate();
        if let Some(drift) = &mut self.drift {
            drift.reset();
        }
    }

    fn finish_with_tail_interruptible(
        &mut self,
        epoch: u64,
        frames: &[f32],
        stop: &mut dyn FnMut() -> bool,
    ) -> Result<()> {
        if stop() {
            return self.stop();
        }
        // Below prefill the callback will not make room. Fill the FIFO first,
        // then feed the rest of the replay as the callback releases slots.
        let n = if self.drift.is_some()
            || self.epoch.is_some_and(|old| epoch < old)
            || self.queue.stopped.load(Ordering::Acquire)
        {
            frames.len()
        } else {
            frames.len().min(self.queue.free())
        };
        let write = self.write_mono(epoch, &frames[..n]);
        write.and(self.drain(&frames[n..], stop))
    }

    fn finish(&mut self) -> Result<()> {
        self.finish_interruptible(&mut || false)
    }

    fn finish_interruptible(&mut self, stop: &mut dyn FnMut() -> bool) -> Result<()> {
        self.drain(&[], stop)
    }
}

impl CpalSink {
    fn drain(&mut self, tail: &[f32], stop: &mut dyn FnMut() -> bool) -> Result<()> {
        if self.queue.stopped.load(Ordering::Acquire) {
            return self.stop();
        }
        if let Some(drift) = &mut self.drift {
            self.queue
                .dropped
                .fetch_add(drift.pending.len() as u64, Ordering::Relaxed);
            drift.pending.clear();
        }
        let deadline = Instant::now() + Duration::from_millis(100);
        self.queue.drain(tail, || {
            thread::sleep(Duration::from_millis(2));
            Instant::now() < deadline && !stop()
        });
        self.stop()
    }
}

impl Drop for CpalSink {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub fn output_devices() -> Vec<(String, String)> {
    output::devices().unwrap_or_default()
}

fn open_stream(output: &str, live: bool) -> Result<(Arc<PcmQueue>, u32, Stream)> {
    let output::PlaybackDevice {
        device,
        default,
        preferred,
    } = output::resolve(output)?;
    open_config(&device, preferred, live).or_else(|error| {
        if preferred != default && pcm_supported(&default) {
            open_config(&device, default, live)
        } else {
            Err(error)
        }
    })
}

fn open_config(
    device: &Device,
    config: SupportedStreamConfig,
    live: bool,
) -> Result<(Arc<PcmQueue>, u32, Stream)> {
    let rate = config.sample_rate();
    let mut stream_config = config.config();
    if let SupportedBufferSize::Range { min, max } = *config.buffer_size() {
        stream_config.buffer_size = BufferSize::Fixed((rate / 100).clamp(min, max));
    }
    let make = |stream_config: cpal::StreamConfig| -> Result<_> {
        macro_rules! stream {
            ($sample:ty) => {
                build_stream::<$sample>(device, stream_config, live)
            };
        }
        match config.sample_format() {
            SampleFormat::F32 => stream!(f32),
            SampleFormat::F64 => stream!(f64),
            SampleFormat::I8 => stream!(i8),
            SampleFormat::I16 => stream!(i16),
            SampleFormat::I24 => stream!(I24),
            SampleFormat::I32 => stream!(i32),
            SampleFormat::I64 => stream!(i64),
            SampleFormat::U8 => stream!(u8),
            SampleFormat::U16 => stream!(u16),
            SampleFormat::U24 => stream!(U24),
            SampleFormat::U32 => stream!(u32),
            SampleFormat::U64 => stream!(u64),
            _ => Err("Unsupported PCM audio output format".into()),
        }
    };
    let (queue, stream) = make(stream_config).or_else(|_| make(config.config()))?;
    Ok((queue, rate, stream))
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: cpal::StreamConfig,
    live: bool,
) -> Result<(Arc<PcmQueue>, Stream)> {
    let channels = config.channels as usize;
    let queue = Arc::new(OnceLock::<Arc<PcmQueue>>::new());
    let playback = Arc::clone(&queue);
    let status = Arc::clone(&queue);
    let first_period = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&first_period);
    let mut consumer: Option<Consumer> = None;
    let failed = Arc::new(AtomicBool::new(false));
    let stream_failed = Arc::clone(&failed);
    let stream = device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            if consumer.is_none() {
                if let Some(queue) = playback.get() {
                    consumer = Some(Consumer::new(Arc::clone(queue)));
                } else {
                    observed.store(data.len() / channels, Ordering::Relaxed);
                    data.fill(T::from_sample(0.0));
                    return;
                }
            }
            consumer.as_mut().unwrap().render(data, channels);
        },
        move |error| match error.kind() {
            ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
            ErrorKind::Xrun => {
                if let Some(queue) = status.get() {
                    queue.device_xruns.fetch_add(1, Ordering::Relaxed);
                }
            }
            _ => stream_failed.store(true, Ordering::Release),
        },
        Some(Duration::from_secs(2)),
    )?;
    let reported = stream.buffer_size().ok().filter(|&n| n > 0);
    let fifo = queue_for_device_period(config.sample_rate, reported, failed, live, || {
        // Some backends expose the period only through their first callback.
        stream.play()?;
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let frames = first_period.load(Ordering::Relaxed);
            if frames != 0 {
                return Ok(frames);
            }
            if Instant::now() >= deadline {
                return Err("Audio output period unavailable".into());
            }
            thread::sleep(Duration::from_millis(1));
        }
    })?;
    queue.get_or_init(|| Arc::clone(&fifo));
    if reported.is_some() {
        stream.play()?;
    }
    Ok((fifo, stream))
}

fn queue_for_device_period(
    rate: u32,
    reported: Option<u32>,
    failed: Arc<AtomicBool>,
    live: bool,
    callback_period: impl FnOnce() -> Result<usize>,
) -> Result<Arc<PcmQueue>> {
    let period = match reported {
        Some(n) => n as usize,
        None => callback_period()?,
    };
    Ok(Arc::new(PcmQueue::new(rate, period, failed, live)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::SupportedStreamConfigRange;
    use tdigi_core::Cancel;
    use tdigi_core::listen::output::select_config;

    fn queue(rate: u32, period: usize) -> Arc<PcmQueue> {
        Arc::new(PcmQueue::new(rate, period, Arc::default(), false).unwrap())
    }

    #[test]
    fn bursty_rtl_iq_plays_continuously() {
        use tdigi_core::{
            listen::{Demodulator, ListenMode, VfoPlan},
            source::IqBlock,
        };

        // SoapyRTLSDR's 262144-byte transfer is eight 16384-sample reads
        // at once, every 64 ms. Exactly nine tone cycles per read.
        const RATE: u32 = 48_000;
        const BURSTS: usize = 24;
        let mut iq = IqBlock {
            first_index: 0,
            samples: vec![0.0_f32.into(); 16_384],
        };
        for (i, sample) in iq.samples.iter_mut().enumerate() {
            let phase = std::f64::consts::TAU * 1_125.0 * i as f64 / 2_048_000.0;
            sample.re = 0.5 * phase.cos() as f32;
            sample.im = 0.5 * phase.sin() as f32;
        }
        let mut plan = VfoPlan::new(21_030_000, ListenMode::Usb);
        plan.agc = false;
        let mut dsp = Demodulator::new(2_048_000, plan.dial_hz, plan, RATE).unwrap();
        let pcm: Vec<_> = (0..BURSTS * 8)
            .map(|_| dsp.push(&iq.samples).unwrap())
            .collect();

        let mut failures = 0;
        for jitter in [false, true] {
            for period in [128, 256, 480, 512, 1024] {
                let mut sink = CpalSink::open_with(true, move |live| {
                    let queue =
                        queue_for_device_period(RATE, None, Arc::default(), live, || Ok(period))?;
                    Ok((queue, RATE, ()))
                })
                .unwrap();
                let mut consumer = Consumer::new(sink.queue.clone());
                let mut stereo = vec![0.0_f32; 2 * period];
                let mut played = Vec::new();
                let mut starved = 0;
                let mut next = 0;
                for (burst, blocks) in pcm.as_chunks::<8>().0.iter().enumerate() {
                    // Virtual time in device frames. In the second pass, delay
                    // some deliveries and spread each burst over 7 ms of DSP.
                    for (i, block) in blocks.iter().enumerate() {
                        let delay = if jitter {
                            [0, 16, 4, 8][burst % 4] + i
                        } else {
                            0
                        };
                        let arrival = (burst * 64 + delay) * 48;
                        while next < arrival {
                            let before = sink.stats().underruns;
                            consumer.render(&mut stereo, 2);
                            starved += usize::from(sink.stats().underruns > before);
                            played.extend(stereo.as_chunks::<2>().0.iter().map(|frame| frame[0]));
                            next += period;
                        }
                        sink.write_mono(1, block).unwrap();
                    }
                }
                // Independent waveform oracle. A 0.25 peak, 1125 Hz tone at
                // 48 kHz changes by <= 0.037 per frame. Check both jumps
                // and silent stretches, including rebuffering between callbacks.
                let steady = &played[48 * 200..];
                let jumps = steady
                    .windows(2)
                    .filter(|w| (w[1] - w[0]).abs() > 0.05)
                    .count();
                let quiet = steady
                    .as_chunks::<48>()
                    .0
                    .iter()
                    .filter(|ms| ms.iter().all(|v| v.abs() < 0.1))
                    .count();
                let stats = sink.stats();
                assert_eq!(stats.underrun_events, starved as u64);
                let onset = played
                    .iter()
                    .position(|sample| sample.abs() > 0.01)
                    .unwrap();
                // The first burst arrives after acquiring 64 ms of IQ.
                let onset_ms = 64.0 + onset as f64 * 1000.0 / f64::from(RATE);
                eprintln!(
                    "jitter={jitter} period={period} onset_ms={onset_ms:.2} starved={starved} missing={} dropped={} jumps={jumps} quiet_ms={quiet}",
                    stats.underruns, stats.dropped_frames
                );
                if starved + jumps + quiet > 0 || stats.dropped_frames > 0 {
                    failures += 1;
                }
            }
        }
        assert_eq!(failures, 0);
    }

    #[test]
    fn output_configuration_prefers_48k_float_and_falls_back_to_actual_default() {
        let default =
            SupportedStreamConfig::new(2, 44_100, SupportedBufferSize::Unknown, SampleFormat::I16);
        let ranges = [
            SupportedStreamConfigRange::new(
                2,
                44_100,
                48_000,
                SupportedBufferSize::Unknown,
                SampleFormat::I16,
            ),
            SupportedStreamConfigRange::new(
                1,
                48_000,
                48_000,
                SupportedBufferSize::Unknown,
                SampleFormat::F32,
            ),
        ];
        let actual = select_config(default, ranges).unwrap();
        assert_eq!(actual.sample_rate(), 48_000);
        assert_eq!(actual.sample_format(), SampleFormat::F32);
        assert_eq!(select_config(default, []).unwrap(), default);

        let other =
            SupportedStreamConfig::new(2, 96_000, SupportedBufferSize::Unknown, SampleFormat::I16);
        assert_eq!(select_config(other, []).unwrap().sample_rate(), 96_000);
        let surround =
            SupportedStreamConfig::new(6, 48_000, SupportedBufferSize::Unknown, SampleFormat::F32);
        assert!(select_config(surround, []).is_err());
    }

    #[test]
    fn stalled_device_close_releases_the_session_and_silences_pending_pcm() {
        struct BlockedDevice {
            closing: mpsc::Sender<()>,
            release: mpsc::Receiver<()>,
            closed: mpsc::Sender<()>,
        }
        impl Drop for BlockedDevice {
            fn drop(&mut self) {
                let _ = self.closing.send(());
                let _ = self.release.recv();
                let _ = self.closed.send(());
            }
        }

        let timeout = Duration::from_secs(5);
        for finish in [false, true] {
            let (closing, started) = mpsc::channel();
            let (resume, release) = mpsc::channel();
            let (closed, finished) = mpsc::channel();
            let mut sink = CpalSink::open_with(false, move |_| {
                Ok((
                    queue(48_000, 480),
                    48_000,
                    BlockedDevice {
                        closing,
                        release,
                        closed,
                    },
                ))
            })
            .unwrap();
            sink.write_mono(1, &[0.5; 1300]).unwrap();
            let mut consumer = Consumer::new(Arc::clone(&sink.queue));
            let (done, session) = mpsc::channel();
            let caller = thread::spawn(move || {
                let results = finish.then(|| [sink.finish(), sink.finish()]);
                drop(sink);
                done.send(results).unwrap();
            });
            started.recv_timeout(timeout).unwrap();
            let mut samples = [1.0_f32; 480];
            consumer.render(&mut samples, 1);
            assert_eq!(samples, [0.0; 480]);
            let returned = session.recv_timeout(timeout);
            resume.send(()).unwrap();
            finished.recv_timeout(timeout).unwrap();
            caller.join().unwrap();
            let results = returned.expect("session waited for the blocked driver");
            if finish {
                for result in results.unwrap() {
                    assert!(result.unwrap_err().to_string().contains("confirm"));
                }
            }
        }
    }

    #[test]
    fn confirmed_device_close_is_complete_before_finish_returns() {
        struct Device(mpsc::Sender<()>);
        impl Drop for Device {
            fn drop(&mut self) {
                self.0.send(()).unwrap();
            }
        }
        let (notice, closed) = mpsc::channel();
        let mut sink = CpalSink::open_with(false, move |_| {
            Ok((queue(48_000, 480), 48_000, Device(notice)))
        })
        .unwrap();
        sink.finish().unwrap();
        closed.try_recv().expect("the device is still open");
        sink.finish().unwrap();
        assert_eq!(closed.try_recv(), Err(mpsc::TryRecvError::Disconnected));
    }

    #[test]
    fn replay_tail_preserves_every_sample_across_prefill_and_ring_wrap() {
        let mut sink = replay_sink();
        let queue = Arc::clone(&sink.queue);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        let pcm: Vec<_> = (1..=3072).map(|n| n as f32 / 4096.0).collect();
        let (head, tail) = pcm.split_at(1104);
        sink.write_mono(1, head).unwrap();
        let mut period = [0.0_f32; 480];
        consumer.render(&mut period, 1);
        assert_eq!(period, [0.0; 480]);
        let mut played = Vec::new();
        queue.drain(tail, || {
            consumer.render(&mut period, 1);
            played.extend_from_slice(&period);
            played.len() <= pcm.len()
        });
        assert_eq!(sink.stats().dropped_frames, 0);
        assert_eq!(&played[..pcm.len()], pcm);
        assert!(played[pcm.len()..].iter().all(|&sample| sample == 0.0));
    }

    #[test]
    fn stalled_replay_drain_stops_and_counts_unwritten_tail() {
        let (done, result) = mpsc::channel();
        thread::spawn(move || {
            let mut sink = replay_sink();
            sink.write_mono(1, &[0.25; 1104]).unwrap();
            sink.finish_with_tail(1, &[0.5; 1968], &Cancel::new())
                .unwrap();
            done.send(sink).unwrap();
        });
        let sink = result.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(sink.queue.stopped.load(Ordering::Acquire));
        assert_eq!(sink.stats().dropped_frames, 192);
        assert!(!sink.queue.overflow.load(Ordering::Acquire));
    }

    #[test]
    fn replay_tail_reports_device_loss_and_unconfirmed_close() {
        struct LostDevice(Arc<AtomicBool>);
        impl Drop for LostDevice {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        let mut sink = CpalSink::open_with(false, |_| {
            let queue = queue(48_000, 480);
            let device = LostDevice(Arc::clone(&queue.failed));
            Ok((queue, 48_000, device))
        })
        .unwrap();
        assert!(sink.finish_with_tail(1, &[], &Cancel::new()).is_err());
        assert!(sink.stats().device_error);

        let mut sink = replay_sink();
        sink.close = StreamClose::Open(mpsc::channel().0);
        let error = sink.finish_with_tail(1, &[], &Cancel::new()).unwrap_err();
        assert!(error.to_string().contains("confirm"));
        assert!(sink.finish().is_err());
    }

    #[test]
    fn stale_sink_epochs_and_device_errors_are_reported() {
        let mut sink = replay_sink();
        let queue = Arc::clone(&sink.queue);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        let report = sink.write_mono(2, &vec![0.5; 1300]).unwrap();
        assert_eq!(report.written, 1300);
        sink.invalidate(3);
        sink.invalidate(2);
        let report = sink.write_mono(2, &[0.75; 64]).unwrap();
        assert_eq!(report.dropped, 64);
        sink.write_mono(3, &vec![-0.5; 1300]).unwrap();
        let mut data = [0.0_f32; 64];
        consumer.render(&mut data, 1);
        assert_eq!(data, [-0.5; 64]);
        assert_eq!(sink.stats().dropped_frames, 1364);
        queue.failed.store(true, Ordering::Release);
        assert!(sink.write_mono(3, &[0.5; 64]).is_err());
        assert!(sink.stats().device_error);
        for _ in 0..2 {
            assert_eq!(
                sink.finish().unwrap_err().to_string(),
                "Audio output unavailable"
            );
        }
        assert!(queue.stopped.load(Ordering::Acquire));
        consumer.render(&mut data, 1);
        assert_eq!(data, [0.0; 64]);
    }

    fn replay_sink() -> CpalSink {
        CpalSink {
            queue: queue(48_000, 480),
            rate: 48_000,
            epoch: None,
            drift: None,
            close: StreamClose::Confirmed,
        }
    }

    #[test]
    fn mute_during_drain_silences_the_remaining_callback_frames() {
        let mut sink = replay_sink();
        let mut consumer = Consumer::new(Arc::clone(&sink.queue));
        sink.write_mono(1, &[0.5; 256]).unwrap();
        let mut played = Vec::new();
        sink.finish_interruptible(&mut || {
            let mut frames = [0.0; 64];
            consumer.render(&mut frames, 1);
            played.extend(frames);
            true
        })
        .unwrap();
        assert_eq!(played, [0.5; 64]);
        let mut tail = [1.0; 192];
        consumer.render(&mut tail, 1);
        assert_eq!(tail, [0.0; 192]);
        assert_eq!(sink.stats().dropped_frames, 192);
    }

    #[test]
    fn mute_interrupts_a_replay_tail_larger_than_the_playback_queue() {
        let mut sink = replay_sink();
        let queue = Arc::clone(&sink.queue);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        let pcm = vec![0.5; queue.free() + 192];
        let mut period = [0.0; 64];
        sink.finish_with_tail_interruptible(1, &pcm, &mut || {
            if !queue.draining.load(Ordering::Acquire) {
                return false;
            }
            consumer.render(&mut period, 1);
            true
        })
        .unwrap();
        assert_eq!(period, [0.5; 64]);
        consumer.render(&mut period, 1);
        assert_eq!(period, [0.0; 64]);
        assert_eq!(
            sink.stats().dropped_frames,
            (pcm.len() - period.len()) as u64
        );
    }

    #[test]
    fn callbacks_convert_every_channel_and_unsigned_silence() {
        let queue = queue(48_000, 480);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        queue.push(&vec![0.5; 1500]);
        for size in [64, 128, 257, 1024] {
            let mut data = vec![0_u16; size * 2];
            consumer.render(&mut data, 2);
            assert!(data.as_chunks::<2>().0.iter().all(|x| x[0] == x[1]));
            assert!(data.iter().all(|&x| x == 49152 || x == 32768));
        }
        assert_eq!(queue.fill(), 27);
        let mut data = [0_u16; 64];
        consumer.render(&mut data, 1);
        assert_eq!(&data[..27], &[49152; 27]);
        assert_eq!(&data[27..], &[32768; 37]);
        assert_eq!(queue.underruns.load(Ordering::Relaxed), 37);
        assert_eq!(queue.underrun_events.load(Ordering::Relaxed), 1);
        consumer.render(&mut data, 1);
        assert_eq!(queue.underrun_events.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn low_rate_device_drains_full_periods_without_silence() {
        const PERIOD: usize = 2048;
        for reported in [Some(PERIOD as u32), None] {
            let queue = queue_for_device_period(16_000, reported, Arc::default(), false, || {
                assert!(reported.is_none());
                Ok(PERIOD)
            })
            .unwrap();
            let mut consumer = Consumer::new(queue.clone());
            let mono = vec![0.5f32; PERIOD];
            let mut stereo = vec![0.0f32; 2 * PERIOD];
            for _ in 0..8 {
                assert_eq!(queue.push(&mono).dropped, 0);
                consumer.render(&mut stereo, 2);
                assert!(stereo.iter().all(|&sample| sample == 0.5));
            }
            assert_eq!(queue.underruns.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn bounded_overflow_discards_stale_latency() {
        let queue = queue(48_000, 480);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        let input = vec![0.4; 8000];
        let report = queue.push(&input);
        assert_eq!(report.written, 2880);
        assert_eq!(report.dropped, 5120);
        assert_eq!(queue.fill(), 2880);
        let mut data = [0.0_f32; 80];
        consumer.render(&mut data, 1);
        assert!(data.iter().all(|&v| v == 0.4));
        assert_eq!(queue.fill(), 1120);
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 5120 + 1680);
    }

    #[test]
    fn generation_change_and_device_loss_gate_pcm() {
        let queue = queue(44_100, 480);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        queue.push(&vec![0.75; 1400]);
        let mut data = [0.0_f32; 120];
        consumer.render(&mut data, 1);
        assert!(data.iter().all(|&v| v == 0.75));
        queue.invalidate();
        queue.push(&vec![-0.25; 1300]);
        consumer.render(&mut data, 1);
        assert!(data.iter().all(|&v| v == -0.25));
        queue.failed.store(true, Ordering::Release);
        consumer.render(&mut data, 1);
        assert_eq!(data, [0.0; 120]);
    }

    #[test]
    fn retune_after_ready_check_preserves_the_first_frames_for_prefill() {
        let queue = queue(48_000, 480);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        let mut prefill = vec![0.5; queue.target];
        queue.push(&prefill);
        consumer.render(&mut prefill, 1);
        assert_eq!(queue.fill(), 0);

        consumer.sync_generation();
        assert!(consumer.ready);
        queue.invalidate();
        prefill[..2].copy_from_slice(&[-0.5, 0.25]);
        queue.push(&prefill[..queue.target - 1]);
        assert_eq!(consumer.pop_ready(), None);

        let mut stereo = [1.0_f32; 4];
        consumer.render(&mut stereo, 2);
        assert_eq!(stereo, [0.0; 4]);
        queue.push(&[0.5]);
        consumer.render(&mut stereo, 2);
        assert_eq!(stereo, [-0.5, -0.5, 0.25, 0.25]);
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn second_retune_during_rebuffer_keeps_the_newest_pcm() {
        let queue = queue(48_000, 480);
        let mut consumer = Consumer::new(Arc::clone(&queue));
        queue.push(&[0.5; 320]);
        queue.invalidate();
        let observed = queue.generation.load(Ordering::Acquire);
        queue.invalidate();
        queue.push(&[-0.5; 240]);
        consumer.rebuffer(observed);

        let mut stereo = [1.0_f32; 4];
        consumer.render(&mut stereo, 2);
        assert_eq!(stereo, [0.0; 4]);
        assert_eq!(queue.fill(), 240);
        assert_eq!(queue.dropped.load(Ordering::Relaxed), 320);
    }

    #[test]
    fn spsc_indices_keep_pcm_order_across_concurrent_ring_wraps() {
        let queue = queue(48_000, 480);
        let input: Vec<f32> = (0..50_000).map(|i| i as f32 / 100_000.0).collect();
        let writer_queue = Arc::clone(&queue);
        let deadline = Instant::now() + Duration::from_secs(10);
        thread::scope(|scope| {
            let input = &input;
            scope.spawn(move || {
                let mut pending = input.as_slice();
                while !pending.is_empty() {
                    let free = writer_queue.free();
                    if free == 0 {
                        assert!(Instant::now() < deadline, "writer stalled");
                        thread::yield_now();
                        continue;
                    }
                    let n = free.min(137).min(pending.len());
                    let report = writer_queue.push(&pending[..n]);
                    assert_eq!(report.written, n);
                    assert_eq!(report.dropped, 0);
                    pending = &pending[n..];
                }
            });
            let mut consumer = Consumer::new(Arc::clone(&queue));
            consumer.sync_generation();
            consumer.ready = true;
            for &expected in input {
                loop {
                    if let Some(sample) = consumer.pop() {
                        assert_eq!(sample, expected);
                        break;
                    }
                    assert!(Instant::now() < deadline, "reader stalled");
                    thread::yield_now();
                }
            }
        });
        assert_eq!(queue.fill(), 0);
    }

    #[test]
    #[ignore = "20 minutes of virtual playback, run in release mode"]
    fn bursty_pcm_tracks_independent_speaker_clocks() {
        // Without rate correction, 200 ppm consumes 120 ms of headroom
        // in ten minutes, more than the available buffer on either side.
        for clock_ppm in [-200_i64, 200] {
            let queue = Arc::new(PcmQueue::new(48_000, 480, Arc::default(), true).unwrap());
            let mut consumer = Consumer::new(queue.clone());
            let mut drift = Drift::new(48_000).unwrap();
            let mut next = 0;
            let mut output = [0.0_f32; 480];
            let mut corrected_frames = 0;
            for burst in 0..9_375 {
                let arrival_ms = burst * 64 + [0, 16, 4, 8][burst as usize % 4];
                while next * 1_000_000 < arrival_ms * (1_000_000 + clock_ppm) {
                    consumer.render(&mut output, 1);
                    if next > 200 {
                        assert!(output.iter().all(|&x| (x - 0.25).abs() < 0.01));
                    }
                    next += 10;
                }
                let report = drift.push(&queue, &[0.25; 3072]).unwrap();
                if burst >= 6_250 {
                    corrected_frames += report.written;
                }
            }
            // Average over the final 200 s. Instantaneous correction varies
            // with the phase of each burst relative to the speaker callback.
            let ppm = (corrected_frames as f64 / 9_600_000.0 - 1.0) * 1e6;
            eprintln!("speaker={clock_ppm} ppm measured={ppm:.1} ppm");
            assert_eq!(queue.underruns.load(Ordering::Relaxed), 0);
            assert_eq!(queue.dropped.load(Ordering::Relaxed), 0);
            assert!((ppm - clock_ppm as f64).abs() < 20.0);
        }
    }

    #[test]
    fn clock_servo_recovers_both_skew_directions_and_saturates_safely() {
        for skew in [-200.0, 200.0] {
            let mut servo = ClockServo::default();
            let mut fill_ms = 25.0;
            let dt = 0.01;
            for _ in 0..60_000 {
                let ppm = servo.update(fill_ms - 25.0, dt);
                fill_ms += (skew + ppm) * dt / 1000.0;
                assert!((20.0..30.0).contains(&fill_ms), "{fill_ms}");
                assert!(ppm.abs() <= 300.0);
            }
            assert!((servo.ppm + skew).abs() < 1.0);
            assert!((fill_ms - 25.0).abs() < 0.1);
        }
        let mut servo = ClockServo::default();
        for _ in 0..100_000 {
            assert!(servo.update(35.0, 0.005).abs() <= 300.0);
        }
        assert!((servo.ppm + 300.0).abs() < 0.01);
    }

    #[test]
    fn drift_converter_preserves_finite_irregular_pcm_at_44100_and_96000() {
        for rate in [44_100, 96_000] {
            let queue = queue(rate, 480);
            let mut drift = Drift::new(rate).unwrap();
            let mut consumer = Consumer::new(Arc::clone(&queue));
            for i in 0..100 {
                let frames = vec![0.5; rate as usize / 100 + i % 3];
                drift.push(&queue, &frames).unwrap();
                let mut data = vec![0.0_f32; rate as usize / 100];
                consumer.render(&mut data, 1);
                assert!(data.iter().all(|v| v.is_finite()));
                if i > 10 {
                    assert!(data.iter().all(|v| (v - 0.5).abs() < 0.01));
                }
            }
            assert_eq!(queue.underruns.load(Ordering::Relaxed), 0);
            assert_eq!(queue.dropped.load(Ordering::Relaxed), 0);
        }
    }
}
