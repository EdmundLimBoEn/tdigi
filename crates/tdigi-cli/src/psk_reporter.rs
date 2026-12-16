use std::io::{self, Write};
use tdigi_core::{
    Cancel, Result, Session, SessionStats,
    config::Slice,
    radio::CentreProvenance,
    reporter::{Receiver, Reporter},
    session::{ReceiveRecord, SessionEvent, SlicePhase, SpectrumObserver},
    source::IqSource,
};

pub(super) struct Reporting {
    reporter: Reporter,
    receiver: Receiver,
}

pub(super) fn interrupt(cancel: Cancel, reporter: Reporter) -> impl Fn() {
    move || {
        cancel.cancel();
        let _ = reporter.configure(None);
    }
}

impl Reporting {
    pub(super) fn summary(&self) -> Summary {
        Summary(self.reporter.clone())
    }

    pub(super) fn new(reporter: Reporter, receiver: Receiver, slices: &[Slice]) -> Result<Self> {
        if !slices.iter().any(|slice| slice.mode.is_jt9()) {
            return Err("PSK Reporter requires an enabled FT8 or FT4 slice".into());
        }
        Ok(Self { reporter, receiver })
    }

    pub(super) fn start(&self, source: &dyn IqSource, center: i64, cancel: &Cancel) -> Result<()> {
        if !source.is_live()
            || source.is_audio()
            || source.tracks_dial()
            || source.centre_provenance() != CentreProvenance::Verified
            || source.info().rf_center_hz != center
        {
            return Err("PSK Reporter requires verified live tuning".into());
        }
        if !cancel.is_cancelled() {
            self.reporter.configure(Some(self.receiver.clone()))?;
            // Ctrl-C may have revoked the grant just before configure acquired its lock.
            if cancel.is_cancelled() {
                self.reporter.configure(None)?;
            } else {
                self.reporter.set_session_live(true);
            }
        }
        Ok(())
    }
}

impl Drop for Reporting {
    fn drop(&mut self) {
        let _ = self.reporter.configure(None);
        self.reporter.clear_session();
    }
}

pub(super) struct Summary(Reporter);

impl Summary {
    // Keep the primary outcome and final counters on one writer. A stalled
    // terminal must not leave the main thread waiting for the stderr lock.
    pub(super) fn write_to(self, mut out: impl Write + Send + 'static, session: Vec<u8>) {
        let status = self.0.status();
        let line = format!(
            "PSK Reporter: {} sent (UDP), {} unsent, {} duplicates\n",
            status.sent,
            status.dropped + status.expired,
            status.deduplicated
        );
        let (done, wait) = std::sync::mpsc::channel();
        if std::thread::Builder::new()
            .name("spot-summary".into())
            .spawn(move || {
                if out.write_all(&session).is_ok() {
                    let _ = out.write_all(line.as_bytes());
                }
                let _ = done.send(());
            })
            .is_ok()
        {
            let _ = wait.recv_timeout(std::time::Duration::from_millis(250));
        }
    }
}

pub(super) enum Delivery {
    Written,
    Skipped,
}

pub(super) fn run(
    session: Session,
    reporting: Option<Reporting>,
    cancel: &Cancel,
    observer: Option<&mut SpectrumObserver<'_>>,
    mut consume: impl FnMut(&SessionEvent) -> io::Result<Delivery>,
) -> Result<SessionStats> {
    let mut output_error = None;
    let forward = |event| {
        if output_error.is_some() {
            return;
        }
        match consume(&event) {
            Ok(Delivery::Skipped) => return,
            Ok(Delivery::Written) => {}
            Err(error) => {
                // Revoke before joining a capture thread that could still be reading.
                if let Some(reporting) = &reporting {
                    let _ = reporting.reporter.configure(None);
                }
                cancel.cancel();
                output_error = Some(error);
                return;
            }
        }
        if let Some(reporting) = &reporting
            && !cancel.is_cancelled()
            && matches!(
                event,
                SessionEvent::DecodeInEpoch {
                    record: ReceiveRecord::Digital(_),
                    ..
                }
            )
        {
            reporting.reporter.on_event(&event);
        }
    };
    let result = if let Some(reporting) = &reporting {
        session.run_with_slot_epochs_and_spectrum(
            cancel,
            |state| {
                if state.phase == SlicePhase::CaptureEnded {
                    let _ = reporting.reporter.configure(None);
                } else {
                    reporting
                        .reporter
                        .on_event(&SessionEvent::SliceState(state.clone()));
                }
            },
            forward,
            observer,
        )
    } else {
        session.run_events(cancel, forward, observer)
    };
    output_error.map_or(result, |error| Err(error.into()))
}

#[cfg(test)]
mod tests;
