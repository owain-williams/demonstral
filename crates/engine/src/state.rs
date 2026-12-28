//! The session state machine.

use std::fmt;

use demonstral_policy::SuspendReason;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionState {
    /// Created, but recording is not set up yet.
    Draft,
    /// Everything needed to start recording is in place.
    Ready,
    Recording,
    Paused(PauseReason),
    /// Capture has ended and the last material is being saved.
    Stopping,
    Review,
    /// Exported since the last edit.
    Completed,
    /// Recording ended unexpectedly. What was saved can be reviewed and exported, but
    /// recording cannot continue.
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseReason {
    /// The user pressed Pause.
    Manual,
    /// Demonstral stopped capturing by itself.
    Suspended(SuspendReason),
}

/// Why a recording ended unexpectedly.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Interruption {
    /// Demonstral quit or crashed without stopping the recording.
    UnexpectedExit,
    /// The recording could not be saved, for example because the disk was full.
    StorageFailure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SessionAction {
    MakeReady,
    /// A prerequisite for recording was lost before it started.
    BackToDraft,
    Start,
    Pause,
    Suspend(SuspendReason),
    Resume,
    Stop,
    FinishStopping,
    Interrupt(Interruption),
    /// A bundle was exported successfully.
    Export,
    /// An exported session was changed.
    Edit,
}

impl SessionState {
    /// The state after `action`, or an error if it is not allowed now.
    pub fn after(self, action: SessionAction) -> Result<Self, InvalidTransition> {
        use SessionAction as A;
        use SessionState as S;
        Ok(match (self, action) {
            (S::Draft, A::MakeReady) => S::Ready,
            (S::Ready, A::BackToDraft) => S::Draft,
            (S::Ready, A::Start) | (S::Paused(_), A::Resume) => S::Recording,
            (S::Recording, A::Pause) => S::Paused(PauseReason::Manual),
            (S::Recording, A::Suspend(reason)) => S::Paused(PauseReason::Suspended(reason)),
            // Until the user is back, they can still decide to pause, and something worse can
            // still turn up. Either way recording no longer resumes by itself.
            (S::Paused(PauseReason::Suspended(now)), A::Pause) if now.resumes_by_itself() => {
                S::Paused(PauseReason::Manual)
            }
            (S::Paused(PauseReason::Suspended(now)), A::Suspend(reason))
                if now.resumes_by_itself() && !reason.resumes_by_itself() =>
            {
                S::Paused(PauseReason::Suspended(reason))
            }
            (S::Recording | S::Paused(_), A::Stop) => S::Stopping,
            (S::Stopping, A::FinishStopping) => S::Review,
            (S::Recording | S::Paused(_) | S::Stopping, A::Interrupt(_)) => S::Interrupted,
            (S::Review | S::Interrupted, A::Export) => S::Completed,
            (S::Completed, A::Edit) => S::Review,
            (from, action) => return Err(InvalidTransition { from, action }),
        })
    }

    /// What a recording must do by itself now that `risk` is the reason not to capture, or
    /// that there is none. A manual pause is always left alone.
    pub fn response_to(self, risk: Option<SuspendReason>) -> Option<SessionAction> {
        match (self, risk) {
            (Self::Recording, Some(reason)) => Some(SessionAction::Suspend(reason)),
            (Self::Paused(PauseReason::Suspended(now)), _) if now.resumes_by_itself() => match risk
            {
                None => Some(SessionAction::Resume),
                Some(reason) if !reason.resumes_by_itself() => Some(SessionAction::Suspend(reason)),
                Some(_) => None,
            },
            _ => None,
        }
    }

    /// Whether a recording is in progress, including while it is paused.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Recording | Self::Paused(_) | Self::Stopping)
    }
}

/// The action is not allowed in the session's current state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidTransition {
    pub from: SessionState,
    pub action: SessionAction,
}

impl fmt::Display for InvalidTransition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} is not allowed while the session is {:?}",
            self.action, self.from
        )
    }
}

impl std::error::Error for InvalidTransition {}

#[cfg(test)]
mod tests {
    use super::*;
    use SessionAction as A;
    use SessionState as S;

    const SUSPENDED: S = S::Paused(PauseReason::Suspended(SuspendReason::OutsideScope));
    const PAUSED: S = S::Paused(PauseReason::Manual);
    const LOCKED: S = S::Paused(PauseReason::Suspended(SuspendReason::SecureField));
    const STATES: [S; 10] = [
        S::Draft,
        S::Ready,
        S::Recording,
        PAUSED,
        SUSPENDED,
        LOCKED,
        S::Stopping,
        S::Review,
        S::Completed,
        S::Interrupted,
    ];
    const CRASH: A = A::Interrupt(Interruption::UnexpectedExit);
    const SUSPEND: A = A::Suspend(SuspendReason::OutsideScope);
    const LOCK: A = A::Suspend(SuspendReason::SecureField);
    const ACTIONS: [A; 12] = [
        A::MakeReady,
        A::BackToDraft,
        A::Start,
        A::Pause,
        SUSPEND,
        LOCK,
        A::Resume,
        A::Stop,
        A::FinishStopping,
        CRASH,
        A::Export,
        A::Edit,
    ];
    /// Every allowed transition. Anything else must be rejected.
    const ALLOWED: [(S, A, S); 24] = [
        (S::Draft, A::MakeReady, S::Ready),
        (S::Ready, A::BackToDraft, S::Draft),
        (S::Ready, A::Start, S::Recording),
        (S::Recording, A::Pause, PAUSED),
        (S::Recording, SUSPEND, SUSPENDED),
        (S::Recording, LOCK, LOCKED),
        (S::Recording, A::Stop, S::Stopping),
        (S::Recording, CRASH, S::Interrupted),
        (PAUSED, A::Resume, S::Recording),
        (PAUSED, A::Stop, S::Stopping),
        (PAUSED, CRASH, S::Interrupted),
        (SUSPENDED, A::Pause, PAUSED),
        (SUSPENDED, LOCK, LOCKED),
        (SUSPENDED, A::Resume, S::Recording),
        (SUSPENDED, A::Stop, S::Stopping),
        (SUSPENDED, CRASH, S::Interrupted),
        (LOCKED, A::Resume, S::Recording),
        (LOCKED, A::Stop, S::Stopping),
        (LOCKED, CRASH, S::Interrupted),
        (S::Stopping, A::FinishStopping, S::Review),
        (S::Stopping, CRASH, S::Interrupted),
        (S::Review, A::Export, S::Completed),
        (S::Interrupted, A::Export, S::Completed),
        (S::Completed, A::Edit, S::Review),
    ];

    #[test]
    fn only_the_listed_transitions_are_allowed() {
        for from in STATES {
            for action in ACTIONS {
                let expected = ALLOWED
                    .iter()
                    .find(|(state, allowed, _)| (*state, *allowed) == (from, action))
                    .map(|(_, _, to)| *to)
                    .ok_or(InvalidTransition { from, action });
                assert_eq!(from.after(action), expected, "{from:?} + {action:?}");
            }
        }
    }

    #[test]
    fn only_leaving_the_selected_windows_ends_by_itself() {
        let away = Some(SuspendReason::UnknownWindow);
        let secure = Some(SuspendReason::SecureField);
        for (state, risk, response) in [
            (S::Recording, None, None),
            (
                S::Recording,
                away,
                Some(A::Suspend(SuspendReason::UnknownWindow)),
            ),
            (S::Recording, secure, Some(LOCK)),
            (SUSPENDED, None, Some(A::Resume)),
            (SUSPENDED, away, None),
            (SUSPENDED, secure, Some(LOCK)),
        ] {
            assert_eq!(state.response_to(risk), response, "{state:?} + {risk:?}");
        }
        for state in STATES {
            if ![S::Recording, SUSPENDED].contains(&state) {
                for risk in [None, away, secure] {
                    assert_eq!(state.response_to(risk), None, "{state:?} + {risk:?}");
                }
            }
        }
    }

    #[test]
    fn an_interrupted_recording_can_never_continue() {
        let mut reachable = vec![S::Interrupted];
        let mut next = 0;
        while next < reachable.len() {
            for action in ACTIONS {
                if let Ok(state) = reachable[next].after(action)
                    && !reachable.contains(&state)
                {
                    reachable.push(state);
                }
            }
            next += 1;
        }
        assert_eq!(reachable, [S::Interrupted, S::Completed, S::Review]);
    }
}
