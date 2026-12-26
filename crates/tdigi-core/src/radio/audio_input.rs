//! Explicitly mapped audio capture channels sharing one device clock.
use crate::{
    Cancel, CaptureLoss, Result,
    radio::interfaces::{AudioBlock, AudioSource, ReceiverBank, ReceiverDescriptor, ReceiverId},
    source::IqSource,
};
use cpal::{
    FromSample, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const CHANNEL_ERROR: &str = "Invalid audio channel. Choose a channel on this input.";
const CAPTURE_ERROR: &str = "Audio capture failed. Check the input and permissions.";

pub fn devices() -> Vec<(String, String)> {
    cpal::default_host()
        .input_devices()
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            Some((
                device.id().ok()?.to_string(),
                device.description().ok()?.name().to_owned(),
            ))
        })
        .collect()
}

pub fn input_info(device_id: &str) -> Result<(u32, usize)> {
    let device = input_device(device_id)?;
    let config = device.default_input_config()?;
    Ok((config.sample_rate(), usize::from(config.channels())))
}

fn input_device(device_id: &str) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let device = if device_id == "default" {
        host.default_input_device()
    } else {
        host.device_by_id(&device_id.parse()?)
    };
    device.ok_or_else(|| "Audio input missing. Select an available input.".into())
}

struct CaptureOwner {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for CaptureOwner {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct ChannelSender {
    blocks: mpsc::SyncSender<AudioBlock>,
    loss: CaptureLoss,
}

fn channel(capacity: usize) -> (ChannelSender, mpsc::Receiver<AudioBlock>) {
    let (blocks, received) = mpsc::sync_channel(capacity);
    (
        ChannelSender {
            blocks,
            loss: CaptureLoss::default(),
        },
        received,
    )
}

pub struct CaptureChannel {
    rate: u32,
    started_utc: time::OffsetDateTime,
    received: mpsc::Receiver<AudioBlock>,
    failed: Arc<AtomicBool>,
    loss: CaptureLoss,
    _owner: Arc<CaptureOwner>,
}

impl CaptureChannel {
    pub fn started_utc(&self) -> time::OffsetDateTime {
        self.started_utc
    }
}

/// A single capture device can be split into operator-mapped receiver channels.
pub struct AudioBank {
    ids: Vec<ReceiverId>,
    channels: HashMap<ReceiverId, CaptureChannel>,
}

impl AudioBank {
    pub fn open(device_id: String, mapping: Vec<(ReceiverId, usize)>) -> Result<Self> {
        if mapping.is_empty()
            || mapping
                .iter()
                .map(|(id, _)| id)
                .collect::<HashSet<_>>()
                .len()
                != mapping.len()
        {
            return Err(CHANNEL_ERROR.into());
        }
        let inputs = mapping.iter().map(|(_, index)| *index).collect();
        let streams = open_channels(device_id, inputs)?;
        let ids = mapping.iter().map(|(id, _)| id.clone()).collect();
        let channels = mapping.into_iter().map(|(id, _)| id).zip(streams).collect();
        Ok(Self { ids, channels })
    }
}

impl ReceiverBank for AudioBank {
    fn receivers(&self) -> Vec<ReceiverDescriptor> {
        self.ids
            .iter()
            .cloned()
            .map(|id| ReceiverDescriptor {
                id,
                rx_iq: false,
                rx_audio: true,
            })
            .collect()
    }
    fn open_iq(&mut self, _: &ReceiverId, _: &Cancel) -> Result<Box<dyn IqSource>> {
        Err("This input provides audio only. Select an IQ source for spectrum controls.".into())
    }
    fn open_audio(
        &mut self,
        receiver: &ReceiverId,
        cancel: &Cancel,
    ) -> Result<Box<dyn AudioSource>> {
        if cancel.is_cancelled() {
            return Err("Audio capture cancelled. Start again to resume.".into());
        }
        Ok(Box::new(
            self.channels
                .remove(receiver)
                .ok_or("Receiver unavailable. Check the audio input.")?,
        ))
    }
}

impl AudioSource for CaptureChannel {
    fn capture_loss(&self) -> Option<CaptureLoss> {
        Some(self.loss.clone())
    }
    fn rate_hz(&self) -> u32 {
        self.rate
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if self.failed.load(Ordering::Acquire) {
                return Err(CAPTURE_ERROR.into());
            }
            match self.received.recv_timeout(Duration::from_millis(50)) {
                Ok(block) => return Ok(Some(block)),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(CAPTURE_ERROR.into());
                }
            }
        }
    }
}

/// The selected indices are explicit: no radio-specific L/R mapping is assumed.
pub fn open_channels(device_id: String, channels: Vec<usize>) -> Result<Vec<CaptureChannel>> {
    if channels.is_empty()
        || channels.iter().copied().collect::<HashSet<_>>().len() != channels.len()
    {
        return Err(CHANNEL_ERROR.into());
    }
    let mut senders = Vec::with_capacity(channels.len());
    let mut receivers = Vec::with_capacity(channels.len());
    for _ in &channels {
        let (tx, rx) = channel(32);
        receivers.push((rx, tx.loss.clone()));
        senders.push(tx);
    }
    let failed = Arc::new(AtomicBool::new(false));
    let worker_failed = failed.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("receiver-audio-input".into())
        .spawn(
            move || match start_input(&device_id, channels, senders, worker_failed) {
                Ok((rate, started_utc, stream)) => {
                    if ready_tx.send(Ok((rate, started_utc))).is_ok() {
                        let _ = stop_rx.recv();
                    }
                    drop(stream);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            },
        )?;
    let (rate, started_utc) = ready_rx.recv_timeout(Duration::from_secs(5))??;
    let owner = Arc::new(CaptureOwner {
        stop: stop_tx,
        thread: Some(worker),
    });
    Ok(receivers
        .into_iter()
        .map(|(received, loss)| CaptureChannel {
            loss,
            rate,
            started_utc,
            received,
            failed: failed.clone(),
            _owner: owner.clone(),
        })
        .collect())
}

fn start_input(
    device_id: &str,
    channels: Vec<usize>,
    senders: Vec<ChannelSender>,
    failed: Arc<AtomicBool>,
) -> Result<(u32, time::OffsetDateTime, cpal::Stream)> {
    let device = input_device(device_id)?;
    let config = device.default_input_config()?;
    let count = usize::from(config.channels());
    if channels.iter().any(|&channel| channel >= count) {
        return Err(CHANNEL_ERROR.into());
    }
    let rate = config.sample_rate();
    let stream_config = config.config();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &stream_config, channels, senders, failed)?,
        SampleFormat::I16 => build::<i16>(&device, &stream_config, channels, senders, failed)?,
        SampleFormat::U16 => build::<u16>(&device, &stream_config, channels, senders, failed)?,
        _ => return Err("Unsupported audio format. Choose another input.".into()),
    };
    let started_utc = time::OffsetDateTime::now_utc();
    stream.play()?;
    Ok((rate, started_utc, stream))
}

#[derive(Clone)]
struct DeviceFailure {
    failed: Arc<AtomicBool>,
    channels: Vec<CaptureLoss>,
}

impl DeviceFailure {
    fn report(&self) {
        for channel in &self.channels {
            channel.report();
        }
        self.failed.store(true, Ordering::Release);
    }
}

fn build<T: SizedSample + Copy>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<ChannelSender>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let count = usize::from(config.channels);
    let mut first = 0u64;
    let failure = DeviceFailure {
        failed,
        channels: senders.iter().map(|s| s.loss.clone()).collect(),
    };
    let callback_failure = failure.clone();
    Ok(device.build_input_stream(
        *config,
        move |data: &[T], _| {
            if dispatch(data, count, &channels, &senders, &mut first).is_err() {
                callback_failure.report();
            }
        },
        move |_| failure.report(),
        None,
    )?)
}

fn dispatch<T: Copy>(
    data: &[T],
    count: usize,
    channels: &[usize],
    senders: &[ChannelSender],
    first: &mut u64,
) -> Result<()>
where
    f32: FromSample<T>,
{
    if count == 0 || !data.len().is_multiple_of(count) {
        return Err(CAPTURE_ERROR.into());
    }
    if data.is_empty() {
        return Ok(());
    }
    let arrived = Instant::now();
    for (&channel, sender) in channels.iter().zip(senders) {
        let samples = data
            .chunks_exact(count)
            .map(|frame| f32::from_sample(frame[channel]))
            .inspect(|sample| {
                // Revoke only this channel. Keep the block so AudioDecodeSource
                // can report the invalid sample in order after earlier audio.
                if !sample.is_finite() {
                    sender.loss.report();
                }
            })
            .collect();
        // Only a nonempty callback can extend capture eligibility. The
        // consumer may be blocked in CI-V or draining earlier samples.
        sender.loss.check_at(arrived, Some(Duration::from_secs(5)));
        match sender.blocks.try_send(AudioBlock {
            first_index: *first,
            samples,
        }) {
            Ok(()) | Err(mpsc::TrySendError::Disconnected(_)) => {}
            Err(mpsc::TrySendError::Full(_)) => {
                return Err(CAPTURE_ERROR.into());
            }
        }
    }
    *first = first
        .checked_add((data.len() / count) as u64)
        .ok_or(CAPTURE_ERROR)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_channels_keep_one_timeline_and_detect_overflow() {
        let (left, lrx) = channel(1);
        let (right, rrx) = channel(1);
        let mut first = 0;
        let senders = [left, right];
        dispatch(&[0.1f32, 0.8, 0.2, 0.9], 2, &[0, 1], &senders, &mut first).unwrap();
        let l = lrx.try_recv().unwrap();
        let r = rrx.try_recv().unwrap();
        assert_eq!((l.first_index, l.samples), (0, vec![0.1, 0.2]));
        assert_eq!((r.first_index, r.samples), (0, vec![0.8, 0.9]));
        dispatch(&[0.3f32, 0.7], 2, &[0, 1], &senders, &mut first).unwrap();
        assert_eq!(lrx.try_recv().unwrap().first_index, 2);
        assert!(dispatch(&[0.4f32, 0.6], 2, &[0, 1], &senders, &mut first).is_err());
    }

    #[test]
    fn capture_deadline_starts_with_samples_even_if_they_are_silent() {
        let (sender, blocks) = channel(1);
        let job = Cancel::new().child_with_capture_loss(Some(sender.loss.clone()));
        let mut first = 0;
        let senders = std::slice::from_ref(&sender);
        dispatch::<f32>(&[], 1, &[0], senders, &mut first).unwrap();
        let interval = Duration::from_secs(5);
        assert!(!sender.loss.check_at(Instant::now() + interval, None));
        assert!(!job.is_cancelled());

        dispatch(&[0.0_f32], 1, &[0], senders, &mut first).unwrap();
        assert_eq!(blocks.try_recv().unwrap().samples, [0.0]);
        assert!(sender.loss.check_at(Instant::now() + interval, None));
        assert!(job.is_cancelled());
    }

    #[test]
    fn only_the_receiver_with_invalid_samples_loses_transmit_permission() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let (right, rrx) = channel(2);
            let (left, lrx) = channel(2);
            let senders = [right, left];
            let mut first = 0;
            dispatch(&[0.5, 0.25], 2, &[1, 0], &senders, &mut first).unwrap();
            let capture = Cancel::new();
            let jobs = senders.each_ref().map(|sender| {
                capture
                    .child_with_capture_loss(Some(sender.loss.clone()))
                    .child()
            });
            assert!(jobs.iter().all(|job| !job.is_cancelled()));
            dispatch(&[-0.25, bad], 2, &[1, 0], &senders, &mut first).unwrap();
            assert!(jobs[0].is_cancelled());
            assert!(!jobs[1].is_cancelled());
            assert_eq!(rrx.try_recv().unwrap().samples, [0.25]);
            assert_eq!(rrx.try_recv().unwrap().samples[0].to_bits(), bad.to_bits());
            assert_eq!(lrx.try_recv().unwrap().samples, [0.5]);
            assert_eq!(lrx.try_recv().unwrap().samples, [-0.25]);
        }
    }

    #[test]
    fn capture_watch_revokes_transmit_before_the_audio_read_returns() {
        use crate::{
            Session,
            config::Slice,
            decoder::Mode,
            radio::{CentreProvenance, audio::AudioDecodeSource},
            session::CaptureWatch,
        };
        use std::{path::Path, sync::OnceLock};

        struct Input {
            channel: CaptureChannel,
            watch: Arc<OnceLock<CaptureWatch>>,
            failure: DeviceFailure,
            first: bool,
        }

        impl AudioSource for Input {
            fn rate_hz(&self) -> u32 {
                self.channel.rate_hz()
            }
            fn capture_loss(&self) -> Option<CaptureLoss> {
                self.channel.capture_loss()
            }
            fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
                if !self.first {
                    // Reproduce a device callback during a blocking read. Both
                    // checks must happen before Session observes the error.
                    let watch = self.watch.get().unwrap();
                    let issued = watch.current().expect("valid first block");
                    let job = issued.child();
                    assert!(!job.is_cancelled());
                    self.failure.report();
                    assert!(job.is_cancelled());
                    assert!(watch.current().is_none());
                }
                self.first = false;
                self.channel.read_audio(cancel)
            }
        }

        let (tx, received) = channel(1);
        dispatch(&[0.0_f32; 2048], 1, &[0], std::slice::from_ref(&tx), &mut 0).unwrap();
        let (stop, _) = mpsc::channel();
        let start = time::OffsetDateTime::UNIX_EPOCH;
        let watch = Arc::new(OnceLock::new());
        let failed = Arc::new(AtomicBool::new(false));
        let input = Input {
            channel: CaptureChannel {
                rate: 12_000,
                started_utc: start,
                received,
                failed: Arc::clone(&failed),
                loss: tx.loss.clone(),
                _owner: Arc::new(CaptureOwner { stop, thread: None }),
            },
            failure: DeviceFailure {
                failed,
                channels: vec![tx.loss.clone()],
            },
            watch: Arc::clone(&watch),
            first: true,
        };
        let source = AudioDecodeSource::new(
            Box::new(input),
            14_050_000,
            start,
            CentreProvenance::Verified,
            true,
        )
        .unwrap();
        let slice = Slice {
            name: "cw".into(),
            mode: Mode::Cw,
            decoder: "cw".into(),
            offset_hz: 0,
        };
        let session = Session::new_multi(Box::new(source), &[slice], Path::new("")).unwrap();
        assert!(watch.set(session.capture_watch()).is_ok());
        let progress = session.progress();
        let cancel = Cancel::new();
        let error = session.run_events(&cancel, |_| {}, None).unwrap_err();
        assert_eq!(error.to_string(), CAPTURE_ERROR);
        assert_eq!(progress.snapshot().captured_samples, 2048);
        assert!(!cancel.is_cancelled());
    }
}
