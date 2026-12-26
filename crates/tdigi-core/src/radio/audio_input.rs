//! Explicitly mapped audio capture channels sharing one device clock.
use crate::{
    Cancel, Cancelled, Result,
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
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const OPEN_TIMEOUT: Duration = Duration::from_secs(5);
const CHANNEL_ERROR: &str = "Invalid audio channel. Choose a channel on this input.";
const CAPTURE_ERROR: &str = "Audio capture failed. Check the input and permissions.";

pub(super) fn capture_error(error: crate::Error) -> crate::Error {
    if error.is::<Cancelled>() {
        error
    } else {
        CAPTURE_ERROR.into()
    }
}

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
    // Some backends open the input to discover its default format.
    let _pending =
        PendingInput::reserve(device_id.into(), &Cancel::new()).map_err(capture_error)?;
    let device = input_device(device_id, None)?;
    let config = device.default_input_config()?;
    Ok((config.sample_rate(), usize::from(config.channels())))
}

fn input_device(device_id: &str, startup: Option<&Startup>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(startup) = startup {
        startup.check()?;
    }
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
    PendingInput::reserve(device_id, &Cancel::new())?.open(channels)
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

    pub(super) fn open(self, channels: Vec<usize>) -> Result<Vec<CaptureChannel>> {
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
        let (rate, started_utc, owner) = self.start(
            move |device_id, startup| {
                build_input(device_id, channels, senders, worker_failed, startup)
            },
            |stream| Ok(stream.play()?),
        )?;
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

    fn start<S: 'static>(
        self,
        open: impl FnOnce(&str, &Startup) -> Result<(u32, S)> + Send + 'static,
        play: impl FnOnce(&S) -> Result<()> + Send + 'static,
    ) -> Result<(u32, time::OffsetDateTime, Arc<CaptureOwner>)> {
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
        let (stop_tx, stop_rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("receiver-audio-input".into())
            .spawn(move || {
                match start() {
                    Ok((rate, started_utc, stream)) => {
                        // If the caller cancelled during play, retain the reservation
                        // through stream destruction. A live stream owns its own handle.
                        if ready_tx.send(Ok((rate, started_utc))).is_ok() && handoff.recv().is_ok()
                        {
                            drop(opening);
                            let _ = stop_rx.recv();
                        }
                        drop(stream);
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        // Construct the joining owner only after startup succeeds. A native open
        // can outlive this wait and must discard its stream on the worker.
        let (rate, started_utc) = startup.wait(ready_rx)?;
        accepted.send(())?;
        let owner = Arc::new(CaptureOwner {
            stop: stop_tx,
            thread: Some(worker),
        });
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
    senders: Vec<mpsc::SyncSender<AudioBlock>>,
    failed: Arc<AtomicBool>,
    startup: &Startup,
) -> Result<(u32, cpal::Stream)> {
    let device = input_device(device_id, Some(startup))?;
    startup.check()?;
    let config = device.default_input_config()?;
    startup.check()?;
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
    Ok((rate, stream))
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
