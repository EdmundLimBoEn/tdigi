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
    time::Duration,
};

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
    device.ok_or_else(|| "pending:radio.audio.input_missing".into())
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

pub struct CaptureChannel {
    rate: u32,
    started_utc: time::OffsetDateTime,
    received: mpsc::Receiver<AudioBlock>,
    failed: Arc<AtomicBool>,
    channel_failed: Arc<AtomicBool>,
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
            return Err("pending:radio.audio.invalid_channels".into());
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
        Err("pending:radio.audio.no_iq".into())
    }
    fn open_audio(
        &mut self,
        receiver: &ReceiverId,
        cancel: &Cancel,
    ) -> Result<Box<dyn AudioSource>> {
        if cancel.is_cancelled() {
            return Err("pending:radio.audio.cancelled".into());
        }
        Ok(Box::new(
            self.channels
                .remove(receiver)
                .ok_or("pending:radio.audio.receiver_unavailable")?,
        ))
    }
}

impl AudioSource for CaptureChannel {
    fn rate_hz(&self) -> u32 {
        self.rate
    }
    fn read_audio(&mut self, cancel: &Cancel) -> Result<Option<AudioBlock>> {
        loop {
            if cancel.is_cancelled() {
                return Ok(None);
            }
            if self.failed.load(Ordering::Acquire) || self.channel_failed.load(Ordering::Acquire) {
                return Err("pending:radio.audio.input_failed".into());
            }
            match self.received.recv_timeout(Duration::from_millis(50)) {
                Ok(block) => return Ok(Some(block)),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("pending:radio.audio.input_failed".into());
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
        return Err("pending:radio.audio.invalid_channels".into());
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
    let channel_failures: Vec<_> = channels
        .iter()
        .map(|_| Arc::new(AtomicBool::new(false)))
        .collect();
    let worker_channel_failures = channel_failures.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("receiver-audio-input".into())
        .spawn(move || {
            match start_input(
                &device_id,
                channels,
                senders,
                worker_failed,
                worker_channel_failures,
            ) {
                Ok((rate, started_utc, stream)) => {
                    if ready_tx.send(Ok((rate, started_utc))).is_ok() {
                        let _ = stop_rx.recv();
                    }
                    drop(stream);
                }
                Err(error) => {
                    let _ = ready_tx.send(Err(error));
                }
            }
        })?;
    let (rate, started_utc) = ready_rx.recv_timeout(Duration::from_secs(5))??;
    let owner = Arc::new(CaptureOwner {
        stop: stop_tx,
        thread: Some(worker),
    });
    Ok(receivers
        .into_iter()
        .zip(channel_failures)
        .map(|(received, channel_failed)| CaptureChannel {
            rate,
            started_utc,
            received,
            failed: failed.clone(),
            channel_failed,
            _owner: owner.clone(),
        })
        .collect())
}

fn start_input(
    device_id: &str,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failed: Arc<AtomicBool>,
    channel_failures: Vec<Arc<AtomicBool>>,
) -> Result<(u32, time::OffsetDateTime, cpal::Stream)> {
    let device = input_device(device_id)?;
    let config = device.default_input_config()?;
    let count = usize::from(config.channels());
    if channels.iter().any(|&channel| channel >= count) {
        return Err("pending:radio.audio.invalid_channels".into());
    }
    let rate = config.sample_rate();
    let stream_config = config.config();
    let stream = match config.sample_format() {
        SampleFormat::F32 => build::<f32>(
            &device,
            &stream_config,
            channels,
            senders,
            failed,
            channel_failures,
        )?,
        SampleFormat::I16 => build::<i16>(
            &device,
            &stream_config,
            channels,
            senders,
            failed,
            channel_failures,
        )?,
        SampleFormat::U16 => build::<u16>(
            &device,
            &stream_config,
            channels,
            senders,
            failed,
            channel_failures,
        )?,
        _ => return Err("pending:radio.audio.unsupported_format".into()),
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
    channel_failures: Vec<Arc<AtomicBool>>,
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
            if dispatch(
                data,
                count,
                &channels,
                &senders,
                &channel_failures,
                &mut first,
            )
            .is_err()
            {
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
    channel_failures: &[Arc<AtomicBool>],
    first: &mut u64,
) -> Result<()>
where
    f32: FromSample<T>,
{
    if count == 0 || !data.len().is_multiple_of(count) {
        return Err("pending:radio.audio.input_failed".into());
    }
    if data.is_empty() {
        return Ok(());
    }
    for ((&channel, sender), failed) in channels.iter().zip(senders).zip(channel_failures) {
        if failed.load(Ordering::Acquire) {
            continue;
        }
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
                failed.store(true, Ordering::Release);
            }
        }
    }
    *first = first
        .checked_add((data.len() / count) as u64)
        .ok_or("pending:radio.audio.input_failed")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_channels_keep_one_timeline_and_isolate_overflow() {
        let (left, lrx) = mpsc::sync_channel(1);
        let (right, rrx) = mpsc::sync_channel(1);
        let (stop, _stop_rx) = mpsc::channel();
        let owner = Arc::new(CaptureOwner { stop, thread: None });
        let device_failed = Arc::new(AtomicBool::new(false));
        let mut first = 0;
        let senders = [left, right];
        let failed = [
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        ];
        let make_channel = |received, channel_failed| CaptureChannel {
            rate: 48_000,
            started_utc: time::OffsetDateTime::UNIX_EPOCH,
            received,
            failed: device_failed.clone(),
            channel_failed,
            _owner: owner.clone(),
        };
        let mut left = make_channel(lrx, failed[0].clone());
        let mut right = make_channel(rrx, failed[1].clone());
        let cancel = Cancel::new();
        dispatch(
            &[0.1f32, 0.8, 0.2, 0.9],
            2,
            &[0, 1],
            &senders,
            &failed,
            &mut first,
        )
        .unwrap();
        let l = left.read_audio(&cancel).unwrap().unwrap();
        let r = right.read_audio(&cancel).unwrap().unwrap();
        assert_eq!((l.first_index, l.samples), (0, vec![0.1, 0.2]));
        assert_eq!((r.first_index, r.samples), (0, vec![0.8, 0.9]));
        dispatch(&[0.3f32, 0.7], 2, &[0, 1], &senders, &failed, &mut first).unwrap();
        assert_eq!(left.read_audio(&cancel).unwrap().unwrap().first_index, 2);
        dispatch(&[0.4f32, 0.6], 2, &[0, 1], &senders, &failed, &mut first).unwrap();
        assert!(failed[1].load(Ordering::Acquire));
        assert!(!failed[0].load(Ordering::Acquire));
        assert!(right.read_audio(&cancel).is_err());
        let block = left.read_audio(&cancel).unwrap().unwrap();
        assert_eq!((block.first_index, block.samples), (3, vec![0.4]));
        dispatch(&[0.5f32, 0.9], 2, &[0, 1], &senders, &failed, &mut first).unwrap();
        let block = left.read_audio(&cancel).unwrap().unwrap();
        assert_eq!((block.first_index, block.samples), (4, vec![0.5]));
    }
}
