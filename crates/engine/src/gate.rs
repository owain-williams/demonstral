//! The live side of a recording: what is accepted right now, and how long it has run.

use std::fmt;

use crate::{InvalidTransition, SessionAction, SessionState};

/// One unbroken stretch of recording. Whatever observes the user takes this before it
/// starts looking, and hands it back with the result, so that a result arriving after
/// recording was paused is recognised even if recording has resumed since.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Interval(u64);

/// Decides what a recording accepts. It holds no captured data and touches no disk, so a
/// pause or stop takes effect in the call that asks for it.
///
/// Times are milliseconds since the recording started.
#[derive(Debug)]
pub struct Gate {
    state: SessionState,
    interval: Interval,
    /// When the state last changed.
    changed_at: u64,
    /// Time spent recording before `changed_at`.
    active_before: u64,
}

impl Gate {
    /// A recording that has just started.
    pub fn open() -> Self {
        Self {
            state: SessionState::Recording,
            interval: Interval(0),
            changed_at: 0,
            active_before: 0,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    /// The current stretch of recording. `None` when nothing may be observed.
    pub fn interval(&self) -> Option<Interval> {
        (self.state == SessionState::Recording).then_some(self.interval)
    }

    /// Rejects anything observed in a stretch that has ended.
    pub fn admit(&self, during: Interval) -> Result<(), NotRecording> {
        if self.interval() == Some(during) {
            Ok(())
        } else {
            Err(NotRecording)
        }
    }

    /// Changes the state and returns when that happened, which is never before the
    /// previous change. An action that is not allowed changes nothing.
    pub fn apply(&mut self, action: SessionAction, at_ms: u64) -> Result<u64, InvalidTransition> {
        let next = self.state.after(action)?;
        let at_ms = at_ms.max(self.changed_at);
        self.active_before = self.active_ms(at_ms);
        if self.state == SessionState::Recording {
            self.interval.0 += 1;
        }
        // Saving the last material after Stop is not part of the recording.
        if self.state != SessionState::Stopping {
            self.changed_at = at_ms;
        }
        self.state = next;
        Ok(at_ms)
    }

    /// Time since the start, including pauses. Stands still once recording has stopped.
    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        match self.state {
            SessionState::Recording | SessionState::Paused(_) => now_ms.max(self.changed_at),
            _ => self.changed_at,
        }
    }

    /// Time spent recording, without pauses.
    pub fn active_ms(&self, now_ms: u64) -> u64 {
        match self.state {
            SessionState::Recording => self.active_before + now_ms.saturating_sub(self.changed_at),
            _ => self.active_before,
        }
    }
}

/// It was observed while recording was paused or stopped, or before such a break.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotRecording;

impl fmt::Display for NotRecording {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not recording when this was observed")
    }
}

impl std::error::Error for NotRecording {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SuspendReason;
    use SessionAction as A;

    #[test]
    fn nothing_is_admitted_once_recording_breaks_off() {
        for action in [A::Pause, A::Suspend(SuspendReason::SecureField), A::Stop] {
            let mut gate = Gate::open();
            let before = gate.interval().unwrap();
            assert_eq!(gate.admit(before), Ok(()));
            gate.apply(action, 10).unwrap();
            assert_eq!(gate.interval(), None);
            assert_eq!(gate.admit(before), Err(NotRecording), "{action:?}");
        }
    }

    #[test]
    fn a_result_from_before_a_pause_is_still_late_after_resuming() {
        let mut gate = Gate::open();
        let before = gate.interval().unwrap();
        gate.apply(A::Pause, 10).unwrap();
        gate.apply(A::Resume, 20).unwrap();
        assert_eq!(gate.admit(before), Err(NotRecording));
        assert_eq!(gate.admit(gate.interval().unwrap()), Ok(()));
    }

    #[test]
    fn active_time_stops_during_a_pause_and_elapsed_time_does_not() {
        let mut gate = Gate::open();
        let times = |gate: &Gate, now| (gate.elapsed_ms(now), gate.active_ms(now));
        assert_eq!(times(&gate, 1000), (1000, 1000));
        gate.apply(A::Pause, 1000).unwrap();
        assert_eq!(times(&gate, 5000), (5000, 1000));
        gate.apply(A::Resume, 6000).unwrap();
        assert_eq!(times(&gate, 6500), (6500, 1500));
        gate.apply(A::Stop, 7000).unwrap();
        gate.apply(A::FinishStopping, 7100).unwrap();
        assert_eq!(times(&gate, 9000), (7000, 2000));
    }

    #[test]
    fn a_rejected_action_changes_nothing() {
        let mut gate = Gate::open();
        let interval = gate.interval();
        assert!(gate.apply(A::Resume, 50).is_err());
        assert_eq!(gate.interval(), interval);
        assert_eq!(gate.active_ms(60), 60);
    }

    #[test]
    fn changes_never_go_back_in_time() {
        let mut gate = Gate::open();
        gate.apply(A::Pause, 100).unwrap();
        assert_eq!(gate.apply(A::Resume, 90), Ok(100));
    }
}
