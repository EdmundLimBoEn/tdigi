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

const CHANNEL_ERROR: &str = "Invalid audio channel. Choose a channel on this input.";
const CAPTURE_ERROR: &str = "Audio capture failed. Check the input and permissions.";

fn input_host() -> Result<cpal::Host> {
    // CPAL's default_host() panics on a broken ALSA configuration.
    match cpal::ALL_HOSTS {
        [id] => Ok(cpal::host_from_id(*id)?),
        _ => Ok(cpal::default_host()),
    }
}

pub fn devices() -> Vec<(String, String)> {
    try_devices().unwrap_or_default()
}

/// Distinguish a failed host scan from a successful scan with no inputs.
pub fn try_devices() -> Result<Vec<(String, String)>> {
    Ok(input_host()?
        .input_devices()?
        .filter_map(|device| {
            Some((
                device.id().ok()?.to_string(),
                device.description().ok()?.name().to_owned(),
            ))
        })
        .collect())
}

pub fn input_info(device_id: &str) -> Result<(u32, usize)> {
    let device = input_device(device_id)?;
    let config = device.default_input_config()?;
    Ok((config.sample_rate(), usize::from(config.channels())))
}

fn alsa_alias(id: &cpal::DeviceId) -> Option<cpal::DeviceId> {
    let (pcm, args) = id.id().split_once(':')?;
    let (card, device) = args.split_once(',')?;
    // Other plugins may take DEV first. ALSA can default to a nonzero device
    // and read padded numbers as octal, so require an explicit decimal DEV.
    if id.host().name() != "ALSA"
        || !matches!(pcm, "hw" | "plughw")
        || card.is_empty()
        || card != card.trim()
        || card.contains('=')
        || device.parse::<u32>().ok()?.to_string() != device
    {
        return None;
    }
    Some(cpal::DeviceId::new(
        id.host(),
        format!("{pcm}:CARD={card},DEV={device}"),
    ))
}

fn input_device(device_id: &str) -> Result<cpal::Device> {
    let host = input_host()?;
    let device = if device_id == "default" {
        host.default_input_device()
    } else {
        let mut id = device_id.parse::<cpal::DeviceId>()?;
        // CPAL's device_by_id can rewrite even a listed ALSA ID. An exact
        // output-only hint must block aliasing, but a later input hint may share its ID.
        let devices: Vec<_> = host
            .devices()?
            .filter_map(|device| Some((device.id().ok()?, device)))
            .collect();
        if !devices.iter().any(|(key, _)| *key == id)
            && let Some(alias) = alsa_alias(&id)
        {
            id = alias;
        }
        devices
            .into_iter()
            .find_map(|(key, device)| (key == id && device.supports_input()).then_some(device))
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

pub struct CaptureChannel {
    rate: u32,
    started_utc: time::OffsetDateTime,
    received: mpsc::Receiver<AudioBlock>,
    failed: Arc<AtomicBool>,
    _owner: Arc<CaptureOwner>,
}

impl CaptureChannel {
    pub(crate) fn discard_pending(&self) -> u64 {
        self.received
            .try_iter()
            .take(32)
            .map(|b| b.samples.len() as u64)
            .sum()
    }

    pub(crate) fn discard_samples(&self, mut count: u64) -> Result<()> {
        while count > 0 {
            let block = self.received.recv_timeout(Duration::from_millis(100))?;
            count = count
                .checked_sub(block.samples.len() as u64)
                .ok_or(CAPTURE_ERROR)?;
        }
        Ok(())
    }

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
    open_at_rate(device_id, channels, None)
}

pub(crate) fn open_at_rate(
    device_id: String,
    channels: Vec<usize>,
    requested: Option<(u32, usize)>,
) -> Result<Vec<CaptureChannel>> {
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
    let (stop_tx, stop_rx) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("receiver-audio-input".into())
        .spawn(move || {
            match start_input(&device_id, channels, senders, worker_failed, requested) {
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
        .map(|received| CaptureChannel {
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
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failed: Arc<AtomicBool>,
    requested: Option<(u32, usize)>,
) -> Result<(u32, time::OffsetDateTime, cpal::Stream)> {
    let device = input_device(device_id)?;
    let config = if let Some((rate, needed)) = requested {
        device
            .supported_input_configs()?
            .filter(|range| usize::from(range.channels()) >= needed)
            .filter_map(|range| range.try_with_sample_rate(rate))
            .max_by_key(|config| {
                let format = config.sample_format();
                (
                    usize::from(config.channels()) == needed,
                    format.bits_per_sample().min(32),
                    format.is_float(),
                )
            })
            .ok_or_else(|| {
                format!(
                    "Input needs {needed} channel(s) at {rate} Hz. Choose another rate or device."
                )
            })?
    } else {
        device.default_input_config()?
    };
    let count = usize::from(config.channels());
    if channels.iter().any(|&channel| channel >= count) {
        return Err(CHANNEL_ERROR.into());
    }
    let rate = config.sample_rate();
    let mut stream_config = config.config();
    if requested.is_some()
        && let cpal::SupportedBufferSize::Range { min, max } = *config.buffer_size()
    {
        stream_config.buffer_size = cpal::BufferSize::Fixed((rate / 100).clamp(min, max));
    }
    macro_rules! build {
        ($ty:ty) => {
            build::<$ty>(&device, &stream_config, channels, senders, failed)?
        };
    }
    let stream = match config.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        SampleFormat::I8 => build!(i8),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I24 => build!(cpal::I24),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U8 => build!(u8),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U24 => build!(cpal::U24),
        SampleFormat::U32 => build!(u32),
        SampleFormat::U64 => build!(u64),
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

pub(crate) fn dispatch<T: Copy>(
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
