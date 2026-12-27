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
    pub rigctld: Option<SocketAddr>,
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
        .map_err(|_| "Check the audio input, channel and rigctld address (IP:port).")?;
    if options.device.trim().is_empty()
        || *freq_hz <= 0
        || options.rigctld.is_some_and(|addr| addr.port() == 0)
    {
        return Err("Choose an input, a positive dial frequency and a valid CAT port.".into());
    }
    if options.swap && options.channel != Channel::Iq {
        return Err("Swap requires stereo IQ.".into());
    }
    Ok(options)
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
        radio::{
            CentreProvenance, RetuneOutcome,
            audio_input::{CaptureChannel, open_at_rate},
            interfaces::AudioSource,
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

    #[derive(PartialEq, Clone, Copy)]
    struct Dial {
        hz: i64,
        lower: bool,
    }

    fn read_dial(cat: &mut Rigctld) -> Result<Dial> {
        let hz = cat.frequency()? as i64;
        if hz > i64::MAX - 3_200_000 {
            return Err("Invalid radio frequency.".into());
        }
        let (mode, _) = cat.mode()?;
        let lower = match mode.as_str() {
            "LSB" | "PKTLSB" | "ECSSLSB" | "CWR" => true,
            "USB" | "PKTUSB" | "ECSSUSB" | "DIGU" | "IQ" | "CW" | "DATA" | "RTTYR" => false,
            "DIGL" | "RTTY" => true,
            _ => return Err(format!("Unsupported CAT mode {mode}. Select USB or LSB.").into()),
        };
        Ok(Dial { hz, lower })
    }

    struct Tracker {
        pending: Arc<Mutex<Option<Result<Dial>>>>,
        stop: mpsc::Sender<()>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl Tracker {
        fn take_update(&self) -> Result<Option<Dial>> {
            let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            if pending.is_none()
                && self
                    .worker
                    .as_ref()
                    .is_some_and(thread::JoinHandle::is_finished)
            {
                return Err(mpsc::TryRecvError::Disconnected.into());
            }
            pending.take().transpose()
        }

        fn start(address: SocketAddr) -> Result<(Self, Dial)> {
            let mut cat = Rigctld::new(address, Duration::from_millis(500))?;
            let initial = read_dial(&mut cat)?;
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
                        let next = read_dial(&mut cat);
                        if let Ok(dial) = &next {
                            if *dial == last {
                                continue;
                            }
                            last = *dial;
                        }
                        // Capture may still be draining the previous band. Even a
                        // return to the original dial marks a break in the audio.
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
                    stop,
                    worker: Some(worker),
                },
                initial,
            ))
        }
    }
    impl Drop for Tracker {
        fn drop(&mut self) {
            let _ = self.stop.send(());
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    struct Input {
        channels: Vec<CaptureChannel>,
        channel: Channel,
        info: SourceInfo,
        dial: Dial,
        tracker: Option<Tracker>,
        origin: u64,
        next: u64,
    }

    pub(super) fn open(source: Source, cancel: &Cancel) -> Result<Box<dyn IqSource>> {
        if cancel.is_cancelled() {
            return Err(crate::Cancelled.into());
        }
        let options = settings(&source)?;
        let (rate, hz) = source.rate_and_center();
        let (tracker, dial) = if let Some(address) = options.rigctld {
            let (tracker, dial) = Tracker::start(address)?;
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
        let channels = open_at_rate(options.device, indices, Some((rate, needed)))?;
        let info = SourceInfo {
            rate_hz: rate,
            rf_center_hz: dial.hz,
            start_utc: channels[0].started_utc(),
        };
        Ok(Box::new(Input {
            channels,
            channel: options.channel,
            info,
            dial,
            tracker,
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
        fn tracks_dial(&self) -> bool {
            self.tracker.is_some()
        }
        fn poll_dial(&mut self) -> Result<Option<RetuneOutcome>> {
            let Some(tracker) = &self.tracker else {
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
            radio::audio_input::dispatch,
            slice::UsbSlice,
            spectrum::{Spectrum, bin_hz},
        };
        use cpal::{I24, Sample};
        use std::io::{BufRead, BufReader, Write};

        fn capture(channel: Channel, swap: bool, frames: &[I24]) -> IqBlock {
            let mapping = indices(channel, swap);
            let (senders, receivers): (Vec<_>, Vec<_>) =
                mapping.iter().map(|_| mpsc::sync_channel(1)).unzip();
            dispatch(frames, 2, &mapping, &senders, &mut 0).unwrap();
            let mut blocks = receivers.iter().map(|rx| rx.try_recv().unwrap().samples);
            IqBlock {
                first_index: 0,
                samples: combine(channel, blocks.next().unwrap(), blocks.next()),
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
            for invalid in [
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
                    let mut slice = UsbSlice::new(48000, 0).unwrap();
                    slice.select_sideband(lower, 0).unwrap();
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
            let (tracker, initial) = Tracker::start(address).unwrap();
            assert_eq!((initial.hz, initial.lower), (14_074_000, false));
            let mut radio = server.join().unwrap();

            reply(&mut radio, 7_074_000, "LSB");
            // A new request (or disconnect on error) proves the worker has
            // processed the previous reply. Leave the request for reply().
            assert_eq!(radio.fill_buf().unwrap().first(), Some(&b'f'));
            if take_first {
                let change = tracker.take_update().unwrap().unwrap();
                assert_eq!((change.hz, change.lower), (7_074_000, true));
                assert!(tracker.take_update().unwrap().is_none());
            }
            reply(&mut radio, final_hz, final_mode);
            let closed = radio.fill_buf().unwrap().is_empty();
            assert_eq!(closed, final_mode == "AM");
            let update = tracker.take_update();
            if !closed {
                assert!(tracker.take_update().unwrap().is_none());
                reply(&mut radio, final_hz, final_mode);
            }
            drop(tracker);
            assert!(radio.fill_buf().unwrap().is_empty());
            update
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
            let error = pending_after_changes(3_573_000, "AM", false)
                .err()
                .expect("accepted stale dial");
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
