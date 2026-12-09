//! Lifecycle rules for transmit coordination. Hardware operations belong to the coordinator.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    Watchdog,
    Transport,
    Audio,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AfterRelease {
    Ready,
    Disabled,
    Fault(Fault),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Disabled,
    Ready,
    Scheduled,
    Keying,
    Transmitting,
    Releasing(AfterRelease),
    Fault { reason: Fault, output_stopped: bool },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Enable { callsign: &'a str },
    Schedule,
    BeginKey,
    Keyed,
    AudioFinished,
    Stop,
    Failure(Fault),
    Released,
    ReleaseFailed,
    Reset,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IllegalTransition;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Machine {
    state: State,
}

impl Default for Machine {
    fn default() -> Self {
        Self {
            state: State::Disabled,
        }
    }
}

impl Machine {
    pub fn state(&self) -> State {
        self.state
    }

    pub fn transition(&mut self, event: Event<'_>) -> Result<State, IllegalTransition> {
        use AfterRelease as Next;
        use Event as E;
        use State as S;
        let state = match (self.state, event) {
            (S::Disabled, E::Enable { callsign }) if !callsign.trim().is_empty() => S::Ready,
            (S::Ready, E::Schedule) => S::Scheduled,
            (S::Scheduled, E::BeginKey) => S::Keying,
            (S::Keying, E::Keyed) => S::Transmitting,
            (S::Transmitting, E::AudioFinished) => S::Releasing(Next::Ready),
            (S::Releasing(next), E::Released) => match next {
                Next::Ready => S::Ready,
                Next::Disabled => S::Disabled,
                Next::Fault(reason) => S::Fault {
                    reason,
                    output_stopped: true,
                },
            },
            (S::Releasing(next), E::ReleaseFailed) => S::Fault {
                reason: match next {
                    Next::Fault(reason) => reason,
                    _ => Fault::Transport,
                },
                output_stopped: false,
            },
            (
                S::Fault {
                    output_stopped: true,
                    ..
                },
                E::Reset,
            ) => S::Disabled,
            (S::Fault { reason, .. } | S::Releasing(Next::Fault(reason)), E::Stop) => {
                S::Releasing(Next::Fault(reason))
            }
            (_, E::Stop) => S::Releasing(Next::Disabled),
            (_, E::Failure(reason)) => S::Releasing(Next::Fault(reason)),
            _ => return Err(IllegalTransition),
        };
        self.state = state;
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_manual_transmission_releases_before_ready() {
        let mut machine = Machine::default();
        assert_eq!(
            machine.transition(Event::Enable { callsign: "K0EDL" }),
            Ok(State::Ready)
        );
        assert_eq!(machine.transition(Event::Schedule), Ok(State::Scheduled));
        assert_eq!(machine.transition(Event::BeginKey), Ok(State::Keying));
        assert_eq!(machine.transition(Event::Keyed), Ok(State::Transmitting));
        assert_eq!(
            machine.transition(Event::AudioFinished),
            Ok(State::Releasing(AfterRelease::Ready))
        );
        assert!(machine.transition(Event::Schedule).is_err());
        assert_eq!(machine.transition(Event::Released), Ok(State::Ready));
    }

    #[test]
    fn stop_rejects_late_key_and_requires_reenable() {
        let mut machine = Machine::default();
        assert!(
            machine
                .transition(Event::Enable { callsign: "  " })
                .is_err()
        );
        assert!(machine.transition(Event::Schedule).is_err());
        machine
            .transition(Event::Enable { callsign: "K0EDL" })
            .unwrap();
        machine.transition(Event::Schedule).unwrap();
        machine.transition(Event::BeginKey).unwrap();
        assert_eq!(
            machine.transition(Event::Stop),
            Ok(State::Releasing(AfterRelease::Disabled))
        );
        assert!(machine.transition(Event::Keyed).is_err());
        assert_eq!(machine.transition(Event::Released), Ok(State::Disabled));
        assert!(machine.transition(Event::BeginKey).is_err());
    }

    #[test]
    fn failure_and_unconfirmed_release_cannot_be_reset_or_transmit() {
        for reason in [Fault::Watchdog, Fault::Transport, Fault::Audio] {
            let mut machine = Machine::default();
            machine
                .transition(Event::Enable { callsign: "K0EDL" })
                .unwrap();
            machine.transition(Event::Schedule).unwrap();
            machine.transition(Event::BeginKey).unwrap();
            machine.transition(Event::Keyed).unwrap();
            assert_eq!(
                machine.transition(Event::Failure(reason)),
                Ok(State::Releasing(AfterRelease::Fault(reason)))
            );
            assert_eq!(
                machine.transition(Event::ReleaseFailed),
                Ok(State::Fault {
                    reason,
                    output_stopped: false
                })
            );
            assert!(machine.transition(Event::Reset).is_err());
            assert!(machine.transition(Event::Schedule).is_err());
            machine.transition(Event::Stop).unwrap();
            assert_eq!(
                machine.transition(Event::Released),
                Ok(State::Fault {
                    reason,
                    output_stopped: true
                })
            );
            assert_eq!(machine.transition(Event::Reset), Ok(State::Disabled));
        }
    }

    #[test]
    fn successful_error_release_still_requires_reset_and_enable() {
        let mut machine = Machine::default();
        machine.transition(Event::Failure(Fault::Watchdog)).unwrap();
        assert_eq!(
            machine.transition(Event::Released),
            Ok(State::Fault {
                reason: Fault::Watchdog,
                output_stopped: true
            })
        );
        assert!(
            machine
                .transition(Event::Enable { callsign: "K0EDL" })
                .is_err()
        );
        assert_eq!(machine.transition(Event::Reset), Ok(State::Disabled));
        assert!(machine.transition(Event::Schedule).is_err());
    }

    #[test]
    fn randomized_events_never_bypass_key_or_release() {
        let events = [
            Event::Enable { callsign: "K0EDL" },
            Event::Enable { callsign: "" },
            Event::Schedule,
            Event::BeginKey,
            Event::Keyed,
            Event::AudioFinished,
            Event::Stop,
            Event::Failure(Fault::Watchdog),
            Event::Failure(Fault::Audio),
            Event::Released,
            Event::ReleaseFailed,
            Event::Reset,
        ];
        let mut seed = 42_u64;
        let mut machine = Machine::default();
        for _ in 0..100_000 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let event = events[(seed >> 32) as usize % events.len()];
            let before = machine.state();
            let result = machine.transition(event);
            if result.is_err() {
                assert_eq!(machine.state(), before);
            }
            if machine.state() == State::Transmitting && before != State::Transmitting {
                assert_eq!((before, event), (State::Keying, Event::Keyed));
            }
            if before == State::Releasing(AfterRelease::Ready) && machine.state() == State::Ready {
                assert_eq!(event, Event::Released);
            }
            if matches!(
                before,
                State::Fault {
                    output_stopped: false,
                    ..
                }
            ) && event == Event::Reset
            {
                assert!(result.is_err());
            }
        }
    }
}
