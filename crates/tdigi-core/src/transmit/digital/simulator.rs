use super::{Controller, Request, Waveform, duration, text};
use crate::{
    Cancel, Cancelled, Result,
    radio::{
        interfaces::{TxAudioSink, TxAudioStop},
        loopback::{LoopbackAudioSink, LoopbackTx},
    },
    settings::Settings,
};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use time::OffsetDateTime;

// A new sink is required after every release. Pace it against elapsed time
// so Stop and the watchdog also operate during a long continuous message.
struct Paced {
    radio: LoopbackTx,
    sink: LoopbackAudioSink,
}

impl TxAudioSink for Paced {
    fn rate_hz(&self) -> u32 {
        self.sink.rate_hz()
    }
    fn stop_handle(&self) -> Arc<dyn TxAudioStop> {
        self.sink.stop_handle()
    }
    fn write_audio(&mut self, samples: &[f32], cancel: &Cancel, deadline: Instant) -> Result<()> {
        let start = Instant::now();
        for (i, chunk) in samples.chunks(240).enumerate() {
            if !self.radio.is_keyed() {
                return Err("Loopback PTT lost.".into());
            }
            self.sink.write_audio(chunk, cancel, deadline)?;
            let end = start + duration(&samples[..(i * 240 + chunk.len())]);
            thread::sleep(end.saturating_duration_since(Instant::now()));
        }
        Ok(())
    }
    fn finish(&mut self, cancel: &Cancel, deadline: Instant) -> Result<()> {
        self.sink.finish(cancel, deadline)
    }
    fn abort(&mut self, deadline: Instant) -> Result<()> {
        self.sink.abort(deadline)
    }
}

fn start_delay(now: OffsetDateTime, period: i128, offset_ms: usize, odd: Option<bool>) -> Duration {
    if period == 0 {
        return Duration::from_millis(300);
    }
    // Even Turbo needs the full PTT lead. Skip a boundary if it is too close.
    let earliest = now.unix_timestamp_nanos() + 300_000_000 - offset_ms as i128 * 1_000_000;
    let mut wait = (-earliest).rem_euclid(period);
    let slot = (earliest + wait).div_euclid(period);
    if odd.is_some_and(|odd| odd != (slot.rem_euclid(2) == 1)) {
        wait += period;
    }
    Duration::from_nanos((300_000_000 + wait) as u64)
}

// Both frontends share one 50% continuous duty cap across process restarts.
// Charge the entire planned transmission even if it is interrupted.
fn reserve(path: &Path, now: i128, airtime: Duration) -> Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    file.try_lock().map_err(|_| text::BUSY)?;
    let len = file.metadata()?.len();
    if len != 0 {
        if len != 16 {
            return Err("Invalid continuous TX duty record.".into());
        }
        let mut bytes = [0u8; 16];
        file.read_exact(&mut bytes)?;
        let until = i128::from_le_bytes(bytes);
        if until <= 0 {
            return Err("Invalid continuous TX duty record.".into());
        }
        if now < until {
            return Err("Continuous TX cooling down. Wait for the duty limit to reset.".into());
        }
    }
    file.rewind()?;
    let until = now + 2 * airtime.as_nanos() as i128;
    file.write_all(&until.to_le_bytes())?;
    file.sync_data()?;
    Ok(file)
}

impl Request {
    pub fn simulate(
        &self,
        settings: &Settings,
        armed: bool,
        cancel: &Cancel,
        on_ready: impl FnOnce(Arc<Controller>) -> Result<()>,
    ) -> Result<Waveform> {
        if !armed {
            return Err(text::ARM_REQUIRED.into());
        }
        if !settings.transmit.enabled {
            return Err(text::NOT_ENABLED_OR_NO_CALL.into());
        }
        let wave = self.generate(settings, cancel)?;
        let radio = LoopbackTx::default();
        let controller = Arc::new(
            Controller::new(Arc::new(radio.ptt()), wave.watchdog)?
                .with_parent_cancel(cancel.clone()),
        );
        controller.enable(settings)?;
        on_ready(controller.clone())?;
        if cancel.is_cancelled() {
            return Err(Cancelled.into());
        }
        wave.send_frames(false, |samples, start| {
            let mut sink = Paced {
                sink: radio.audio_sink(12000)?,
                radio: radio.clone(),
            };
            let result = controller.transmit(&mut sink, samples, start);
            if radio.is_keyed() || controller.output_status().1.is_some() {
                return Err(text::RELEASE_UNCONFIRMED.into());
            }
            if cancel.is_cancelled() {
                return Err(text::STOPPED.into());
            }
            result
        })?;
        if !radio
            .captured_audio()?
            .iter()
            .eq(wave.frames.iter().flatten())
        {
            return Err("Incomplete loopback capture.".into());
        }
        Ok(wave)
    }
}

impl Waveform {
    /// Reserve the complete keyed interval before handing any audio to the
    /// controller. Consecutive JS8 frames never slide after a late start.
    pub fn send_frames(
        &self,
        live: bool,
        mut send: impl FnMut(&[f32], Instant) -> Result<()>,
    ) -> Result<()> {
        let period = self.profile.mode().period_nanos();
        let now = Instant::now();
        let utc = OffsetDateTime::now_utc();
        let mut start = now + start_delay(utc, period, self.profile.delay_ms(), self.first_odd);
        let _reservation = if period == 0 {
            let dir = dirs::data_local_dir()
                .ok_or("No local data directory.")?
                .join("tdigi");
            std::fs::create_dir_all(&dir)?;
            let path = if live {
                "continuous-live.duty"
            } else {
                "continuous-loopback.duty"
            };
            // Include key lead, the entire possible watchdog interval and release.
            Some(reserve(
                &dir.join(path),
                utc.unix_timestamp_nanos(),
                self.watchdog + Duration::from_secs(1),
            )?)
        } else {
            None
        };
        for samples in &self.frames {
            send(samples, start)?;
            start += Duration::from_nanos(period as u64);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;
    #[test]
    fn utc_start_keeps_key_lead_and_speed_offset() {
        let t = datetime!(2026-12-04 12:00 UTC);
        for (period, delay, expected) in [
            (15, 500, 500),
            (10, 200, 10200),
            (6, 100, 6100),
            (30, 500, 500),
        ] {
            let ns = period * 1_000_000_000;
            assert_eq!(
                start_delay(t, ns, delay, None),
                Duration::from_millis(expected)
            );
            assert_eq!(
                start_delay(t - time::Duration::milliseconds(251), ns, delay, None),
                Duration::from_millis(251 + delay as u64)
            );
        }
    }
    #[test]
    fn reply_uses_the_opposite_observed_period() {
        let t = datetime!(2026-12-04 12:00 UTC);
        let period = 15_000_000_000;
        assert_eq!(
            start_delay(t, period, 500, Some(true)),
            Duration::from_millis(15500)
        );
        assert_eq!(
            start_delay(t + time::Duration::seconds(1), period, 500, Some(false)),
            Duration::from_millis(29500)
        );
    }
    #[test]
    fn continuous_reservation_survives_reopen_and_rejects_overlap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("duty");
        let air = Duration::from_secs(10);
        let guard = reserve(&path, 0, air).unwrap();
        assert!(reserve(&path, 30_000_000_000, air).is_err());
        drop(guard);
        assert!(reserve(&path, 19_999_999_999, air).is_err());
        assert!(reserve(&path, 20_000_000_000, air).is_ok());
        for garbage in [vec![1; 17], vec![0; 16], vec![2; 5], vec![255; 16]] {
            std::fs::write(&path, garbage).unwrap();
            assert!(reserve(&path, 99_000_000_000, air).is_err());
        }
    }
}
