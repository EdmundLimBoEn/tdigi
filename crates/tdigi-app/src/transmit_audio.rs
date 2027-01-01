//! Single-use USB audio output for prepared transmit waveforms.
use cpal::{
    BufferSize, Device, FromSample, I24, SampleFormat, SizedSample, Stream, SupportedBufferSize,
    SupportedStreamConfig, U24,
    traits::{DeviceTrait, StreamTrait},
};
use std::{
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{
    Cancel, Result,
    listen::output,
    radio::interfaces::{TxAudioSink, TxAudioStop},
    transmit::{controller::Controller, playback::Playback, resample, text},
};

struct Shared {
    playback: Playback,
    stopped: AtomicBool,
    drained: AtomicBool,
    cancel: Cancel,
    drain_nanos: AtomicU64,
    stop: mpsc::Sender<()>,
    closed: Mutex<bool>,
    closed_signal: Condvar,
}

impl Shared {
    fn new(samples: Vec<f32>, stop: mpsc::Sender<()>, cancel: Cancel) -> Result<Self> {
        Ok(Self {
            playback: Playback::new(samples)?,
            stopped: AtomicBool::new(false),
            drained: AtomicBool::new(false),
            cancel,
            drain_nanos: AtomicU64::new(0),
            stop,
            closed: Mutex::new(false),
            closed_signal: Condvar::new(),
        })
    }

    fn fail(&self) {
        self.playback.stop();
        self.cancel.cancel();
    }

    fn mark_closed(&self) {
        *self
            .closed
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = true;
        self.closed_signal.notify_all();
    }
}

impl TxAudioStop for Shared {
    fn mute(&self) {
        self.stopped.store(true, Ordering::Release);
        self.playback.stop();
    }

    fn stop(&self, deadline: Instant) -> Result<()> {
        self.mute();
        let _ = self.stop.send(());
        let mut closed = self
            .closed
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        while !*closed {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .ok_or("audio stop timed out")?;
            let (next, timeout) = self
                .closed_signal
                .wait_timeout(closed, remaining)
                .unwrap_or_else(|error| error.into_inner());
            closed = next;
            if timeout.timed_out() && !*closed {
                return Err("audio stop timed out".into());
            }
        }
        if !self.playback.stopped_before_output() && !self.drained.load(Ordering::Acquire) {
            return Err("audio device buffer state is unknown".into());
        }
        Ok(())
    }
}

pub struct CpalTxSink {
    original: Vec<f32>,
    shared: Arc<Shared>,
}

impl CpalTxSink {
    /// Open and pre-render audio before the radio is keyed.
    pub fn open(device_id: String, samples: Vec<f32>, cancel: Cancel) -> Result<Self> {
        let original = samples.clone();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (stop_tx, stop_rx) = mpsc::channel();
        thread::Builder::new()
            .name("tx-audio".into())
            .spawn(move || {
                let result = open_stream(&device_id, &samples, stop_tx, cancel);
                match result {
                    Ok((shared, stream)) => {
                        if ready_tx.send(Ok(shared.clone())).is_ok() {
                            let _ = stop_rx.recv();
                        }
                        drop(stream);
                        shared.mark_closed();
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })?;
        let shared = ready_rx.recv_timeout(Duration::from_secs(3))??;
        Ok(Self { original, shared })
    }

    pub(crate) fn transmit(
        &mut self,
        controller: &Controller,
        samples: &[f32],
        start_at: Instant,
    ) -> Result<()> {
        controller.transmit(self, samples, start_at)?;
        // A callback can fail during stream teardown even when release was confirmed.
        if self.shared.cancel.is_cancelled() {
            return Err(text::FAILED.into());
        }
        Ok(())
    }
}

impl TxAudioSink for CpalTxSink {
    fn rate_hz(&self) -> u32 {
        12_000
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.shared.clone()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        if cancel.is_cancelled()
            || Instant::now() >= deadline
            || self.shared.stopped.load(Ordering::Acquire)
            || self.shared.cancel.is_cancelled()
            || samples != self.original
        {
            return Err("transmit audio is unavailable".into());
        }
        self.shared.playback.start()?;
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        while !self.shared.playback.submitted()
            || self.shared.drain_nanos.load(Ordering::Acquire) == 0
        {
            check(&self.shared, cancel, deadline)?;
            thread::sleep(Duration::from_millis(2));
        }
        let wait = Duration::from_nanos(self.shared.drain_nanos.load(Ordering::Acquire) - 1);
        let end = Instant::now()
            .checked_add(wait)
            .ok_or("audio timing overflow")?;
        while Instant::now() < end {
            check(&self.shared, cancel, deadline)?;
            thread::sleep(Duration::from_millis(2));
        }
        check(&self.shared, cancel, deadline)?;
        self.shared.drained.store(true, Ordering::Release);
        Ok(())
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.shared.stop(deadline)
    }
}

impl Drop for CpalTxSink {
    fn drop(&mut self) {
        let _ = self
            .shared
            .stop(Instant::now() + Duration::from_millis(500));
    }
}

fn check(shared: &Shared, cancel: &Cancel, deadline: Instant) -> Result<()> {
    if cancel.is_cancelled()
        || Instant::now() >= deadline
        || shared.stopped.load(Ordering::Acquire)
        || shared.cancel.is_cancelled()
    {
        return Err("transmit audio stopped or failed".into());
    }
    Ok(())
}

fn open_stream(
    device_id: &str,
    samples: &[f32],
    stop: mpsc::Sender<()>,
    cancel: Cancel,
) -> Result<(Arc<Shared>, Stream)> {
    let output::PlaybackDevice {
        device,
        preferred: config,
        ..
    } = output::resolve(device_id)?;
    let converted = resample::for_device(samples, config.sample_rate())?;
    let shared = Arc::new(Shared::new(converted, stop, cancel)?);
    let stream = build_selected(&device, config, shared.clone())?;
    stream.play()?;
    Ok((shared, stream))
}

fn build_selected(
    device: &Device,
    config: SupportedStreamConfig,
    shared: Arc<Shared>,
) -> Result<Stream> {
    let mut stream_config = config.config();
    if let SupportedBufferSize::Range { min, max } = *config.buffer_size() {
        stream_config.buffer_size = BufferSize::Fixed((config.sample_rate() / 100).clamp(min, max));
    }
    macro_rules! build {
        ($sample:ty) => {
            build_stream::<$sample>(device, stream_config, shared)
        };
    }
    match config.sample_format() {
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        SampleFormat::I8 => build!(i8),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I24 => build!(I24),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U8 => build!(u8),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U24 => build!(U24),
        SampleFormat::U32 => build!(u32),
        SampleFormat::U64 => build!(u64),
        _ => Err("unsupported transmit audio format".into()),
    }
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
) -> Result<Stream> {
    let playback = shared.clone();
    let errors = shared;
    let channels = usize::from(config.channels);
    let rate = config.sample_rate;
    let mut scratch = Vec::new();
    Ok(device.build_output_stream(
        config,
        move |data: &mut [T], info| {
            if scratch.len() != data.len() {
                scratch.resize(data.len(), 0.0);
            }
            let before = playback.playback.submitted();
            if playback.playback.render(&mut scratch, channels).is_err() {
                playback.fail();
            }
            for (dest, sample) in data.iter_mut().zip(&scratch) {
                *dest = T::from_sample(*sample);
            }
            if !before && playback.playback.submitted() {
                let timestamp = info.timestamp();
                let Some(latency) = timestamp
                    .playback
                    .checked_duration_since(timestamp.callback)
                else {
                    playback.fail();
                    return;
                };
                let frames = data.len() / channels;
                let tail = Duration::from_secs_f64(frames as f64 / f64::from(rate));
                let total = latency + tail + Duration::from_millis(20);
                playback.drain_nanos.store(
                    total.as_nanos().min(u128::from(u64::MAX - 1)) as u64 + 1,
                    Ordering::Release,
                );
            }
        },
        move |_| {
            errors.fail();
        },
        Some(Duration::from_secs(2)),
    )?)
}

#[cfg(test)]
mod playback_tests {
    use super::*;
    use tdigi_core::{radio::loopback::LoopbackTx, settings::Settings, transmit::safety::State};

    pub(super) fn enabled_controller() -> (LoopbackTx, Controller) {
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(3)).unwrap();
        let mut settings = Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        controller.enable(&settings).unwrap();
        (radio, controller)
    }

    #[test]
    fn retry_after_close_requires_drain_only_if_the_callback_took_waveform_audio() {
        for frames in 0..=2 {
            let (stop, _worker) = mpsc::channel();
            let samples = vec![0.0, -0.5];
            let shared = Arc::new(Shared::new(samples.clone(), stop, Cancel::new()).unwrap());
            let mut sink = CpalTxSink {
                original: samples.clone(),
                shared: shared.clone(),
            };
            let mut buffer = [1.0; 4];
            shared.playback.render(&mut buffer, 2).unwrap();
            assert_eq!(buffer, [0.0; 4]);
            let cancel = Cancel::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            sink.write_audio(&samples, &cancel, deadline).unwrap();
            shared
                .playback
                .render(&mut buffer[..2 * frames], 2)
                .unwrap();
            if frames == 2 {
                assert_eq!(buffer, [0.0, 0.0, -0.5, -0.5]);
            }

            let handle = sink.stop_handle();
            assert_eq!(
                handle.stop(Instant::now()).unwrap_err().to_string(),
                "audio stop timed out"
            );
            shared.mark_closed();
            for _ in 0..2 {
                let result = handle.stop(deadline);
                if frames == 0 {
                    result.unwrap();
                } else {
                    assert_eq!(
                        result.unwrap_err().to_string(),
                        "audio device buffer state is unknown"
                    );
                }
                assert!(sink.write_audio(&samples, &cancel, deadline).is_err());
                buffer.fill(1.0);
                shared.playback.render(&mut buffer, 2).unwrap();
                assert_eq!(buffer, [0.0; 4]);
            }
        }
    }

    #[test]
    fn output_failure_revokes_a_pending_slot_without_cancelling_receive() {
        let (radio, controller) = enabled_controller();
        let rx = Cancel::new();
        let output = rx.child();
        let controller = controller.with_parent_cancel(output.clone());
        let samples = vec![0.25; 120];
        let (stop, _worker) = mpsc::channel();
        let shared = Arc::new(Shared::new(samples.clone(), stop, output).unwrap());
        let mut sink = CpalTxSink {
            original: samples.clone(),
            shared: shared.clone(),
        };
        let start = Instant::now() + Duration::from_secs(10);
        thread::scope(|scope| {
            let tx = scope.spawn(|| sink.transmit(&controller, &samples, start));
            let timeout = Instant::now() + Duration::from_secs(2);
            while controller.state() != State::Scheduled {
                assert!(Instant::now() < timeout);
                thread::sleep(Duration::from_millis(1));
            }
            shared.fail();
            shared.mark_closed();
            assert!(tx.join().unwrap().is_err());
            assert!(Instant::now() < start - Duration::from_secs(1));
        });
        assert!(!rx.is_cancelled());
        assert!(!radio.is_keyed());
        assert!(shared.playback.stopped_before_output());
    }

    #[test]
    fn late_output_error_fails_only_the_current_transmission() {
        let (radio, controller) = enabled_controller();
        let samples = [0.25];
        for fail_on_close in [true, false] {
            let (stop, stop_rx) = mpsc::channel();
            let shared = Arc::new(Shared::new(samples.to_vec(), stop, Cancel::new()).unwrap());
            let mut sink = CpalTxSink {
                original: samples.to_vec(),
                shared: shared.clone(),
            };
            let ptt = radio.clone();
            let worker = thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(3);
                let mut output = [0.0];
                while !shared.playback.submitted() {
                    assert!(Instant::now() < deadline);
                    shared.playback.render(&mut output, 1).unwrap();
                    thread::yield_now();
                }
                assert_eq!(output, samples);
                assert!(ptt.is_keyed());
                shared.drain_nanos.store(1, Ordering::Release);
                stop_rx.recv_timeout(Duration::from_secs(3)).unwrap();
                assert!(shared.drained.load(Ordering::Acquire));
                assert!(!ptt.is_keyed());
                if fail_on_close {
                    shared.fail();
                }
                shared.mark_closed();
            });

            let result = sink.transmit(&controller, &samples, Instant::now());
            worker.join().unwrap();
            assert!(!radio.is_keyed());
            assert_eq!(controller.state(), State::Ready);
            if fail_on_close {
                assert_eq!(result.unwrap_err().to_string(), text::FAILED);
            } else {
                result.unwrap();
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::{playback_tests::enabled_controller, *};

    #[test]
    fn usb_audio_duplex() {
        use std::{
            io::Write,
            process::{Command, Stdio},
        };
        let mut child = Command::new("timeout")
            .arg("15s")
            .arg(std::env::current_exe().unwrap())
            .args([
                "transmit_audio::tests::duplex_child",
                "--ignored",
                "--exact",
            ])
            .env(
                "ALSA_CONFIG_PATH",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/alsa-duplex.conf"),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pipe = child.stdin.take().unwrap();
        let feed = thread::spawn(move || {
            while pipe.write_all(&[0; 3840]).is_ok() {
                thread::sleep(Duration::from_millis(10));
            }
        });
        let result = child.wait_with_output().unwrap();
        feed.join().unwrap();
        let output = String::from_utf8_lossy(&result.stdout);
        assert!(
            result.status.success() && output.contains("1 passed"),
            "{output}"
        );
    }

    #[test]
    #[ignore = "requires isolated ALSA and a paced input pipe"]
    fn duplex_child() {
        use tdigi_core::{
            config::open_source,
            radio::{
                loopback::LoopbackTx,
                registry::usb_audio::{Channel, Settings},
            },
            transmit::controller::Controller,
        };
        let cancel = Cancel::new();
        let mut input = open_source(
            Settings {
                device: "default".into(),
                channel: Channel::Iq,
                swap: false,
                rigctld: None,
                native: None,
                flrig: None,
            }
            .source(48000, 14074000),
            &cancel,
        )
        .unwrap();
        let initial = input.read_block(&cancel).unwrap().unwrap();
        let radio = LoopbackTx::default();
        let controller = Controller::new(Arc::new(radio.ptt()), Duration::from_secs(3)).unwrap();
        let mut settings = tdigi_core::settings::Settings::default();
        settings.transmit.enabled = true;
        settings.station.call = "K0EDL".into();
        controller.enable(&settings).unwrap();
        let samples = vec![0.25; 1200];
        let mut sink = CpalTxSink::open("default".into(), samples.clone(), Cancel::new()).unwrap();
        thread::scope(|scope| {
            let tx = scope.spawn(|| {
                controller.transmit(
                    &mut sink,
                    &samples,
                    Instant::now() + Duration::from_millis(100),
                )
            });
            let mut next = initial.samples.len() as u64;
            let mut blocks = 0;
            while !tx.is_finished() {
                let block = input.read_block(&cancel).unwrap().unwrap();
                assert_eq!(block.first_index, next);
                next += block.samples.len() as u64;
                blocks += 1;
            }
            tx.join().unwrap().unwrap();
            assert!(blocks > 0);
            assert!(!radio.is_keyed());
            assert_eq!(
                input.read_block(&cancel).unwrap().unwrap().first_index,
                next
            );
        });
        cancel.cancel();
        assert!(input.read_block(&cancel).unwrap().is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn listed_ids_open_the_same_output_for_listen_and_transmit() {
        use crate::audio::{CpalSink, output_devices};
        use std::{env, path::Path, process::Command};
        use tdigi_core::listen::AudioSink;

        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alsa-null.conf");
        if env::var_os("ALSA_CONFIG_PATH").as_deref() != Some(config.as_os_str()) {
            let test =
                "transmit_audio::tests::listed_ids_open_the_same_output_for_listen_and_transmit";
            let result = Command::new(env::current_exe().unwrap())
                .args([test, "--exact"])
                .env("ALSA_CONFIG_PATH", config)
                .output()
                .unwrap();
            assert!(result.status.success(), "{result:?}");
            assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
            return;
        }

        let listed = output_devices();
        let samples = vec![0.0; 1200];
        for (id, listed_id) in [
            ("alsa:tdigi_solo:CARD=USB", "alsa:tdigi_solo:CARD=USB"),
            (
                "alsa:tdigi_dual:CARD=USB,DEV=0",
                "alsa:tdigi_dual:CARD=USB,DEV=0",
            ),
            (
                "alsa:tdigi_dual:CARD=DUAL,DEV=0",
                "alsa:tdigi_dual:CARD=DUAL,DEV=0",
            ),
            ("alsa:plughw:DUAL,0", "alsa:plughw:CARD=DUAL,DEV=0"),
            ("alsa:swapped:CARD=0,DEV=1", "alsa:swapped:CARD=0,DEV=1"),
            ("alsa:swapped:CARD=1,DEV=0", "alsa:swapped:CARD=1,DEV=0"),
        ] {
            assert!(
                listed.iter().any(|(found, _)| found == listed_id),
                "{listed:?}"
            );
            let format = output::resolve(listed_id).unwrap().preferred;
            let speaker = CpalSink::open(false, id.into()).unwrap();
            assert_eq!(speaker.stats().rate_hz, format.sample_rate());
            drop(speaker);
            let tx = CpalTxSink::open(id.into(), samples.clone(), Cancel::new()).unwrap();
            tx.stop_handle()
                .stop(Instant::now() + Duration::from_secs(3))
                .unwrap();
        }
        // Unlisted custom names cannot assume CARD,DEV order, even when
        // both named interpretations are present and usable.
        for id in [
            "alsa:tdigi_dual:CARD=USB",
            "alsa:tdigi_dual:CARD=OTHER",
            "alsa:tdigi_dual:DUAL,0",
            "alsa:swapped:1,0",
            "alsa:plughw:DUAL,00",
        ] {
            assert!(CpalSink::open(false, id.into()).is_err(), "{id}");
            assert!(
                CpalTxSink::open(id.into(), samples.clone(), Cancel::new()).is_err(),
                "{id}"
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn alsa_null_output_contracts() {
        use std::{path::Path, process::Command};
        let config = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/alsa-null.conf");
        for name in [
            "transmit_audio::tests::null_device_drains_then_stops",
            "transmit_audio::tests::interrupted_output_reports_unconfirmed_buffer_state",
            "transmit_audio::tests::coordinator_keys_and_releases_around_null_device_playback",
        ] {
            let result = Command::new(std::env::current_exe().unwrap())
                .args([name, "--ignored", "--exact", "--test-threads=1"])
                .env("ALSA_CONFIG_PATH", &config)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{name}: {}{}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(
                String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                "{name}: no test executed"
            );
        }
    }

    #[test]
    #[ignore = "requires ALSA_CONFIG_PATH pointing to tests/alsa-null.conf"]
    fn null_device_drains_then_stops() {
        let samples = vec![0.25; 1200];
        let mut sink = CpalTxSink::open("default".into(), samples.clone(), Cancel::new()).unwrap();
        let cancel = Cancel::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        sink.write_audio(&samples, &cancel, deadline).unwrap();
        sink.finish(&cancel, deadline).unwrap();
        sink.stop_handle().stop(deadline).unwrap();
        assert!(sink.write_audio(&samples, &cancel, deadline).is_err());
    }

    #[test]
    #[ignore = "requires ALSA_CONFIG_PATH pointing to tests/alsa-null.conf"]
    fn interrupted_output_reports_unconfirmed_buffer_state() {
        let samples = vec![0.25; 12_000];
        let mut sink = CpalTxSink::open("default".into(), samples.clone(), Cancel::new()).unwrap();
        let cancel = Cancel::new();
        let deadline = Instant::now() + Duration::from_secs(3);
        sink.write_audio(&samples, &cancel, deadline).unwrap();
        while !sink.shared.playback.submitted() {
            assert!(
                Instant::now() < deadline,
                "ALSA did not request the waveform"
            );
            thread::yield_now();
        }
        for _ in 0..2 {
            assert_eq!(
                sink.stop_handle().stop(deadline).unwrap_err().to_string(),
                "audio device buffer state is unknown"
            );
        }
        assert!(sink.write_audio(&samples, &cancel, deadline).is_err());
    }

    #[test]
    #[ignore = "requires ALSA_CONFIG_PATH pointing to tests/alsa-null.conf"]
    fn coordinator_keys_and_releases_around_null_device_playback() {
        let samples = vec![0.25; 1200];
        let mut sink = CpalTxSink::open("default".into(), samples.clone(), Cancel::new()).unwrap();
        let (radio, controller) = enabled_controller();
        sink.transmit(
            &controller,
            &samples,
            Instant::now() + Duration::from_millis(50),
        )
        .unwrap();
        assert!(!radio.is_keyed());
    }
}
