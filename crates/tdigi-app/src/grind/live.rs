//! Supervised sends always pass through the existing one-shot desktop Arm and queue.
use super::*;
use crate::{
    awards::AwardService,
    controller::{Controller, TransmitTarget},
    transmit_session::TxSession,
};
use std::{
    thread,
    time::{Duration, Instant},
};
use tdigi_core::{decoder::Mode, grind::Sequencer, settings::TransmitParity, transmit::text};
use time::OffsetDateTime;

const PRESENCE: Duration = Duration::from_secs(180);
const LEAD: Duration = Duration::from_secs(45);
const STALE: &str = "Confirmation expired. Check the current message.";
const EXPIRED: &str = "Operator check or time limit expired.";

pub(super) struct Guard {
    end: Instant,
    present_until: Instant,
    job_end: Option<Instant>,
    approved: Option<(Instant, bool)>,
    retry: bool,
}

impl Guard {
    fn new(now: Instant, seconds: u32) -> Self {
        Self {
            end: now + Duration::from_secs(seconds.into()),
            present_until: now + PRESENCE,
            job_end: None,
            approved: None,
            retry: false,
        }
    }
    fn check(&self, now: Instant) -> Result<()> {
        if now >= self.end
            || now >= self.present_until
            || self.job_end.is_some_and(|end| now >= end)
        {
            return Err(EXPIRED.into());
        }
        Ok(())
    }
}

// Keep reservations across Stop / Start. A failed or interrupted send still costs a full slot.
// Charge from the end of the possible keying interval to cover every rolling minute.
static DUTY: Mutex<VecDeque<(Instant, u64)>> = Mutex::new(VecDeque::new());
fn reserve(
    charges: &mut VecDeque<(Instant, u64)>,
    now: Instant,
    end: Instant,
    seconds: u64,
) -> bool {
    charges.retain(|(at, _)| now < *at + Duration::from_secs(60));
    if charges.iter().map(|(_, s)| s).sum::<u64>() + seconds > 30 {
        return false;
    }
    charges.push_back((end, seconds));
    true
}

pub(super) fn confirm(
    session: &mut Session,
    id: u64,
    ticket: u64,
    action: &str,
    licensed: bool,
) -> Result<()> {
    let guard = session.live.as_mut().ok_or(STALE)?;
    let panel = &mut session.panel;
    let now = Instant::now();
    guard.check(now)?;
    if !panel.running || panel.id != id || session.cancel.is_cancelled() {
        return Err(STALE.into());
    }
    match action {
        "present" if panel.presence && panel.ticket == ticket => {
            guard.present_until = now + PRESENCE;
            panel.ticket += 1;
            panel.presence = false;
        }
        "arm"
            if panel.ticket == ticket
                && panel.proposal.is_some()
                && licensed
                && !panel.presence
                && guard.approved.is_none() =>
        {
            panel.ticket += 1;
            guard.approved = Some((now, licensed));
        }
        "retry" if panel.retry.is_some() && panel.ticket == ticket => guard.retry = true,
        _ => return Err(STALE.into()),
    }
    Ok(())
}

fn watch_session(
    shared: &Mutex<Session>,
    cancel: &Cancel,
    wait: std::sync::mpsc::Receiver<()>,
    stop: impl FnOnce() -> std::result::Result<(), &'static str>,
) -> Result<()> {
    loop {
        let expired = {
            let mut state = shared.lock().unwrap_or_else(|e| e.into_inner());
            let guard = state.live.as_ref().ok_or(STALE)?;
            let now = Instant::now();
            let expired = guard.check(now).is_err();
            state.panel.presence = now + LEAD >= guard.present_until;
            expired
        };
        if expired || cancel.is_cancelled() {
            cancel.cancel();
            stop()?;
            return if expired { Err(EXPIRED.into()) } else { Ok(()) };
        }
        match wait.recv_timeout(Duration::from_millis(25)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => (),
            Ok(()) => return Ok(()),
            Err(_) => {
                stop()?;
                return Err(text::STOPPED.into());
            }
        }
    }
}

fn record_contact(
    result: std::result::Result<(), crate::controller::CommandError>,
    remember: impl FnOnce() -> Result<()>,
) -> Result<Option<String>> {
    match result {
        Ok(()) => {
            remember()?;
            Ok(None)
        }
        // Optional announcements and uploads run after local storage.
        Err(e) if matches!(e.field, Some("wsjtx_udp" | "qrz")) => {
            remember()?;
            Ok(Some(e.message))
        }
        Err(e) => Err(e.message.into()),
    }
}

fn check_rig(status: &crate::transmit_session::TxStatus, epoch: &str, sending: bool) -> Result<()> {
    if !status.hotkey_ready
        || status.release_unconfirmed
        || status.armed
        || epoch != status.request_epoch
    {
        return Err(text::STOPPED.into());
    }
    if sending && !status.active && status.state != text::COMPLETE {
        return Err(text::FAILED.into());
    }
    if !sending && status.active {
        return Err(text::BUSY.into());
    }
    Ok(())
}

struct Flight {
    plan: Proposal,
    slot: OffsetDateTime,
}

pub(super) fn run(
    app: &AppHandle,
    shared: &Mutex<Session>,
    cancel: &Cancel,
    options: Options,
    revision: u64,
    receiver: u64,
) -> Result<()> {
    options.validate(false)?;
    let tx = app.state::<TxSession>();
    let controller = app.state::<Controller>();
    let awards = app.state::<AwardService>();
    let status = tx.status();
    if !status.hotkey_ready || status.armed || status.active || status.release_unconfirmed {
        return Err(text::ARM_REQUIRED.into());
    }
    let mut epoch = status.request_epoch;
    let mut targets = Vec::new();
    for (enabled, mode) in [(options.ft8, Mode::Ft8), (options.ft4, Mode::Ft4)] {
        if enabled && let Ok(context) = controller.transmit_context(revision, receiver, mode) {
            targets.push(context.target);
        }
    }
    let first = *targets.first().ok_or(text::RECEIVER_UNAVAILABLE)?;
    let initial = controller
        .transmit_context(revision, receiver, first.mode)
        .map_err(|e| e.message)?;
    if !initial.settings.transmit.enabled || initial.target != first {
        return Err(text::NOT_ENABLED_OR_NO_CALL.into());
    }
    let station = &initial.settings.station;
    let (mut history, countries) = {
        let data = awards.inner.lock().unwrap();
        (data.grind_history()?, data.countries.clone())
    };
    history.import_local(&countries)?;
    let mut seq = Sequencer::new(options, &station.call, &station.grid, history)?;
    let start = Instant::now();
    let utc_start = OffsetDateTime::now_utc();
    shared.lock().unwrap().live = Some(Guard::new(start, options.seconds));
    thread::scope(|scope| {
        let (done, wait) = std::sync::mpsc::channel::<()>();
        let watch = scope.spawn(|| watch_session(shared, cancel, wait, || tx.stop()));
        let mut flight: Option<Flight> = None;
        let mut retry_key = None;
        let result = (|| -> Result<()> {
            while !cancel.is_cancelled() && !seq.capped() {
                thread::sleep(Duration::from_millis(150));
                let now = OffsetDateTime::now_utc();
                let elapsed = time::Duration::try_from(start.elapsed())?;
                if (now - utc_start - elapsed).abs() > time::Duration::seconds(1) {
                    return Err("UTC clock changed.".into());
                }
                if initial.receiver_cancel.is_cancelled() {
                    return Err(text::RECEIVER_UNAVAILABLE.into());
                }
                let status = tx.status();
                check_rig(&status, &epoch, flight.is_some())?;
                if let Some(job) = flight.as_ref() {
                    if status.active {
                        continue;
                    }
                    if now < job.slot || cancel.is_cancelled() {
                        return Err(text::FAILED.into());
                    }
                    {
                        let mut state = shared.lock().unwrap();
                        let guard = state.live.as_mut().unwrap();
                        guard.check(Instant::now())?;
                        guard.job_end = None;
                        state.panel.note(format!("TX · {}", job.plan.message));
                    }
                    if let Some(log) = seq.sent(job.slot, job.plan.hz)? {
                        let result = controller.log_qso(log.clone(), false);
                        if let Some(warning) =
                            record_contact(result, || awards.inner.lock().unwrap().log_local(&log))?
                        {
                            shared.lock().unwrap().panel.note(warning);
                        }
                        shared
                            .lock()
                            .unwrap()
                            .panel
                            .note(format!("Logged locally · {}", log.dx_call));
                    }
                    flight = None;
                    shared.lock().unwrap().panel.stats = seq.stats(elapsed);
                    continue;
                }

                let mut rows = Vec::new();
                let mut slices = Vec::new();
                for target in &targets {
                    let (active, signals) = controller.grind_signals(*target);
                    rows.extend(signals);
                    slices.extend(active);
                }
                if slices.is_empty() {
                    return Err(text::RECEIVER_UNAVAILABLE.into());
                }
                let note = seq.scan_live(now, &slices, &rows)?;
                let mut plan = seq.proposal().cloned();
                if let Some(p) = &mut plan {
                    p.hz = initial.settings.transmit.offset_hz.into();
                }
                let approved = {
                    let mut state = shared.lock().unwrap();
                    if let Some(note) = note {
                        state.panel.note(note);
                        if let Some((call, band, mode)) = seq.last_timeout() {
                            retry_key = Some((call.clone(), band, mode));
                            state.panel.retry = Some(call);
                            state.panel.ticket += 1;
                        }
                    }
                    if state.live.as_ref().unwrap().retry {
                        if let Some((call, band, mode)) = retry_key.take() {
                            seq.history.retry(&call, &band, mode);
                        }
                        state.live.as_mut().unwrap().retry = false;
                        state.panel.retry = None;
                    }
                    state.panel.stats = seq.stats(elapsed);
                    if state.panel.proposal != plan {
                        state.live.as_mut().unwrap().approved = None;
                        state.panel.ticket += 1;
                        state.panel.proposal = plan.clone();
                    }
                    std::mem::take(&mut state.live.as_mut().unwrap().approved)
                };
                let Some((approved, licensed)) = approved else {
                    continue;
                };
                let plan = plan.ok_or(STALE)?;
                let target = targets
                    .iter()
                    .find(|t| t.mode == plan.slice.mode && t.dial_hz == plan.slice.dial_hz)
                    .ok_or(STALE)?;
                let (_lock, observed) = tx.request_guard(&epoch)?;
                let context = current(&controller, *target, &plan)?;
                let now = OffsetDateTime::now_utc();
                let slot = plan.next(now)?;
                let delay = Duration::try_from(slot - now)?;
                if delay < Duration::from_secs(1) {
                    shared
                        .lock()
                        .unwrap()
                        .panel
                        .note("Too close to the slot. Arm again for the next one.");
                    continue;
                }
                let charge = if plan.slice.mode == Mode::Ft8 { 15 } else { 8 };
                let at = Instant::now();
                let end = at + delay + Duration::from_millis(charge * 1000 - 500);
                {
                    let mut state = shared.lock().unwrap();
                    let guard = state.live.as_mut().unwrap();
                    guard.check(end)?;
                    if at.duration_since(approved) > Duration::from_secs(2) {
                        return Err(STALE.into());
                    }
                    if cancel.is_cancelled() {
                        return Err(text::STOPPED.into());
                    }
                    if !reserve(&mut DUTY.lock().unwrap(), at, end, charge) {
                        state
                            .panel
                            .note("Duty limit reached. Wait before arming again.");
                        continue;
                    }
                    guard.job_end = Some(end);
                    state.panel.proposal = None;
                    state.panel.ticket += 1;
                }
                tx.arm(&context, licensed, observed)?;
                epoch = (observed + 1).to_string();
                if cancel.is_cancelled() {
                    return Err(text::STOPPED.into());
                }
                tx.queue(Ok(context), &plan.message, observed + 1)?;
                flight = Some(Flight { plan, slot });
            }
            Ok(())
        })();
        if result.is_err() || cancel.is_cancelled() {
            tx.stop()?;
        }
        let _ = done.send(());
        watch.join().map_err(|_| text::FAILED)??;
        result
    })
}

fn current(
    controller: &Controller,
    target: TransmitTarget,
    plan: &Proposal,
) -> Result<crate::controller::TransmitContext> {
    let mut context = controller
        .transmit_context(target.config_revision, target.session_id, target.mode)
        .map_err(|e| e.message)?;
    if context.target != target || context.receiver_cancel.is_cancelled() {
        return Err(text::RECEIVER_UNAVAILABLE.into());
    }
    context.settings.transmit.parity = if plan.odd {
        TransmitParity::Odd
    } else {
        TransmitParity::Even
    };
    Ok(context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tdigi_core::radio::{interfaces::PttControl, loopback::LoopbackTx};

    #[test]
    fn local_log_failure_does_not_mark_worked_but_reporting_errors_preserve_credit() {
        for field in ["qso", "wsjtx_udp", "qrz"] {
            let mut remembered = false;
            let error = crate::controller::CommandError::new("Config", "test failure", Some(field));
            let result = record_contact(Err(error), || {
                remembered = true;
                Ok(())
            });
            if field == "qso" {
                assert!(result.is_err());
                assert!(!remembered);
            } else {
                assert_eq!(result.unwrap().as_deref(), Some("test failure"));
                assert!(remembered);
            }
        }
    }

    fn session(now: Instant) -> Session {
        Session {
            live: Some(Guard::new(now, 900)),
            panel: Panel {
                running: true,
                id: 7,
                ticket: 1,
                proposal: Some(Proposal {
                    slice: tdigi_core::grind::Slice {
                        name: "sim".into(),
                        mode: Mode::Ft8,
                        dial_hz: 14_074_000,
                    },
                    hz: 1200,
                    odd: true,
                    message: "K1ABC K0EDL OJ11".into(),
                }),
                ..Panel::default()
            },
            cancel: Cancel::new(),
        }
    }

    #[test]
    fn stop_presence_and_time_deadlines_release_keyed_loopback_even_if_worker_is_stalled() {
        for reason in ["operator", "presence", "time", "job"] {
            let now = Instant::now();
            let mut state = session(now);
            let guard = state.live.as_mut().unwrap();
            match reason {
                "operator" => state.cancel.cancel(),
                "presence" => guard.present_until = now,
                "time" => guard.end = now,
                "job" => guard.job_end = Some(now),
                _ => unreachable!(),
            }
            let radio = LoopbackTx::default();
            let ptt = radio.ptt();
            ptt.key(ptt.prepare_key().unwrap(), now + Duration::from_secs(5))
                .unwrap();
            assert!(radio.is_keyed());
            let cancel = state.cancel.clone();
            let (_keep, wait) = std::sync::mpsc::channel();
            let result = watch_session(&Mutex::new(state), &cancel, wait, || {
                ptt.release(Instant::now() + Duration::from_secs(1))
                    .map_err(|_| "PTT release failed")
            });
            assert_eq!(result.is_ok(), reason == "operator");
            assert!(cancel.is_cancelled());
            assert!(!radio.is_keyed());
        }
    }

    #[test]
    fn presence_expiry_cannot_be_revived_and_licence_is_single_use() {
        let at = Instant::now();
        let mut s = session(at);
        assert!(confirm(&mut s, 7, 1, "arm", false).is_err());
        assert!(confirm(&mut s, 6, 1, "arm", true).is_err());
        assert!(confirm(&mut s, 7, 2, "arm", true).is_err());
        confirm(&mut s, 7, 1, "arm", true).unwrap();
        assert!(s.live.as_mut().unwrap().approved.take().is_some());
        assert!(confirm(&mut s, 7, 1, "arm", true).is_err());
        s.panel.presence = true;
        s.live.as_mut().unwrap().present_until = at + Duration::from_secs(20);
        confirm(&mut s, 7, 2, "present", false).unwrap();
        assert!(
            s.live
                .as_ref()
                .unwrap()
                .check(at + Duration::from_secs(179))
                .is_ok()
        );
        s.panel.presence = true;
        s.live.as_mut().unwrap().present_until = Instant::now();
        assert!(confirm(&mut s, 7, 3, "present", false).is_err());
        assert!(confirm(&mut s, 7, 3, "arm", true).is_err());
    }

    #[test]
    fn rolling_duty_reservations_include_stopped_jobs() {
        let now = Instant::now();
        let end = now + Duration::from_secs(15);
        let mut duty = VecDeque::new();
        assert!(reserve(&mut duty, now, end, 15));
        assert!(reserve(&mut duty, now, end, 15));
        assert!(!reserve(&mut duty, end + Duration::from_secs(59), end, 8));
        assert!(reserve(
            &mut duty,
            end + Duration::from_secs(60),
            end + Duration::from_secs(90),
            8
        ));
    }

    #[test]
    fn rig_fault_stale_receiver_and_missing_stop_shortcut_refuse_success() {
        let tx = TxSession::default();
        let mut status = tx.status();
        let epoch = status.request_epoch.clone();
        assert!(check_rig(&status, &epoch, false).is_err());
        status.hotkey_ready = true;
        status.state = text::FAILED;
        assert!(check_rig(&status, &epoch, true).is_err());
        status.state = text::COMPLETE;
        check_rig(&status, &epoch, true).unwrap();
        assert!(check_rig(&status, "old", true).is_err());
        status.release_unconfirmed = true;
        assert!(check_rig(&status, &epoch, true).is_err());
    }
}
