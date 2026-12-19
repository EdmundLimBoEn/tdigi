//! Explicitly mapped audio capture channels sharing one device clock.
use crate::{
    Cancel, Result,
    radio::{
        audio::AUDIO_INTERRUPTED,
        interfaces::{AudioBlock, AudioSource, ReceiverBank, ReceiverDescriptor, ReceiverId},
    },
    source::IqSource,
};
use cpal::{
    FromSample, InputStreamTimestamp, Sample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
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
    input_builder(config.sample_format())?;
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
    stop: mpsc::Sender<mpsc::Sender<()>>,
}

impl CaptureOwner {
    fn channels(
        self,
        rate: u32,
        started_utc: time::OffsetDateTime,
        receivers: Vec<mpsc::Receiver<AudioBlock>>,
        failure: Arc<OnceLock<&'static str>>,
    ) -> Vec<CaptureChannel> {
        let owner = Arc::new(self);
        receivers
            .into_iter()
            .map(|received| CaptureChannel {
                rate,
                started_utc,
                received,
                failure: failure.clone(),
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
    failure: Arc<OnceLock<&'static str>>,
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
        receive_audio(cancel, &self.failure, |timeout| {
            self.received.recv_timeout(timeout)
        })
    }
}

fn receive_audio(
    cancel: &Cancel,
    failure: &OnceLock<&'static str>,
    mut wait: impl FnMut(Duration) -> std::result::Result<AudioBlock, mpsc::RecvTimeoutError>,
) -> Result<Option<AudioBlock>> {
    let deadline = Instant::now() + CAPTURE_TIMEOUT;
    loop {
        if cancel.is_cancelled() {
            return Ok(None);
        }
        if let Some(&error) = failure.get() {
            return Err(error.into());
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
        let result = wait(remaining.min(Duration::from_millis(50)));
        if cancel.is_cancelled() {
            return Ok(None);
        }
        match result {
            Ok(block) => return Ok(Some(block)),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // The callback may have reported a gap just before dropping its sender.
                return Err(failure.get().copied().unwrap_or(CAPTURE_ERROR).into());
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
    let failure = Arc::new(OnceLock::new());
    let worker_failure = failure.clone();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let (stop_tx, stop_rx) = mpsc::channel::<mpsc::Sender<()>>();
    thread::Builder::new()
        .name("receiver-audio-input".into())
        .spawn(move || {
            match start_input(&device_id, channels, senders, worker_failure, requested) {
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
            }
        })?;
    let (rate, started_utc) = ready_rx.recv_timeout(CAPTURE_TIMEOUT)??;
    Ok(CaptureOwner { stop: stop_tx }.channels(rate, started_utc, receivers, failure))
}

fn start_input(
    device_id: &str,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failure: Arc<OnceLock<&'static str>>,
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
    let build = input_builder(config.sample_format())?;
    let stream = build(&device, &stream_config, channels, senders, failure)?;
    let started_utc = time::OffsetDateTime::now_utc();
    stream.play()?;
    Ok((rate, started_utc, stream))
}

type InputBuilder = fn(
    &cpal::Device,
    &cpal::StreamConfig,
    Vec<usize>,
    Vec<mpsc::SyncSender<AudioBlock>>,
    Arc<OnceLock<&'static str>>,
) -> Result<cpal::Stream>;

fn input_builder(format: SampleFormat) -> Result<InputBuilder> {
    Ok(match format {
        SampleFormat::F32 => build::<f32>,
        SampleFormat::F64 => build::<f64>,
        SampleFormat::I8 => build::<i8>,
        SampleFormat::I16 => build::<i16>,
        SampleFormat::I24 => build::<cpal::I24>,
        SampleFormat::I32 => build::<i32>,
        SampleFormat::I64 => build::<i64>,
        SampleFormat::U8 => build::<u8>,
        SampleFormat::U16 => build::<u16>,
        SampleFormat::U24 => build::<cpal::U24>,
        SampleFormat::U32 => build::<u32>,
        SampleFormat::U64 => build::<u64>,
        _ => return Err("Unsupported audio format. Choose another input.".into()),
    })
}

fn build<T: SizedSample + Copy + 'static>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failure: Arc<OnceLock<&'static str>>,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
    i32: FromSample<T>,
    u32: FromSample<T>,
{
    let mut input = capture_callback::<T>(*config, channels, senders, failure.clone());
    Ok(device.build_input_stream(
        *config,
        move |data, info| input(data, info.timestamp()),
        move |_| {
            let _ = failure.set(CAPTURE_ERROR);
        },
        None,
    )?)
}

fn capture_callback<T: SizedSample>(
    config: cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failure: Arc<OnceLock<&'static str>>,
) -> impl FnMut(&[T], InputStreamTimestamp)
where
    f32: FromSample<T>,
    i32: FromSample<T>,
    u32: FromSample<T>,
{
    let count = usize::from(config.channels);
    let mut first = 0;
    let mut previous: Option<(InputStreamTimestamp, Duration)> = None;
    move |data, timestamp| {
        if data.is_empty() || failure.get().is_some() {
            return;
        }
        if count == 0 || config.sample_rate == 0 {
            let _ = failure.set(CAPTURE_ERROR);
            return;
        }
        let span =
            Duration::from_secs_f64((data.len() / count) as f64 / f64::from(config.sample_rate));
        // Delayed delivery can still carry contiguous audio. Stop only when
        // both the capture and callback clocks show a missing second, enough
        // to invalidate UTC slot timing. The capture stamp marks the first frame.
        if let Some((last, last_span)) = previous
            && timestamp
                .capture
                .saturating_duration_since(last.capture)
                .saturating_sub(last_span)
                >= Duration::from_secs(1)
            && timestamp
                .callback
                .saturating_duration_since(last.callback)
                .saturating_sub(span)
                >= Duration::from_secs(1)
        {
            let _ = failure.set(AUDIO_INTERRUPTED);
            return;
        }
        previous = (timestamp.capture != cpal::StreamInstant::ZERO
            && timestamp.callback != cpal::StreamInstant::ZERO)
            .then_some((timestamp, span));
        if dispatch(data, count, &channels, &senders, &mut first).is_err() {
            let _ = failure.set(CAPTURE_ERROR);
        }
    }
}

pub(crate) fn dispatch<T: SizedSample>(
    data: &[T],
    count: usize,
    channels: &[usize],
    senders: &[mpsc::SyncSender<AudioBlock>],
    first: &mut u64,
) -> Result<()>
where
    f32: FromSample<T>,
    i32: FromSample<T>,
    u32: FromSample<T>,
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
            .map(|frame| match T::FORMAT {
                // CPAL's 24-bit PCM occupies the low three bytes. Widening
                // first shifts out any padding left by the input driver.
                SampleFormat::I24 => i32::from_sample(frame[channel]).to_sample::<f32>(),
                SampleFormat::U24 => u32::from_sample(frame[channel]).to_sample::<f32>(),
                _ => f32::from_sample(frame[channel]),
            })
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
    fn pcm_channels_keep_their_levels_and_ignore_24_bit_padding() {
        fn check<T: SizedSample>(data: [T; 4])
        where
            f32: FromSample<T>,
            i32: FromSample<T>,
            u32: FromSample<T>,
        {
            let (left, lrx) = mpsc::sync_channel(1);
            let (right, rrx) = mpsc::sync_channel(1);
            let mut first = 19;
            dispatch(&data, 2, &[1, 0], &[right, left], &mut first).unwrap();
            let l = lrx.try_recv().unwrap();
            let r = rrx.try_recv().unwrap();
            assert_eq!((l.first_index, l.samples), (19, vec![-1., -0.5]));
            assert_eq!((r.first_index, r.samples), (19, vec![0.25, 0.]));
            assert_eq!(first, 21);
        }

        check([-128i8, 32, -64, 0]);
        check([0u8, 160, 64, 128]);
        check([i32::MIN, 1 << 29, -(1 << 30), 0]);
        check([0u32, 5 << 29, 1 << 30, 1 << 31]);
        check([i64::MIN, 1 << 61, -(1 << 62), 0]);
        check([0u64, 5 << 61, 1 << 62, 1 << 63]);
        check([-1f64, 0.25, -0.5, 0.]);
        // Reproduce the raw four-byte words passed through by ALSA.
        // Checked constructors would reject the noncanonical padding.
        for pad in 0..=255 {
            let words = [0x80_0000, 0x20_0000, 0xc0_0000, 0].map(|v| (pad << 24) | v);
            check(words.map(cpal::I24::new_unchecked));
            check(words.map(|w| cpal::U24::new_unchecked(w ^ 0x80_0000)));
        }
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

    #[test]
    fn capture_gap_excludes_buffer_duration_and_unknown_startup_time() {
        let (tx, rx) = mpsc::sync_channel(4);
        let failure = Arc::new(OnceLock::new());
        let mut capture = capture_callback(
            cpal::StreamConfig {
                channels: 1,
                sample_rate: 12_000,
                buffer_size: cpal::BufferSize::Default,
            },
            vec![0],
            vec![tx],
            failure.clone(),
        );
        let mut deliver = |start, frames| {
            capture(
                &vec![0_i16; frames],
                InputStreamTimestamp {
                    capture: cpal::StreamInstant::from_millis(start),
                    callback: cpal::StreamInstant::from_millis(start + frames as u64 / 12),
                },
            );
        };
        deliver(0, 12);
        deliver(10_000, 14_400);
        deliver(11_200, 12);
        deliver(12_200, 14_400); // 999 ms late
        assert!(failure.get().is_none());
        assert_eq!(
            rx.try_iter().map(|b| b.first_index).collect::<Vec<_>>(),
            [0, 12, 14_412, 14_424]
        );
        deliver(14_400, 12); // 1,000 ms late
        assert_eq!(failure.get(), Some(&AUDIO_INTERRUPTED));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn capture_gap_survives_callback_exit_while_the_reader_waits() {
        let failure = Arc::new(OnceLock::new());
        let (tx, rx) = mpsc::sync_channel(1);
        let mut capture = capture_callback(
            cpal::StreamConfig {
                channels: 1,
                sample_rate: 12_000,
                buffer_size: cpal::BufferSize::Default,
            },
            vec![0],
            vec![tx],
            failure.clone(),
        );
        let stamp = |ms| InputStreamTimestamp {
            capture: cpal::StreamInstant::from_millis(ms),
            callback: cpal::StreamInstant::from_millis(ms + 1),
        };
        capture(&[0.5_f32; 12], stamp(100));
        let cancel = Cancel::new();
        let block = receive_audio(&cancel, &failure, |t| rx.recv_timeout(t))
            .unwrap()
            .unwrap();
        assert_eq!(block.first_index, 0);
        assert_eq!(block.samples, [0.5; 12]);

        let mut callback = Some(capture);
        let error = receive_audio(&cancel, &failure, |timeout| {
            let mut capture = callback.take().unwrap();
            capture(&[0.25_f32; 12], stamp(1101));
            drop(capture);
            rx.recv_timeout(timeout)
        })
        .err()
        .unwrap();
        assert_eq!(error.to_string(), AUDIO_INTERRUPTED);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn capture_stop_during_wait_wins_over_data_or_disconnect() {
        for queued in [false, true] {
            let (tx, rx) = mpsc::sync_channel(1);
            let mut sender = Some(tx);
            let cancel = Cancel::new();
            let result = receive_audio(&cancel, &OnceLock::new(), |timeout| {
                let tx = sender.take().unwrap();
                cancel.cancel();
                if queued {
                    tx.send(AudioBlock {
                        first_index: 0,
                        samples: vec![0.5],
                    })
                    .unwrap();
                } else {
                    drop(tx);
                }
                rx.recv_timeout(timeout)
            });
            assert!(matches!(result, Ok(None)));
        }
        let (tx, rx) = mpsc::sync_channel(1);
        drop(tx);
        let error = receive_audio(&Cancel::new(), &OnceLock::new(), |t| rx.recv_timeout(t))
            .err()
            .unwrap();
        assert_eq!(error.to_string(), CAPTURE_ERROR);
    }

    #[test]
    fn resumed_capture_cannot_join_audio_across_a_clock_gap() {
        let (left, lrx) = mpsc::sync_channel(8);
        let (right, rrx) = mpsc::sync_channel(8);
        let failure = Arc::new(OnceLock::new());
        let mut capture = capture_callback(
            cpal::StreamConfig {
                channels: 2,
                sample_rate: 48_000,
                buffer_size: cpal::BufferSize::Default,
            },
            vec![0, 1],
            vec![left, right],
            failure.clone(),
        );
        let stamp = |start, delivered| InputStreamTimestamp {
            capture: cpal::StreamInstant::from_millis(start),
            callback: cpal::StreamInstant::from_millis(delivered),
        };
        let period = [0.5_f32, -0.5].repeat(480);
        capture(&period, stamp(100, 110));
        // Delivery alone is delayed. The ADC samples remain contiguous.
        capture(&period, stamp(110, 2120));
        capture(&[], stamp(3900, 3910));
        capture(&period, stamp(120, 2130));
        for (rx, sample) in [(&lrx, 0.5), (&rrx, -0.5)] {
            for first in [0, 480, 960] {
                let block = rx.try_recv().unwrap();
                assert_eq!(block.first_index, first);
                assert_eq!(block.samples, vec![sample; 480]);
            }
        }
        assert!(failure.get().is_none());
        // Two seconds are now missing from both clocks.
        capture(&period, stamp(2130, 4140));
        capture(&period, stamp(2140, 4150));
        assert!(lrx.try_recv().is_err() && rrx.try_recv().is_err());
        assert_eq!(failure.get(), Some(&AUDIO_INTERRUPTED));
    }

    #[test]
    fn swapped_pcm24_iq_uses_the_device_frame_width_for_gap_detection() {
        let (i, irx) = mpsc::sync_channel(2);
        let (q, qrx) = mpsc::sync_channel(2);
        let failure = Arc::new(OnceLock::new());
        let mut capture = capture_callback(
            cpal::StreamConfig {
                channels: 4,
                sample_rate: 96_000,
                buffer_size: cpal::BufferSize::Fixed(960),
            },
            vec![1, 0],
            vec![i, q],
            failure.clone(),
        );
        let frames = [0.25_f32, -0.5, 0.125, -0.25]
            .map(cpal::I24::from_sample)
            .repeat(960);
        let stamp = |start, callback| InputStreamTimestamp {
            capture: cpal::StreamInstant::from_millis(start),
            callback: cpal::StreamInstant::from_millis(callback),
        };
        capture(&frames, stamp(1, 0));
        capture(&frames, stamp(3000, 3010));
        for (rx, level) in [(&irx, -0.5), (&qrx, 0.25)] {
            for first in [0, 960] {
                let block = rx.try_recv().unwrap();
                assert_eq!(block.first_index, first);
                assert_eq!(block.samples, vec![level; 960]);
            }
        }
        capture(&frames, stamp(4010, 4020));
        assert_eq!(failure.get(), Some(&AUDIO_INTERRUPTED));
        assert!(irx.try_recv().is_err() && qrx.try_recv().is_err());
    }
}
