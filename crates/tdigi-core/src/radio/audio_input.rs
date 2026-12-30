//! Explicitly mapped audio capture channels sharing one device clock.
use crate::{
    Cancel, Cancelled, CaptureLoss, Result,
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
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const CHANNEL_ERROR: &str = "Invalid audio channel. Choose a channel on this input.";
const CAPTURE_ERROR: &str = "Audio capture failed. Check the input and permissions.";

pub(super) fn capture_error(error: crate::Error) -> crate::Error {
    if error.is::<Cancelled>() {
        error
    } else {
        CAPTURE_ERROR.into()
    }
}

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
    // Some backends open the input to discover its default format.
    let _pending =
        PendingInput::reserve(device_id.into(), &Cancel::new()).map_err(capture_error)?;
    let device = input_device(device_id, None)?;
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

fn input_device(device_id: &str, startup: Option<&Startup>) -> Result<cpal::Device> {
    let host = input_host()?;
    if let Some(startup) = startup {
        startup.check()?;
    }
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
        if let Some(startup) = startup {
            startup.check()?;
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
        receivers: Vec<(mpsc::Receiver<AudioBlock>, CaptureLoss)>,
        failure: Arc<OnceLock<&'static str>>,
    ) -> Vec<CaptureChannel> {
        let owner = Arc::new(self);
        receivers
            .into_iter()
            .map(|(received, loss)| CaptureChannel {
                loss,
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

pub(super) struct ChannelSender {
    blocks: mpsc::SyncSender<AudioBlock>,
    loss: CaptureLoss,
}

pub(super) fn channel(capacity: usize) -> (ChannelSender, mpsc::Receiver<AudioBlock>) {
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
    loss: CaptureLoss,
    rate: u32,
    started_utc: time::OffsetDateTime,
    received: mpsc::Receiver<AudioBlock>,
    failure: Arc<OnceLock<&'static str>>,
    _owner: Arc<CaptureOwner>,
}

impl CaptureChannel {
    #[cfg(test)]
    pub(crate) fn with_test_teardown(on_stop: impl FnOnce() + Send + 'static) -> Self {
        let (stop, stopped) = mpsc::channel::<mpsc::Sender<()>>();
        thread::spawn(move || {
            let closed = stopped.recv().unwrap();
            on_stop();
            let _ = closed.send(());
        });
        Self {
            rate: 48_000,
            started_utc: time::OffsetDateTime::UNIX_EPOCH,
            received: mpsc::channel().1,
            loss: CaptureLoss::default(),
            failure: Arc::default(),
            _owner: Arc::new(CaptureOwner { stop }),
        }
    }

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
            return Err(Cancelled.into());
        }
        Ok(Box::new(
            self.channels
                .remove(receiver)
                .ok_or("Receiver unavailable. Check the audio input.")?,
        ))
    }
}

impl AudioSource for CaptureChannel {
    fn discard_pending(&self) -> u64 {
        CaptureChannel::discard_pending(self)
    }
    fn capture_loss(&self) -> Option<CaptureLoss> {
        Some(self.loss.clone())
    }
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
    PendingInput::reserve(device_id, &Cancel::new())?.open(channels, None)
}

pub(super) struct PendingInput {
    device_id: String,
    opening: Opening,
    cancel: Cancel,
}

impl PendingInput {
    pub(super) fn reserve(device_id: String, cancel: &Cancel) -> Result<Self> {
        let opening = Startup::new(cancel, None).reserve_input(&device_id)?;
        Ok(Self {
            device_id,
            opening,
            cancel: cancel.clone(),
        })
    }

    pub(super) fn open(
        self,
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
            let (tx, rx) = channel(32);
            receivers.push((rx, tx.loss.clone()));
            senders.push(tx);
        }
        let failure = Arc::new(OnceLock::new());
        let worker_failure = failure.clone();
        let (rate, started_utc, owner) = self.start(
            move |device_id, startup| {
                build_input(
                    device_id,
                    channels,
                    senders,
                    worker_failure,
                    requested,
                    startup,
                )
            },
            |stream| Ok(stream.play()?),
        )?;
        Ok(owner.channels(rate, started_utc, receivers, failure))
    }

    fn start<S: 'static>(
        self,
        open: impl FnOnce(&str, &Startup) -> Result<(u32, S)> + Send + 'static,
        play: impl FnOnce(&S) -> Result<()> + Send + 'static,
    ) -> Result<(u32, time::OffsetDateTime, CaptureOwner)> {
        let Self {
            device_id,
            opening,
            cancel,
        } = self;
        let startup = Startup::new(&cancel, Some(Instant::now() + OPEN_TIMEOUT));
        let worker_startup = startup.clone();
        let start = move || -> Result<_> {
            worker_startup.check()?;
            let (rate, stream) = open(&device_id, &worker_startup)?;
            let started_utc = worker_startup.play(|| play(&stream))?;
            Ok((rate, started_utc, stream))
        };
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (accepted, handoff) = mpsc::channel();
        let (stop_tx, stop_rx) = mpsc::channel::<mpsc::Sender<()>>();
        thread::Builder::new()
            .name("receiver-audio-input".into())
            .spawn(move || {
                match start() {
                    Ok((rate, started_utc, stream)) => {
                        // If the caller cancelled during play, retain the reservation
                        // through stream destruction. A live stream owns its own handle.
                        if ready_tx.send(Ok((rate, started_utc))).is_ok() && handoff.recv().is_ok()
                        {
                            drop(opening);
                            if let Ok(closed) = stop_rx.recv() {
                                drop(stream);
                                let _ = closed.send(());
                            }
                        }
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        // Construct the owner only after startup succeeds. A native open
        // can outlive this wait and must discard its stream on the worker.
        let (rate, started_utc) = startup.wait(ready_rx)?;
        accepted.send(())?;
        let owner = CaptureOwner { stop: stop_tx };
        Ok((rate, started_utc, owner))
    }
}

// Stop can return before a driver call does. Do not let a retry compete
// with that call for the same device or consume its outstanding CI-V reply.
#[derive(Clone, Eq, PartialEq)]
enum Device {
    Input(String),
    Alsa {
        pcm: String,
        card: Option<String>,
        device: Option<u32>,
    },
    Serial(std::path::PathBuf),
}

impl Device {
    fn alsa(name: &str) -> Self {
        let (pcm, args) = name.split_once(':').unwrap_or((name, ""));
        if pcm == "default" {
            return Self::Input("default".into());
        }
        // CPAL exposes both paths to each physical input. Custom plugins can
        // put DEV before CARD, so only hw and plughw have a known order.
        let hardware = matches!(pcm, "hw" | "plughw");
        let (mut card, mut device) = (None, None);
        for (index, arg) in args.split(',').enumerate() {
            let arg = arg.trim();
            match arg.split_once('=') {
                Some(("CARD", value)) => card = Some(value.trim()),
                Some(("DEV", value)) => device = Some(value.trim()),
                None if hardware && index == 0 => card = Some(arg),
                None if hardware && index == 1 => device = Some(arg),
                _ => {}
            }
        }
        // Device discovery itself may block. Reserve ambiguous hints before
        // discovery, including omitted defaults and possible octal numbers.
        let card = card.filter(|s| !s.is_empty());
        let device = device.and_then(|s| s.parse::<u32>().ok().filter(|n| n.to_string() == s));
        Self::Alsa {
            pcm: if hardware { "hw" } else { pcm }.into(),
            card: card.map(str::to_owned),
            device,
        }
    }

    fn conflicts(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Alsa { pcm, card, device },
                Self::Alsa {
                    pcm: other_pcm,
                    card: other_card,
                    device: other_device,
                },
            ) => {
                pcm == other_pcm
                    && (card.is_none() || other_card.is_none() || card == other_card)
                    && (device.is_none() || other_device.is_none() || device == other_device)
            }
            _ => self == other,
        }
    }
}

static STARTING: Mutex<Vec<(Device, Arc<AtomicBool>)>> = Mutex::new(Vec::new());
static FINISHED: Condvar = Condvar::new();

// serialport adds the Win32 device prefix to bare COM names. Canonicalizing
// a busy COM port would itself try to open the exclusive handle.
#[cfg(any(windows, test))]
fn windows_port_key(path: &str) -> std::path::PathBuf {
    path.strip_prefix(r"\\.\")
        .or_else(|| path.strip_prefix(r"\\?\"))
        .unwrap_or(path)
        .to_ascii_uppercase()
        .into()
}

pub(super) struct Opening {
    device: Device,
    failed: Arc<AtomicBool>,
}

impl Opening {
    pub(super) fn fail_waiters(&self) {
        self.failed.store(true, Ordering::Release);
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        let mut active = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        active.retain(|(device, _)| device != &self.device);
        FINISHED.notify_all();
    }
}

#[derive(Clone)]
pub(super) struct Startup {
    cancel: Cancel,
    deadline: Option<Instant>,
}

impl Startup {
    const POLL: Duration = Duration::from_millis(50);

    fn reserve(&self, device: Device) -> Result<Opening> {
        let deadline = self
            .deadline
            .unwrap_or_else(|| Instant::now() + OPEN_TIMEOUT);
        let mut active = STARTING.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            self.check()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(mpsc::RecvTimeoutError::Timeout.into());
            }
            let Some((_, failed)) = active.iter().find(|(other, _)| device.conflicts(other)) else {
                let failed = Arc::new(AtomicBool::new(false));
                active.push((device.clone(), failed.clone()));
                return Ok(Opening { device, failed });
            };
            let failed = failed.clone();
            active = FINISHED
                .wait_timeout(active, remaining.min(Self::POLL))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            self.check()?;
            if failed.load(Ordering::Acquire) {
                return Err(mpsc::RecvTimeoutError::Disconnected.into());
            }
        }
    }

    fn reserve_input(&self, device_id: &str) -> Result<Opening> {
        self.reserve(match device_id.split_once(':') {
            Some((host, name)) if host.eq_ignore_ascii_case("alsa") => Device::alsa(name),
            Some((host, name)) => Device::Input(format!("{}:{name}", host.to_ascii_lowercase())),
            None => Device::Input(device_id.to_owned()),
        })
    }

    pub(super) fn reserve_serial(&self, path: &str) -> Result<Opening> {
        #[cfg(windows)]
        let path = windows_port_key(path);
        #[cfg(not(windows))]
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        self.reserve(Device::Serial(path))
    }

    pub(super) fn new(cancel: &Cancel, deadline: Option<Instant>) -> Self {
        Self {
            cancel: cancel.clone(),
            deadline,
        }
    }

    pub(super) fn check(&self) -> Result<()> {
        if self.cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(mpsc::RecvTimeoutError::Timeout.into());
        }
        Ok(())
    }

    pub(super) fn wait<T>(&self, ready: mpsc::Receiver<Result<T>>) -> Result<T> {
        loop {
            self.check()?;
            let wait = self.deadline.map_or(Self::POLL, |end| {
                Self::POLL.min(end.saturating_duration_since(Instant::now()))
            });
            match ready.recv_timeout(wait) {
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                result => {
                    self.check()?;
                    return result?;
                }
            }
        }
    }

    fn play(&self, play: impl FnOnce() -> Result<()>) -> Result<time::OffsetDateTime> {
        let started_utc = time::OffsetDateTime::now_utc();
        self.check()?;
        play()?;
        Ok(started_utc)
    }
}

fn build_input(
    device_id: &str,
    channels: Vec<usize>,
    senders: Vec<ChannelSender>,
    failure: Arc<OnceLock<&'static str>>,
    requested: Option<(u32, usize)>,
    startup: &Startup,
) -> Result<(u32, cpal::Stream)> {
    let device = input_device(device_id, Some(startup))?;
    startup.check()?;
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
    startup.check()?;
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
    Ok((rate, stream))
}

type InputBuilder = fn(
    &cpal::Device,
    &cpal::StreamConfig,
    Vec<usize>,
    Vec<ChannelSender>,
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

struct DeviceFailure {
    error: Arc<OnceLock<&'static str>>,
    channels: Vec<CaptureLoss>,
}

impl DeviceFailure {
    fn new(error: Arc<OnceLock<&'static str>>, senders: &[ChannelSender]) -> Self {
        Self {
            error,
            channels: senders.iter().map(|s| s.loss.clone()).collect(),
        }
    }

    fn report(&self, reason: &'static str) {
        for channel in &self.channels {
            channel.report();
        }
        let _ = self.error.set(reason);
    }
}

fn build<T: SizedSample + Copy + 'static>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<ChannelSender>,
    failure: Arc<OnceLock<&'static str>>,
) -> Result<cpal::Stream>
where
    f32: FromSample<T>,
    i32: FromSample<T>,
    u32: FromSample<T>,
{
    let driver_failure = DeviceFailure::new(failure.clone(), &senders);
    let mut input = capture_callback::<T>(*config, channels, senders, failure);
    Ok(device.build_input_stream(
        *config,
        move |data, info| input(data, info.timestamp()),
        move |_| driver_failure.report(CAPTURE_ERROR),
        None,
    )?)
}

fn capture_callback<T: SizedSample>(
    config: cpal::StreamConfig,
    channels: Vec<usize>,
    senders: Vec<ChannelSender>,
    failure: Arc<OnceLock<&'static str>>,
) -> impl FnMut(&[T], InputStreamTimestamp)
where
    f32: FromSample<T>,
    i32: FromSample<T>,
    u32: FromSample<T>,
{
    let count = usize::from(config.channels);
    let mut first = 0;
    let failure = DeviceFailure::new(failure, &senders);
    let mut previous: Option<(InputStreamTimestamp, Duration)> = None;
    move |data, timestamp| {
        if data.is_empty() || failure.error.get().is_some() {
            return;
        }
        if count == 0 || config.sample_rate == 0 {
            failure.report(CAPTURE_ERROR);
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
            failure.report(AUDIO_INTERRUPTED);
            return;
        }
        previous = (timestamp.capture != cpal::StreamInstant::ZERO
            && timestamp.callback != cpal::StreamInstant::ZERO)
            .then_some((timestamp, span));
        if dispatch(data, count, &channels, &senders, &mut first).is_err() {
            failure.report(CAPTURE_ERROR);
        }
    }
}

pub(super) fn dispatch<T: SizedSample>(
    data: &[T],
    count: usize,
    channels: &[usize],
    senders: &[ChannelSender],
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
    let arrived = Instant::now();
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
        sender.loss.check_at(arrived, Some(CAPTURE_TIMEOUT));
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

        let (sender, received) = channel(1);
        let loss = sender.loss.clone();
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
            .channels(48_000, started_utc, vec![(received, loss)], Arc::default())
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
        let (left, lrx) = channel(1);
        let (right, rrx) = channel(1);
        let (stop, stopping) = mpsc::channel();
        let started = time::OffsetDateTime::UNIX_EPOCH;
        let mut channels = CaptureOwner { stop }
            .channels(
                48_000,
                started,
                vec![(lrx, left.loss.clone()), (rrx, right.loss.clone())],
                Arc::default(),
            )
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
            let (left, lrx) = channel(1);
            let (right, rrx) = channel(1);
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
    fn audio_startup_cancelled_before_device_lookup() {
        let cancel = Cancel::new();
        cancel.cancel();
        let error = PendingInput::reserve("missing-device".into(), &cancel)
            .err()
            .unwrap();
        assert!(error.is::<Cancelled>(), "{error}");

        let mut bank = AudioBank {
            ids: Vec::new(),
            channels: HashMap::new(),
        };
        let error = bank
            .open_audio(&ReceiverId("main".into()), &cancel)
            .err()
            .unwrap();
        assert!(error.is::<Cancelled>(), "{error}");
    }

    #[test]
    fn audio_startup_stop_releases_caller_and_discards_late_stream_without_playing() {
        let cancel = Cancel::new();
        let session = cancel.child();
        let (opening, entered) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let (stream, played) = mpsc::channel();
        let (returned, result) = mpsc::channel();
        let caller = thread::spawn(move || {
            let ready = PendingInput::reserve("blocked-open".into(), &session)
                .unwrap()
                .start(
                    move |_, _| {
                        opening.send(())?;
                        blocked.recv_timeout(Duration::from_secs(10))?;
                        Ok((48_000, stream))
                    },
                    |stream| Ok(stream.send(())?),
                );
            returned.send(ready.map(|_| ())).unwrap();
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.cancel();
        let stopped = result.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        caller.join().unwrap();
        let error = stopped.unwrap().unwrap_err();
        assert!(error.is::<Cancelled>(), "{error}");
        // The only sender is the synthetic stream. A message means play ran,
        // disconnection means the worker released the unopened stream.
        assert_eq!(
            played.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn audio_startup_stop_releases_a_stream_that_finishes_playing_late() {
        struct Stream(mpsc::Sender<thread::ThreadId>);
        impl Drop for Stream {
            fn drop(&mut self) {
                self.0.send(thread::current().id()).unwrap();
            }
        }

        let cancel = Cancel::new();
        let session = cancel.child();
        let (playing, entered) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let (stream, dropped) = mpsc::channel();
        let (returned, result) = mpsc::channel();
        let caller = thread::spawn(move || {
            let ready = PendingInput::reserve("blocked-play".into(), &session)
                .unwrap()
                .start(
                    move |_, _| Ok((48_000, Stream(stream))),
                    move |_| {
                        playing.send(thread::current().id())?;
                        blocked.recv_timeout(Duration::from_secs(10))?;
                        Ok(())
                    },
                );
            returned.send(ready.map(|_| ())).unwrap();
        });
        let worker = entered.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.cancel();
        let stopped = result.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        caller.join().unwrap();
        assert!(stopped.unwrap().unwrap_err().is::<Cancelled>());
        assert_eq!(
            dropped.recv_timeout(Duration::from_secs(5)).unwrap(),
            worker
        );
    }

    #[test]
    fn audio_startup_retry_waits_for_the_old_stream_to_close() {
        struct Stream(Arc<AtomicBool>);
        impl Drop for Stream {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }

        let closed = Arc::new(AtomicBool::new(false));
        let old = Stream(closed.clone());
        let cancel = Cancel::new();
        let session = cancel.child();
        let (playing, entered) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let first = thread::spawn(move || {
            PendingInput::reserve("default".into(), &session)
                .unwrap()
                .start(
                    move |_, _| Ok((48_000, old)),
                    move |_| {
                        playing.send(())?;
                        blocked.recv_timeout(Duration::from_secs(10))?;
                        Ok(())
                    },
                )
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        cancel.cancel();
        assert!(first.join().unwrap().err().unwrap().is::<Cancelled>());

        let (opened, observed) = mpsc::channel();
        let retry = thread::spawn(move || {
            PendingInput::reserve("ALSA:default".into(), &Cancel::new())
                .unwrap()
                .start(
                    move |_, _| {
                        opened.send(closed.load(Ordering::Acquire))?;
                        Ok((48_000, ()))
                    },
                    |_| Ok(()),
                )
        });
        // An unrelated input is usable while the first device is still busy.
        let other = PendingInput::reserve("separate".into(), &Cancel::new())
            .unwrap()
            .start(|_, _| Ok((24_000, ())), |_| Ok(()))
            .unwrap();
        assert_eq!(other.0, 24_000);
        release.send(()).unwrap();
        assert!(observed.recv_timeout(Duration::from_secs(5)).unwrap());
        assert_eq!(retry.join().unwrap().unwrap().0, 48_000);
    }

    fn assert_input_busy(alias: &str) {
        let retry = Startup::new(
            &Cancel::new(),
            Some(Instant::now() + Duration::from_millis(10)),
        );
        let blocked = retry.reserve_input(alias).err().expect(alias);
        assert_eq!(
            blocked.downcast_ref::<mpsc::RecvTimeoutError>(),
            Some(&mpsc::RecvTimeoutError::Timeout)
        );
    }

    #[test]
    fn audio_startup_custom_pcm_can_take_device_before_card() {
        let startup = Startup::new(&Cancel::new(), None);
        let named = "alsa:radio:CARD=CODEC,DEV=1";
        let positional = "ALSA:radio:1,CODEC";
        for (first, retry) in [(named, positional), (positional, named)] {
            let held = startup.reserve_input(first).unwrap();
            let _other = startup.reserve_input("alsa:radio2:1,CODEC").unwrap();
            assert_input_busy(retry);
            drop(held);
            let _reopened = startup.reserve_input(retry).unwrap();
        }
    }

    #[test]
    fn audio_startup_hardware_aliases_share_only_the_matching_input() {
        let startup = Startup::new(&Cancel::new(), None);
        let direct = "alsa:hw:97,0";
        let converted = "alsa:plughw:CARD=97,DEV=0";
        for (first, retry) in [(direct, converted), (converted, direct)] {
            let held = startup.reserve_input(first).unwrap();
            let _device = startup.reserve_input("alsa:plughw:97,1").unwrap();
            let _card = startup.reserve_input("alsa:hw:197,0").unwrap();
            assert_input_busy(retry);
            assert_input_busy("alsa:hw:DEV=0,CARD=97");
            assert_input_busy("alsa:plughw:97");
            drop(held);
            let _opened = startup.reserve_input(retry).unwrap();
        }
    }

    #[test]
    fn audio_startup_custom_pcm_keeps_explicit_endpoints_independent() {
        let startup = Startup::new(&Cancel::new(), None);
        let _held = startup.reserve_input("alsa:dsnoop:CARD=RX,DEV=1").unwrap();
        let independent = Startup::new(
            &Cancel::new(),
            Some(Instant::now() + Duration::from_secs(1)),
        );
        let _device = independent
            .reserve_input("alsa:dsnoop:CARD=RX,DEV=2")
            .unwrap();
        let _card = independent
            .reserve_input("alsa:dsnoop:CARD=TX,DEV=1")
            .unwrap();
        assert_input_busy("alsa:dsnoop:DEV=1,CARD=RX");
        assert_input_busy("alsa:dsnoop:CARD=RX");
        assert_input_busy("alsa:dsnoop:1,RX");
    }

    #[test]
    fn audio_startup_ambiguous_alsa_numbers_wait_for_the_card() {
        let startup = Startup::new(&Cancel::new(), None);
        for hint in [
            "alsa:hw:CARD=RX_ALIAS",
            "alsa:hw:RX_ALIAS,010",
            "alsa:hw:CARD=RX_ALIAS,DEV=010",
        ] {
            let _held = startup.reserve_input(hint).unwrap();
            let _other = startup.reserve_input("alsa:hw:RX_ALIAS2,8").unwrap();
            for alias in [
                "alsa:hw:RX_ALIAS,0",
                "alsa:hw:RX_ALIAS,8",
                "alsa:plughw:CARD=RX_ALIAS,DEV=10",
            ] {
                assert_input_busy(alias);
            }
        }
    }

    #[test]
    fn audio_startup_alias_cannot_bypass_a_blocked_alsa_input() {
        let startup = Startup::new(&Cancel::new(), None);
        let held = PendingInput::reserve("alsa:hw:CARD=USB,DEV=0".into(), &Cancel::new()).unwrap();
        let _channel = startup.reserve_input("alsa:hw:USB,1").unwrap();
        let _card = startup.reserve_input("alsa:hw:OTHER,0").unwrap();
        let _host = startup.reserve_input("other:hw:USB,0").unwrap();

        for alias in [
            "alsa:hw:USB,0",
            "ALSA:hw:USB",
            "alsa:hw:USB, 000",
            "alsa:hw:CARD=USB",
        ] {
            assert_input_busy(alias);
        }
        drop(held);
        let _reopened = startup.reserve_input("ALSA:hw:USB,0").unwrap();
    }

    #[test]
    fn audio_startup_serial_reservations_cover_windows_port_aliases() {
        let port = |path| Device::Serial(windows_port_key(path));
        let startup = Startup::new(&Cancel::new(), None);
        let held = startup.reserve(port("COM12")).unwrap();
        let _other = startup.reserve(port("COM13")).unwrap();
        let retry = Startup::new(
            &Cancel::new(),
            Some(Instant::now() + Duration::from_millis(10)),
        );
        let blocked = retry.reserve(port(r"\\.\com12")).err().unwrap();
        assert!(matches!(
            blocked.downcast_ref(),
            Some(mpsc::RecvTimeoutError::Timeout)
        ));
        drop(held);
        let _reopened = startup.reserve(port(r"\\.\com12")).unwrap();
    }

    #[test]
    fn audio_startup_stop_wins_over_readiness_and_driver_errors() {
        for result in [Ok(()), Err(CAPTURE_ERROR.into())] {
            let cancel = Cancel::new();
            let stop = cancel.clone();
            let error = PendingInput::reserve("driver-error".into(), &cancel)
                .unwrap()
                .start(
                    |_, _| Ok((48_000, ())),
                    move |_| {
                        stop.cancel();
                        result
                    },
                )
                .map_err(capture_error)
                .err()
                .unwrap();
            assert!(error.is::<Cancelled>(), "{error}");
        }
        assert_eq!(
            capture_error(CHANNEL_ERROR.into()).to_string(),
            CAPTURE_ERROR
        );
    }

    #[test]
    fn audio_startup_expired_deadline_rejects_play_and_late_readiness() {
        let startup = Startup::new(&Cancel::new(), Some(Instant::now()));
        let (tx, rx) = mpsc::channel();
        tx.send(Ok(())).unwrap();
        let late = startup.play(|| panic!("played after deadline"));
        for error in [late.unwrap_err(), startup.wait(rx).unwrap_err()] {
            assert_eq!(
                error.downcast_ref::<mpsc::RecvTimeoutError>(),
                Some(&mpsc::RecvTimeoutError::Timeout)
            );
        }
    }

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
    fn capture_gap_excludes_buffer_duration_and_unknown_startup_time() {
        let (tx, rx) = channel(4);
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
        let (tx, rx) = channel(1);
        let job = Cancel::new().child_with_capture_losses(vec![tx.loss.clone()]);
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
        assert!(!job.is_cancelled());
        let error = receive_audio(&cancel, &failure, |timeout| {
            let mut capture = callback.take().unwrap();
            capture(&[0.25_f32; 12], stamp(1101));
            drop(capture);
            rx.recv_timeout(timeout)
        })
        .err()
        .unwrap();
        assert!(job.is_cancelled());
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
        let (left, lrx) = channel(8);
        let (right, rrx) = channel(8);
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
        let (i, irx) = channel(2);
        let (q, qrx) = channel(2);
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

    #[test]
    fn capture_deadline_starts_with_samples_even_if_they_are_silent() {
        let (sender, blocks) = channel(1);
        let job = Cancel::new().child_with_capture_losses(vec![sender.loss.clone()]);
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
                    .child_with_capture_losses(vec![sender.loss.clone()])
                    .child()
            });
            let stereo = capture.child_with_capture_losses(
                senders
                    .iter()
                    .rev()
                    .map(|sender| sender.loss.clone())
                    .collect(),
            );
            assert!(jobs.iter().all(|job| !job.is_cancelled()));
            assert!(!stereo.is_cancelled());
            dispatch(&[-0.25, bad], 2, &[1, 0], &senders, &mut first).unwrap();
            assert!(stereo.is_cancelled());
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
                    self.failure.report(CAPTURE_ERROR);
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
        let failure = Arc::new(OnceLock::new());
        let input = Input {
            channel: CaptureChannel {
                rate: 12_000,
                started_utc: start,
                received,
                failure: Arc::clone(&failure),
                loss: tx.loss.clone(),
                _owner: Arc::new(CaptureOwner { stop }),
            },
            failure: DeviceFailure {
                error: failure,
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
