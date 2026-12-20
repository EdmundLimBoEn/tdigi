use std::io::{self, Write};
use tdigi_core::{
    Cancel, Result, Session, SessionStats,
    config::Slice,
    radio::CentreProvenance,
    reporter::{Receiver, Reporter},
    session::{Diagnostic, ReceiveRecord, SessionEvent, SlicePhase},
    source::IqSource,
};

pub(super) struct Reporting {
    reporter: Reporter,
    receiver: Receiver,
}

pub(super) fn interrupt(cancel: Cancel, reporting: Option<&Reporting>) -> impl Fn() + use<> {
    let reporter = reporting.map(|r| r.reporter.clone());
    move || {
        cancel.cancel();
        if let Some(reporter) = &reporter {
            let _ = reporter.configure(None);
        }
    }
}

impl Reporting {
    pub(super) fn new(reporter: Reporter, receiver: Receiver, slices: &[Slice]) -> Result<Self> {
        if !slices.iter().any(|slice| slice.mode.is_jt9()) {
            return Err("PSK Reporter requires an enabled FT8 or FT4 slice".into());
        }
        Ok(Self { reporter, receiver })
    }

    pub(super) fn start(&self, source: &dyn IqSource, center: i64, cancel: &Cancel) -> Result<()> {
        if !source.is_live()
            || source.centre_provenance() != CentreProvenance::Verified
            || source.info().rf_center_hz != center
        {
            return Err("PSK Reporter requires verified live frequency readback".into());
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
        let status = self.reporter.status();
        let _ = writeln!(
            io::stderr(),
            "PSK Reporter: {} sent (UDP), {} unsent, {} duplicates",
            status.sent,
            status.dropped + status.expired,
            status.deduplicated
        );
    }
}

pub(super) fn run(
    session: Session,
    reporting: Option<Reporting>,
    cancel: &Cancel,
    mut consume: impl FnMut(&ReceiveRecord) -> io::Result<()>,
    mut diagnostic: impl FnMut(Diagnostic) -> io::Result<()>,
) -> Result<SessionStats> {
    let mut output_error = None;
    let forward = |event| {
        if output_error.is_some() {
            return;
        }
        let result = match event {
            SessionEvent::Decode(ref record) | SessionEvent::DecodeInEpoch { ref record, .. } => {
                let result = consume(record);
                if result.is_ok()
                    && let Some(reporting) = &reporting
                    && matches!(event, SessionEvent::DecodeInEpoch { .. })
                {
                    reporting.reporter.on_event(&event);
                }
                result
            }
            SessionEvent::Diagnostic(message) => diagnostic(message),
            _ => return,
        };
        if let Err(error) = result {
            // Revoke before joining a capture thread that could still be reading.
            if let Some(reporting) = &reporting {
                let _ = reporting.reporter.configure(None);
            }
            cancel.cancel();
            output_error = Some(error);
        }
    };
    let result = if let Some(reporting) = &reporting {
        session.run_with_slot_epochs(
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
        )
    } else {
        session.run_events(cancel, forward, None)
    };
    output_error.map_or(result, |error| Err(error.into()))
}

#[cfg(test)]
mod tests;
