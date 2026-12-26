//! Explicitly mapped audio capture channels sharing one device clock.
use crate::{
    Cancel, Result,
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

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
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
    stop: mpsc::Sender<mpsc::Sender<()>>,
}

impl CaptureOwner {
    fn channels(
        self,
        rate: u32,
        started_utc: time::OffsetDateTime,
        receivers: Vec<mpsc::Receiver<AudioBlock>>,
        failed: Arc<AtomicBool>,
    ) -> Vec<CaptureChannel> {
        let owner = Arc::new(self);
        receivers
            .into_iter()
            .map(|received| CaptureChannel {
                rate,
                started_utc,
                received,
                failed: failed.clone(),
                _owner: owner.clone(),
            })
            .collect()
    }
}

impl Drop for CaptureOwner {
    fn drop(&mut self) {
        // Normally the device must be released before a restart. A driver
        // stuck inside a native read can also block CPAL's stream destructor.
        let (closed, wait) = mpsc::channel();
        if self.stop.send(closed).is_ok() {
            let _ = wait.recv_timeout(CLOSE_TIMEOUT);
        }
    }
}

pub struct CaptureChannel {
    rate: u32,
    started_utc: time::OffsetDateTime,
    received: mpsc::Receiver<AudioBlock>,
    failed: Arc<AtomicBool>,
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
    fn rate_hz(&self) -> u32 {
        self.rate
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if self.failed.load(Ordering::Acquire) {
                return Err(CAPTURE_ERROR.into());
            }
            // A live device handle can outlast its last callback.
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "No audio received. Check the input and restart capture.",
                )
                .into());
            }
            match self
                .received
                .recv_timeout(remaining.min(Duration::from_millis(50)))
            {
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
        let (tx, rx) = mpsc::sync_channel(32);
        senders.push(tx);
        receivers.push(rx);
    }
    let failed = Arc::new(AtomicBool::new(false));
    let worker_failed = failed.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = mpsc::channel::<mpsc::Sender<()>>();
    thread::Builder::new()
        .name("receiver-audio-input".into())
        .spawn(
            move || match start_input(&device_id, channels, senders, worker_failed) {
                Ok((rate, started_utc, stream)) => {
                    if ready_tx.send(Ok((rate, started_utc))).is_ok()
                        && let Ok(closed) = stop_rx.recv()
                    {
                        drop(stream);
                        let _ = closed.send(());
                    }
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            },
        )?;
    let (rate, started_utc) = ready_rx.recv_timeout(CAPTURE_TIMEOUT)??;
    Ok(CaptureOwner { stop: stop_tx }.channels(rate, started_utc, receivers, failed))
}

fn start_input(
    device_id: &str,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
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

fn build<T: SizedSample + Copy>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
{
    let count = usize::from(config.channels);
    let mut first = 0u64;
    let callback_failed = failed.clone();
    Ok(device.build_input_stream(
        *config,
        move |data: &[T], _| {
            if dispatch(data, count, &channels, &senders, &mut first).is_err() {
                callback_failed.store(true, Ordering::Release);
            }
        },
        move |_| {
            failed.store(true, Ordering::Release);
        },
        None,
    )?)
}

fn dispatch<T: Copy>(
    data: &[T],
    count: usize,
    channels: &[usize],
    senders: &[mpsc::SyncSender<AudioBlock>],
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
    for (&channel, sender) in channels.iter().zip(senders) {
        let samples = data
            .chunks_exact(count)
            .map(|frame| f32::from_sample(frame[channel]))
            .collect();
        match sender.try_send(AudioBlock {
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
    fn a_blocked_driver_close_cannot_hold_the_session_open() {
        let (stop, stopping) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let worker = thread::spawn(move || {
            let _close = stopping.recv().unwrap();
            blocked.recv_timeout(Duration::from_secs(5))
        });
        drop(CaptureOwner { stop });
        release.send(()).unwrap();
        worker.join().unwrap().unwrap();
    }

    #[test]
    fn stalled_input_fails_even_when_the_device_keeps_the_callback_alive() {
        use crate::radio::{CentreProvenance, audio::AudioDecodeSource};

        let (sender, received) = mpsc::sync_channel(1);
        let senders = [sender];
        let mut first = 0;
        dispatch(&[0.0f32; 64], 1, &[0], &senders, &mut first).unwrap();
        dispatch::<f32>(&[], 1, &[0], &senders, &mut first).unwrap();
        let (stop, stopped) = mpsc::channel();
        let owner = CaptureOwner { stop };
        let worker = thread::spawn(move || {
            // Keep the device open, but let a regression fail instead of hanging.
            let closed = stopped.recv_timeout(Duration::from_secs(10));
            drop(senders);
            closed.unwrap().send(()).unwrap();
        });
        let started_utc = time::OffsetDateTime::UNIX_EPOCH;
        let channel = owner
            .channels(48_000, started_utc, vec![received], Arc::default())
            .pop()
            .unwrap();
        let mut source = AudioDecodeSource::new(
            Box::new(channel),
            14_074_000,
            started_utc,
            CentreProvenance::Verified,
            true,
        )
        .unwrap();
        let cancel = Cancel::default();
        let silence = source.read_block(&cancel).unwrap().unwrap();
        assert_eq!(silence.samples.len(), 64);
        assert!(
            silence
                .samples
                .iter()
                .all(|sample| sample.norm_sqr() == 0.0)
        );
        let error = source.read_block(&cancel).unwrap_err();
        assert_eq!(
            error
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind),
            Some(std::io::ErrorKind::TimedOut),
            "{error}"
        );
        drop(source);
        worker.join().unwrap();
    }

    #[test]
    fn input_stays_open_until_the_last_channel_is_released() {
        let (left, lrx) = mpsc::sync_channel(1);
        let (right, rrx) = mpsc::sync_channel(1);
        let (stop, stopping) = mpsc::channel();
        let started = time::OffsetDateTime::UNIX_EPOCH;
        let mut channels = CaptureOwner { stop }
            .channels(48_000, started, vec![lrx, rrx], Arc::default())
            .into_iter();
        let mut left_source = channels.next().unwrap();
        let mut right_source = channels.next().unwrap();
        let senders = [left, right];
        let cancel = Cancel::new();
        let mut first = 0;
        dispatch(&[0.5f32, -0.25], 2, &[0, 1], &senders, &mut first).unwrap();
        assert_eq!(
            left_source.read_audio(&cancel).unwrap().unwrap().samples,
            [0.5]
        );
        assert_eq!(
            right_source.read_audio(&cancel).unwrap().unwrap().samples,
            [-0.25]
        );

        drop(left_source);
        assert!(matches!(
            stopping.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        dispatch(&[0.1f32, 0.75, 0.2, -0.5], 2, &[0, 1], &senders, &mut first).unwrap();
        let remaining = right_source.read_audio(&cancel).unwrap().unwrap();
        assert_eq!(remaining.first_index, 1);
        assert_eq!(remaining.samples, [0.75, -0.5]);

        let close = thread::spawn(move || drop(right_source));
        let ack = stopping.recv_timeout(Duration::from_secs(5)).unwrap();
        ack.send(()).unwrap();
        close.join().unwrap();
        assert!(matches!(
            stopping.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn split_channels_keep_one_timeline_and_detect_overflow() {
        let (left, lrx) = mpsc::sync_channel(1);
        let (right, rrx) = mpsc::sync_channel(1);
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
}
