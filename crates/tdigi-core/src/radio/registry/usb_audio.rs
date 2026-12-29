//! A sound card supplies either demodulated AF or a clocked pair of I/Q channels.
use super::{Driver, Manifest, SampleRates, VendorDriver};
use crate::{
    Cancel, Result,
    config::{DriverSettings, Source},
    source::IqSource,
};
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;

pub(super) const DRIVER: Driver = Driver {
    manifest: Manifest {
        rx_audio: true,
        cat: true,
        ..super::receive_manifest(
            "usbAudio",
            "USB audio / stereo IQ",
            cfg!(feature = "audio-input"),
            true,
            SampleRates::DeviceDependent,
            VendorDriver::No,
        )
    },
    open,
    validate: Some(|source| settings(source).map(drop)),
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Mono,
    Left,
    Right,
    Mix,
    Iq,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub device: String,
    pub channel: Channel,
    #[serde(default)]
    pub swap: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native: Option<crate::radio::native::Settings>,
    pub rigctld: Option<SocketAddr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flrig: Option<SocketAddr>,
}

pub fn cat_name(source: &Source) -> Option<&'static str> {
    let Source::Driver {
        driver, settings, ..
    } = source
    else {
        return None;
    };
    if driver != "usbAudio" {
        return None;
    }
    ["flrig", "rigctld"]
        .into_iter()
        .find(|name| !settings.0[*name].is_null())
}

impl Settings {
    pub fn source(self, rate: u32, freq_hz: i64) -> Source {
        Source::Driver {
            driver: DRIVER.manifest.id.into(),
            rate,
            freq_hz,
            settings: DriverSettings(serde_json::to_value(self).unwrap()),
        }
    }
}

fn settings(source: &Source) -> Result<Settings> {
    let Source::Driver {
        settings,
        rate,
        freq_hz,
        ..
    } = source
    else {
        return Err(super::INVALID_DRIVER.into());
    };
    crate::source::validate_rate(*rate)?;
    let options: Settings = serde_json::from_value(settings.0.clone())
        .map_err(|_| "Check the audio input, channel and CAT settings.")?;
    if options.rigctld.is_some() && options.flrig.is_some() {
        return Err("Choose either rigctld or flrig for dial tracking.".into());
    }
    if options.device.trim().is_empty()
        || *freq_hz <= 0
        || options
            .flrig
            .is_some_and(|addr| addr.port() == 0 || addr.ip().is_unspecified())
        || options.rigctld.is_some_and(|addr| addr.port() == 0)
    {
        return Err("Choose an input, a positive dial frequency and a valid CAT port.".into());
    }
    if let Some(native) = &options.native {
        if options.rigctld.is_some() || options.flrig.is_some() {
            return Err("Choose either native CAT or a rigctld/flrig address.".into());
        }
        if native.model == crate::radio::native::Model::XieguG90 && options.channel != Channel::Mono
        {
            return Err("Choose mono audio for the Xiegu G90.".into());
        }
        native.validate(options.channel == Channel::Iq, *rate)?;
    }
    if options.swap && options.channel != Channel::Iq {
        return Err("Swap requires stereo IQ.".into());
    }
    Ok(options)
}

pub fn native_model(source: &Source) -> Option<crate::radio::native::Model> {
    if !matches!(source,Source::Driver{driver,..} if driver==DRIVER.manifest.id) {
        return None;
    }
    Some(settings(source).ok()?.native?.model)
}

pub(crate) fn tracks_iq_dial(source: &Source) -> bool {
    matches!(source, Source::Driver { driver, .. } if driver == DRIVER.manifest.id)
        && settings(source).is_ok_and(|s| {
            s.channel == Channel::Iq
                && (s.rigctld.is_some() || s.flrig.is_some() || s.native.is_some())
        })
}

pub fn is_af(source: &Source) -> bool {
    matches!(source, Source::Driver { driver, .. } if driver == DRIVER.manifest.id)
        && settings(source).is_ok_and(|s| s.channel != Channel::Iq)
}

#[cfg(not(feature = "audio-input"))]
fn open(_: Source, _: &Cancel) -> Result<Box<dyn IqSource>> {
    Err("Audio input unavailable. Use a build with audio support.".into())
}

#[cfg(feature = "audio-input")]
use capture::open;

#[cfg(feature = "audio-input")]
mod capture {
    use super::*;
    use crate::{
        CaptureLoss,
        radio::{
            CentreProvenance, RetuneOutcome,
            audio_input::{CaptureChannel, PendingInput, capture_error},
            flrig::Flrig,
            interfaces::{AudioSource, PttProvider, ReceiverControl, ReceiverId},
            native::control::Dial,
            rigctld::Rigctld,
        },
        source::{IqBlock, SourceInfo},
    };
    use num_complex::Complex32;
    use std::{
        sync::{Arc, Mutex, mpsc},
        thread,
        time::Duration,
    };

    fn read_dial(cat: &mut dyn ReceiverControl) -> Result<Dial> {
        let state = cat.receiver_state(&ReceiverId("current".into()))?;
        let hz = state.frequency_hz as i64;
        if hz > i64::MAX - 3_200_000 {
            return Err("Invalid radio frequency.".into());
        }
        let mode = state.mode;
        let lower = match mode.as_str() {
            "LSB" | "LSB-D" | "D-LSB" | "DATA-L" | "PKTLSB" | "ECSSLSB" | "CWR" | "CW-R" => true,
            "USB" | "USB-D" | "D-USB" | "DATA-U" | "PKTUSB" | "ECSSUSB" | "DIGU" | "IQ" | "CW"
            | "DATA" | "RTTYR" | "RTTY-R" => false,
            "DIGL" | "RTTY" => true,
            _ => return Err(format!("Unsupported CAT mode {mode}. Select USB or LSB.").into()),
        };
        Ok(Dial { hz, lower })
    }

    struct DialUpdate {
        dial: Dial,
        loss: CaptureLoss,
    }

    struct Tracker {
        pending: Arc<Mutex<Option<Result<DialUpdate>>>>,
        loss: CaptureLoss,
        stop: mpsc::Sender<()>,
        interrupt: Option<Cancel>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl Tracker {
        fn take_update(&mut self) -> Result<Option<Dial>> {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.is_none()
                && self
                    .worker
                    .as_ref()
                    .is_some_and(thread::JoinHandle::is_finished)
            {
                return Err(mpsc::TryRecvError::Disconnected.into());
            }
            Ok(pending.take().transpose()?.map(|update| {
                self.loss = update.loss;
                update.dial
            }))
        }

        fn start<C: ReceiverControl + 'static>(
            mut cat: C,
            cancel: &Cancel,
            interrupt_on: fn(&mut C, &Cancel),
        ) -> Result<(Self, Dial)> {
            interrupt_on(&mut cat, cancel);
            let initial = read_dial(&mut cat);
            if cancel.is_cancelled() {
                return Err(crate::Cancelled.into());
            }
            // The caller can use a different cancellation token after startup.
            let interrupt = Cancel::new();
            interrupt_on(&mut cat, &interrupt);
            Self::run(initial?, Some(interrupt), move || {
                read_dial(&mut cat).map(Some)
            })
        }

        fn spawn(
            mut poll: impl FnMut() -> Result<Option<Dial>> + Send + 'static,
        ) -> Result<(Self, Dial)> {
            let initial = poll()?.ok_or("CI-V control unavailable")?;
            Self::run(initial, None, poll)
        }

        fn run(
            initial: Dial,
            interrupt: Option<Cancel>,
            mut poll: impl FnMut() -> Result<Option<Dial>> + Send + 'static,
        ) -> Result<(Self, Dial)> {
            let loss = CaptureLoss::default();
            let mut current = loss.clone();
            let pending = Arc::new(Mutex::new(None));
            let updates = Arc::clone(&pending);
            let (stop, rx) = mpsc::channel();
            let worker = thread::Builder::new()
                .name("usb-audio-cat".into())
                .spawn(move || {
                    let mut last = initial;
                    while matches!(
                        rx.recv_timeout(Duration::from_millis(500)),
                        Err(mpsc::RecvTimeoutError::Timeout)
                    ) {
                        let next = match poll() {
                            Ok(Some(dial)) if dial != last => {
                                // Revoke the old dial even when its update has not yet been read.
                                current.report();
                                current = CaptureLoss::default();
                                last = dial;
                                Ok(DialUpdate {
                                    dial,
                                    loss: current.clone(),
                                })
                            }
                            Ok(_) => continue,
                            Err(error) => {
                                current.report();
                                Err(error)
                            }
                        };
                        // Capture can still be draining the previous band. Returning
                        // to the original dial also breaks sample continuity.
                        let failed = next.is_err();
                        *updates.lock().unwrap_or_else(|e| e.into_inner()) = Some(next);
                        if failed {
                            break;
                        }
                    }
                })?;
            Ok((
                Self {
                    pending,
                    loss,
                    stop,
                    interrupt,
                    worker: Some(worker),
                },
                initial,
            ))
        }
    }
    impl Drop for Tracker {
        fn drop(&mut self) {
            if let Some(interrupt) = &self.interrupt {
                interrupt.cancel();
            }
            let _ = self.stop.send(());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    struct Input {
        // Fields drop in order. Stop polling before native audio teardown can block.
        tracker: Option<Tracker>,
        channels: Vec<CaptureChannel>,
        channel: Channel,
        info: SourceInfo,
        dial: Dial,
        provider: Option<Arc<dyn PttProvider>>,
        origin: u64,
        next: u64,
    }

    pub(super) fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
        if cancel.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        let options = settings(&source)?;
        let (rate, hz) = source.rate_and_center();
        let input = PendingInput::reserve(options.device, cancel).map_err(capture_error)?;
        let mut provider = None;
        let (tracker, dial) = if let Some(native) = options.native {
            // Only the handshake and initial dial read belong to this token.
            // Later polling and native PTT release share the same serial port.
            let opening = Arc::new(cancel.clone());
            let mut cat = native.connect(&opening)?;
            provider = cat.provider();
            let (tracker, dial) = Tracker::spawn(move || cat.poll())?;
            (Some(tracker), dial)
        } else if let Some(address) = options.rigctld {
            let cat = Rigctld::new(address, Duration::from_millis(500))?;
            let (tracker, dial) = Tracker::start(cat, cancel, Rigctld::interrupt_on)?;
            (Some(tracker), dial)
        } else if let Some(address) = options.flrig {
            let cat = Flrig::new(address, Duration::from_millis(500))?;
            let (tracker, dial) = Tracker::start(cat, cancel, Flrig::interrupt_on)?;
            (Some(tracker), dial)
        } else {
            (None, Dial { hz, lower: false })
        };
        if cancel.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        let indices = indices(options.channel, options.swap);
        let needed = if options.channel == Channel::Mono {
            1
        } else {
            2
        };
        let channels = input.open(indices, Some((rate, needed)))?;
        let info = SourceInfo {
            rate_hz: rate,
            rf_center_hz: dial.hz,
            start_utc: channels[0].started_utc(),
        };
        Ok(Box::new(Input {
            tracker,
            channels,
            channel: options.channel,
            info,
            dial,
            provider,
            origin: 0,
            next: 0,
        }))
    }

    fn indices(channel: Channel, swap: bool) -> Vec<usize> {
        match channel {
            Channel::Mono | Channel::Left => vec![0],
            Channel::Right => vec![1],
            Channel::Iq if swap => vec![1, 0],
            Channel::Iq | Channel::Mix => vec![0, 1],
        }
    }

    fn combine(channel: Channel, first: Vec<f32>, second: Option<Vec<f32>>) -> Vec<Complex32> {
        match second {
            None => first.into_iter().map(Complex32::from).collect(),
            Some(other) => first
                .into_iter()
                .zip(other)
                .map(|(a, b)| {
                    if channel == Channel::Mix {
                        Complex32::from((a + b) * 0.5)
                    } else {
                        Complex32::new(a, b)
                    }
                })
                .collect(),
        }
    }

    impl IqSource for Input {
        fn info(&self) -> SourceInfo {
            self.info
        }
        fn is_live(&self) -> bool {
            true
        }
        fn is_audio(&self) -> bool {
            self.channel != Channel::Iq
        }
        fn has_spectrum(&self) -> bool {
            true
        }
        fn lower_sideband(&self) -> bool {
            self.dial.lower
        }
        fn ptt_provider(&self) -> Option<Arc<dyn PttProvider>> {
            self.provider.clone()
        }
        fn tracks_dial(&self) -> bool {
            self.tracker.is_some()
        }
        fn capture_losses(&self) -> Vec<CaptureLoss> {
            self.channels
                .iter()
                .filter_map(AudioSource::capture_loss)
                .chain(self.tracker.iter().map(|tracker| tracker.loss.clone()))
                .collect()
        }
        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            let Some(tracker) = &mut self.tracker else {
                return Ok(None);
            };
            let Some(dial) = tracker.take_update()? else {
                return Ok(None);
            };
            let discarded_samples = self.channels[0].discard_pending();
            for channel in &self.channels[1..] {
                channel.discard_samples(discarded_samples)?;
            }
            self.origin = self.next + discarded_samples;
            self.next = self.origin;
            self.info.start_utc = self.channels[0].started_utc()
                + time::Duration::seconds_f64(self.origin as f64 / f64::from(self.info.rate_hz));
            self.dial = dial;
            self.info.rf_center_hz = dial.hz;
            Ok(Some(RetuneOutcome {
                info: self.info,
                provenance: CentreProvenance::Verified,
                discarded_samples,
            }))
        }
        fn read_block(&mut self, cancel: &Cancel) -> Result<Option<IqBlock>> {
            let Some(first) = self.channels[0].read_audio(cancel)? else {
                return Ok(None);
            };
            if first.first_index != self.next {
                return Err("Audio interrupted. Restart capture.".into());
            }
            let second = if let Some(channel) = self.channels.get_mut(1) {
                let Some(other) = channel.read_audio(cancel)? else {
                    return Ok(None);
                };
                if other.first_index != first.first_index
                    || other.samples.len() != first.samples.len()
                {
                    return Err("Stereo channels lost synchronization.".into());
                }
                Some(other.samples)
            } else {
                None
            };
            self.next += first.samples.len() as u64;
            Ok(Some(IqBlock {
                first_index: first.first_index - self.origin,
                samples: combine(self.channel, first.samples, second),
            }))
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::{
            radio::audio_input,
            slice::UsbSlice,
            spectrum::{Spectrum, bin_hz},
        };
        use cpal::{I24, Sample};
        use std::io::{BufRead, BufReader, Write};

        fn capture(channel: Channel, swap: bool, frames: &[I24]) -> IqBlock {
            let mapping = indices(channel, swap);
            let (senders, receivers): (Vec<_>, Vec<_>) =
                mapping.iter().map(|_| audio_input::channel(1)).unzip();
            audio_input::dispatch(frames, 2, &mapping, &senders, &mut 0).unwrap();
            let mut blocks = receivers.iter().map(|rx| rx.try_recv().unwrap().samples);
            IqBlock {
                first_index: 0,
                samples: combine(channel, blocks.next().unwrap(), blocks.next()),
            }
        }

        #[test]
        fn reverse_cat_modes_keep_their_sideband_with_either_spelling() {
            for (mode, lower) in [
                ("CW", false),
                ("CWR", true),
                ("CW-R", true),
                ("RTTY", true),
                ("RTTYR", false),
                ("RTTY-R", false),
            ] {
                let (address, server) = crate::radio::flrig::tests::server(vec![
                    ("get_xcvr", "", "IC-705"),
                    ("get_vfo", "", "14074000"),
                    ("get_mode", "", mode),
                ]);
                let mut cat = Flrig::new(address, Duration::from_secs(2)).unwrap();
                assert_eq!(read_dial(&mut cat).unwrap().lower, lower, "{mode}");
                server.join().unwrap();
            }
        }

        #[test]
        fn usb_yaml_round_trip_validates_channel_rate_and_pairing() {
            use crate::config::{parse_config, validate};
            let yaml = include_str!("../../../../../examples/usb-audio-iq.yaml");
            let config = parse_config(yaml).unwrap();
            validate(&config, true).unwrap();
            let json = serde_json::to_vec(&config.source).unwrap();
            let restored: Source = serde_json::from_slice(&json).unwrap();
            let options = settings(&restored).unwrap();
            assert_eq!(options.channel, Channel::Iq);
            assert!(options.rigctld.is_none());
            let flrig = yaml.replace("# flrig:", "flrig:");
            let cfg = parse_config(&flrig).unwrap();
            validate(&cfg, true).unwrap();
            assert_eq!(cat_name(&cfg.source), Some("flrig"));
            assert_eq!(settings(&cfg.source).unwrap().flrig.unwrap().port(), 12345);
            for invalid in [
                flrig.replace("# rigctld:", "rigctld:"),
                flrig.replace(":12345", ":0"),
                yaml.replace("channel: iq", "channel: surround"),
                yaml.replace("48000", "47999"),
                yaml.replace("# rigctld:", "rigctld:")
                    .replace(":4532", ":0"),
                yaml.replace("channel: iq", "channel: mono")
                    .replace("offset_hz: 0", "offset_hz: 200"),
            ] {
                assert!(
                    parse_config(&invalid)
                        .and_then(|cfg| validate(&cfg, true))
                        .is_err(),
                    "{invalid}"
                );
            }
        }

        fn kx3_source(swap: bool) -> Source {
            Settings {
                device: "stereo-line".into(),
                channel: Channel::Iq,
                swap,
                native: Some(crate::radio::native::Settings {
                    model: crate::radio::native::Model::Kx3,
                    port: "ACC1".into(),
                    baud: None,
                    address: None,
                }),
                rigctld: None,
                flrig: None,
            }
            .source(48000, 14_074_000)
        }

        #[test]
        fn kx3_rejects_conflicting_cat_unsupported_rates_and_af_only_rigs() {
            let source = kx3_source(false);
            assert!(!is_af(&source));
            assert!(settings(&source).is_ok());
            for (key, value) in [
                ("model", serde_json::json!("ic705")),
                ("model", serde_json::json!("k4")),
                ("baud", serde_json::json!(0)),
                ("port", serde_json::json!("  ")),
                ("address", serde_json::json!(164)),
                ("password", serde_json::json!("redacted")),
            ] {
                let mut invalid = source.clone();
                let Source::Driver {
                    settings: options, ..
                } = &mut invalid
                else {
                    unreachable!()
                };
                options.0["native"][key] = value;
                assert!(settings(&invalid).is_err());
            }
            let mut opts = settings(&source).unwrap();
            opts.rigctld = Some("127.0.0.1:4532".parse().unwrap());
            assert!(settings(&opts.source(48000, 14_074_000)).is_err());
            assert!(settings(&settings(&source).unwrap().source(44100, 14_074_000)).is_err());
        }

        #[test]
        fn kx3_quadrature_pair_preserves_signed_tone_and_gain() {
            let frames: Vec<_> = (0..4800)
                .flat_map(|n| {
                    let angle = std::f32::consts::TAU * n as f32 / 48.0;
                    [0.25 * angle.cos(), -0.25 * angle.sin()].map(I24::from_sample)
                })
                .collect();
            for swap in [false, true] {
                let opts = settings(&kx3_source(swap)).unwrap();
                let block = capture(opts.channel, opts.swap, &frames);
                let energy = |hz: f32| {
                    block
                        .samples
                        .iter()
                        .enumerate()
                        .map(|(n, x)| {
                            x * Complex32::from_polar(
                                1.0,
                                -std::f32::consts::TAU * hz * n as f32 / 48000.0,
                            )
                        })
                        .sum::<Complex32>()
                        .norm()
                        / 4800.0
                };
                let expected = if swap { 1000.0 } else { -1000.0 };
                assert!((energy(expected) - 0.25).abs() < 0.0001);
                assert!(energy(-expected) < 0.0001);
            }
        }

        #[test]
        fn pcm24_channel_levels_and_mix() {
            let frames = [0.75f32, -0.25, -0.5, 0.5].map(I24::from_sample);
            for (channel, levels) in [
                (Channel::Mono, [0.75, -0.5]),
                (Channel::Left, [0.75, -0.5]),
                (Channel::Right, [-0.25, 0.5]),
                (Channel::Mix, [0.25, 0.0]),
            ] {
                assert_eq!(
                    capture(channel, false, &frames).samples,
                    levels.map(Complex32::from)
                );
            }
        }

        #[test]
        fn stereo_tone_moves_across_dial_and_rejects_opposite_sideband() {
            let frames: Vec<_> = (0..19200)
                .flat_map(|n| {
                    let phase = std::f64::consts::TAU * 1500.0 * n as f64 / 48000.0;
                    [0.5 * phase.cos(), 0.5 * phase.sin()].map(I24::from_sample)
                })
                .collect();
            for swap in [false, true] {
                let block = capture(Channel::Iq, swap, &frames);
                let mut peak = None;
                Spectrum::new(48000).push(&block.samples, |row| {
                    let bin = row.iter().enumerate().max_by_key(|(_, x)| **x).unwrap().0;
                    peak = Some(bin_hz(14074000, 48000, bin));
                });
                assert_eq!(peak, Some(if swap { 14072500.0 } else { 14075500.0 }));
                for lower in [false, true] {
                    let mut slice = UsbSlice::for_sideband(48000, 0, lower).unwrap();
                    let audio = slice.push(&block).unwrap().unwrap();
                    let measured = &audio.mono[500..];
                    let power = measured.iter().map(|x| x * x).sum::<f32>() / measured.len() as f32;
                    if lower == swap {
                        assert!((0.12..0.13).contains(&power), "{power}");
                    } else {
                        assert!(power < 1e-8, "image power {power}");
                    }
                }
            }
        }

        #[test]
        fn stop_interrupts_a_partial_flrig_reply_during_startup() {
            use std::io::Read;
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let cancel = Cancel::new();
            let stop = cancel.clone();
            let server = thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut request = Vec::new();
                let mut reader = BufReader::new(&mut socket);
                while !request.ends_with(b"</methodCall>") {
                    assert_ne!(reader.read_until(b'>', &mut request).unwrap(), 0);
                }
                assert!(String::from_utf8(request).unwrap().contains("rig.get_xcvr"));
                socket
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 256\r\n\r\n<methodResponse>")
                    .unwrap();
                stop.cancel();
                // The peer must close without waiting for the rest of the response.
                match socket.read(&mut [0]) {
                    Ok(0) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                    result => panic!("flrig still connected after Stop: {result:?}"),
                }
            });
            let cat = Flrig::new(address, Duration::from_secs(5)).unwrap();
            let error = Tracker::start(cat, &cancel, Flrig::interrupt_on)
                .err()
                .unwrap();
            server.join().unwrap();
            assert!(error.is::<crate::Cancelled>(), "{error}");
        }

        #[test]
        fn flrig_tracks_sideband_changes_without_an_audio_device() {
            let (address, server) = crate::radio::flrig::tests::server(vec![
                ("get_xcvr", "", "IC-705"),
                ("get_vfo", "", "14074000"),
                ("get_mode", "", "USB-D"),
                ("get_xcvr", "", "IC-705"),
                ("get_vfo", "", "7074000"),
                ("get_mode", "", "LSB-D"),
            ]);
            let startup = Cancel::new();
            let cat = Flrig::new(address, Duration::from_secs(2)).unwrap();
            let (mut tracker, initial) =
                Tracker::start(cat, &startup, Flrig::interrupt_on).unwrap();
            startup.cancel();
            assert_eq!((initial.hz, initial.lower), (14_074_000, false));
            let deadline = std::time::Instant::now() + Duration::from_secs(4);
            let initial_loss = tracker.loss.clone();
            let update = loop {
                if let Some(dial) = tracker.take_update().unwrap() {
                    break dial;
                }
                assert!(std::time::Instant::now() < deadline, "missing flrig dial");
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!((update.hz, update.lower), (7_074_000, true));
            assert!(initial_loss.is_reported());
            drop(tracker);
            server.join().unwrap();
        }

        #[test]
        fn stopping_during_startup_closes_cat_without_another_query() {
            for (during_mode, partial) in [(false, ""), (false, "14074"), (true, "USB\n30")] {
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let address = listener.local_addr().unwrap();
                let cancel = Cancel::new();
                let stop = cancel.clone();
                let server = thread::spawn(move || {
                    let (socket, _) = listener.accept().unwrap();
                    let guard = Some(Duration::from_secs(4));
                    socket.set_read_timeout(guard).unwrap();
                    socket.set_write_timeout(guard).unwrap();
                    let mut reader = BufReader::new(socket);
                    let mut cmd = String::new();
                    reader.read_line(&mut cmd).unwrap();
                    assert_eq!(cmd, "f\n");
                    if during_mode {
                        writeln!(reader.get_mut(), "14074000").unwrap();
                        cmd.clear();
                        reader.read_line(&mut cmd).unwrap();
                        assert_eq!(cmd, "m\n");
                    }
                    write!(reader.get_mut(), "{partial}").unwrap();
                    stop.cancel();
                    if partial.is_empty() {
                        // This complete reply arrives after Stop. It cannot authorize m.
                        let _ = writeln!(reader.get_mut(), "14074000");
                    }
                    cmd.clear();
                    match reader.read_line(&mut cmd) {
                        Ok(0) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                        result => panic!("unexpected CAT traffic after Stop: {result:?} {cmd:?}"),
                    }
                });

                let cat = Rigctld::new(address, Duration::from_millis(500)).unwrap();
                let error = Tracker::start(cat, &cancel, Rigctld::interrupt_on)
                    .err()
                    .unwrap();
                server.join().unwrap();
                assert!(error.is::<crate::Cancelled>(), "{error}");
            }
        }

        fn pending_after_changes(
            final_hz: i64,
            final_mode: &str,
            take_first: bool,
        ) -> Result<Option<Dial>> {
            fn reply(reader: &mut BufReader<std::net::TcpStream>, hz: i64, mode: &str) {
                for (expected, response) in
                    [("f\n", hz.to_string()), ("m\n", format!("{mode}\n3000"))]
                {
                    let mut cmd = String::new();
                    reader.read_line(&mut cmd).unwrap();
                    assert_eq!(cmd, expected);
                    writeln!(reader.get_mut(), "{response}").unwrap();
                }
            }

            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(socket);
                reply(&mut reader, 14_074_000, "PKTUSB");
                reader
            });
            let startup = Cancel::new();
            let cat = Rigctld::new(address, Duration::from_millis(500)).unwrap();
            let (mut tracker, initial) =
                Tracker::start(cat, &startup, Rigctld::interrupt_on).unwrap();
            startup.cancel();
            assert_eq!((initial.hz, initial.lower), (14_074_000, false));
            let mut radio = server.join().unwrap();

            reply(&mut radio, 7_074_000, "LSB");
            // A new request (or disconnect on error) proves the worker has
            // processed the previous reply. Leave the request for reply().
            assert_eq!(radio.fill_buf().unwrap().first(), Some(&b'f'));
            assert!(tracker.loss.is_reported());
            if take_first {
                let change = tracker.take_update().unwrap().unwrap();
                assert_eq!((change.hz, change.lower), (7_074_000, true));
                assert!(!tracker.loss.is_reported());
                assert!(tracker.take_update().unwrap().is_none());
            }
            reply(&mut radio, final_hz, final_mode);
            let closed = radio.fill_buf().unwrap().is_empty();
            assert_eq!(closed, final_mode == "AM");
            let changed = !take_first || final_hz != 7_074_000 || final_mode != "LSB";
            assert_eq!(tracker.loss.is_reported(), changed);
            let update = tracker.take_update();
            if !closed {
                assert!(!tracker.loss.is_reported());
                assert!(tracker.take_update().unwrap().is_none());
                reply(&mut radio, final_hz, final_mode);
            }
            drop(tracker);
            // Stopping before the final reply is read can reset the connection.
            match radio.fill_buf() {
                Ok([]) => {}
                Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                other => panic!("expected CAT disconnect, got {other:?}"),
            }
            update
        }

        #[test]
        fn stop_interrupts_an_incomplete_poll_before_audio_teardown() {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = thread::spawn(move || {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(4)))
                    .unwrap();
                let mut peer = BufReader::new(socket);
                for (expected, reply) in [
                    ("f\n", "14074000\n"),
                    ("m\n", "USB\n3000\n"),
                    ("f\n", "707"),
                ] {
                    let mut cmd = String::new();
                    peer.read_line(&mut cmd).unwrap();
                    assert_eq!(cmd, expected);
                    write!(peer.get_mut(), "{reply}").unwrap();
                }
                peer
            });
            let cat = Rigctld::new(address, Duration::from_secs(8)).unwrap();
            let (tracker, initial) =
                Tracker::start(cat, &Cancel::new(), Rigctld::interrupt_on).unwrap();
            let mut peer = server.join().unwrap();
            let interrupt = tracker.interrupt.clone().unwrap();
            // Hold audio teardown until the CAT peer sees EOF or a stray query.
            let (sent, received) = mpsc::channel();
            let audio = CaptureChannel::with_test_teardown(move || {
                assert!(interrupt.is_cancelled(), "audio closed before CAT stopped");
                let mut command = String::new();
                match peer.read_line(&mut command) {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {}
                    Err(e) => panic!("CAT teardown failed: {e}"),
                }
                sent.send(command).unwrap();
            });
            let input = Input {
                tracker: Some(tracker),
                info: SourceInfo {
                    start_utc: audio.started_utc(),
                    rf_center_hz: initial.hz,
                    rate_hz: audio.rate_hz(),
                },
                channels: vec![audio],
                channel: Channel::Mono,
                dial: initial,
                provider: None,
                origin: 0,
                next: 0,
            };
            let stopped = thread::spawn(move || drop(input));
            assert_eq!(received.recv_timeout(Duration::from_secs(3)).unwrap(), "");
            stopped.join().unwrap();
        }

        #[test]
        fn cat_unchanged_dial_does_not_repeat_the_transition() {
            assert!(
                pending_after_changes(7_074_000, "LSB", true)
                    .unwrap()
                    .is_none()
            );
        }

        #[test]
        fn cat_discards_superseded_dial_and_sideband() {
            let latest = pending_after_changes(7_074_000, "USB", false)
                .unwrap()
                .unwrap();
            assert_eq!((latest.hz, latest.lower), (7_074_000, false));
        }

        #[test]
        fn cat_return_to_initial_dial_still_breaks_sample_continuity() {
            let latest = pending_after_changes(14_074_000, "PKTUSB", false)
                .unwrap()
                .unwrap();
            assert_eq!((latest.hz, latest.lower), (14_074_000, false));
        }

        #[test]
        fn cat_error_supersedes_a_pending_change() {
            let error =
                pending_after_changes(3_573_000, "AM", false).expect_err("accepted stale dial");
            assert!(
                error.to_string().contains("Unsupported CAT mode AM"),
                "{error}"
            );
        }

        #[test]
        fn cat_tracks_dial_and_mode_changes_and_closes_connection() {
            let latest = pending_after_changes(7_074_000, "PKTUSB", true)
                .unwrap()
                .unwrap();
            assert_eq!((latest.hz, latest.lower), (7_074_000, false));
        }
    }
}
