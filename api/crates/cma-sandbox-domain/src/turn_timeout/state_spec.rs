verus! {

pub open spec fn timeout_armed_rule(disposition: TimeoutDisposition, armed: bool) -> bool {
    armed == (disposition is Armed)
}

pub open spec fn timeout_open_rule(disposition: TimeoutDisposition, open: bool) -> bool {
    open == !(disposition is Terminal || disposition is Superseded)
}

pub open spec fn timeout_dispatch_rule(
    disposition: TimeoutDisposition, operations: Option<usize>, blocked: bool,
) -> bool {
    let retained = operations is Some && operations->0 > 0;
    blocked == (disposition is Terminal || (disposition is Superseded && retained))
}

pub open spec fn awaited_approval_rule(
    disposition: TimeoutDisposition, open_wait: Option<bool>, awaited: bool,
) -> bool {
    awaited == ((disposition is Armed || disposition is Dormant) && open_wait == Some(true))
}

pub open spec fn admitted_timeout_rule(
    cause: TurnTimeoutCause, waiting: i64, deadline: i64, state: TimeoutState,
) -> bool {
    state == TimeoutState {
        cause, revision: 1, waiting_since_ms: waiting, deadline_at_ms: deadline,
        observed_at_ms: waiting, disposition: TimeoutDisposition::Armed,
    }
}

pub open spec fn admitted_approval_rule(now: i64, state: TimeoutState) -> bool {
    state == TimeoutState {
        cause: TurnTimeoutCause::ApprovalBudget, revision: 1, waiting_since_ms: now,
        deadline_at_ms: now, observed_at_ms: now, disposition: TimeoutDisposition::Dormant,
    }
}

pub open spec fn approval_window_rule(state: TimeoutState, window: ApprovalWindow, valid: bool) -> bool {
    let open = state.disposition is Armed || state.disposition is Dormant;
    valid == (!(state.cause is ServiceDeadline) && (state.cause is ApprovalBudget ==> {
        &&& window.since_ms is Some ==> window.since_ms->0 == state.waiting_since_ms
        &&& window.deadline_ms is Some ==> window.deadline_ms->0 == state.deadline_at_ms
        &&& open ==> (state.disposition is Armed <==> window.deadline_ms is Some)
    }))
}

pub open spec fn timeout_state_rule(
    state: TimeoutState, version: u32, uuid_action: bool, window: Option<ApprovalWindow>, valid: bool,
) -> bool {
    valid == {
        &&& version == 1
        &&& uuid_action
        &&& 0 < state.revision < 0x20_0000_0000_0000
        &&& 0 <= state.waiting_since_ms <= state.deadline_at_ms
        &&& state.waiting_since_ms <= state.observed_at_ms
        &&& window is Some ==> approval_window_rule(state, window->0, true)
        &&& window is None ==> state.cause is ServiceDeadline && !(state.disposition is Dormant)
        &&& match state.disposition {
            TimeoutDisposition::Terminal { committed_at_ms, .. } =>
                state.deadline_at_ms <= committed_at_ms && committed_at_ms == state.observed_at_ms,
            _ => true,
        }
    }
}

pub open spec fn expired_timeout_rule(
    state: TimeoutState, expected: u64, now: i64, next: Result<TimeoutState, TurnTimeoutError>,
) -> bool {
    let observed = if now > state.observed_at_ms { now } else { state.observed_at_ms };
    match next {
        Ok(next) => {
            &&& expected == state.revision && state.disposition is Armed
            &&& observed >= state.deadline_at_ms
            &&& next.revision == state.revision + 1
            &&& next == TimeoutState {
                revision: next.revision, observed_at_ms: observed,
                disposition: TimeoutDisposition::Terminal {
                    committed_at_ms: observed, effect: TimeoutEffectState::Unknown,
                },
                ..state
            }
        },
        Err(TurnTimeoutError::Conflict) => expected != state.revision || !(state.disposition is Armed),
        Err(TurnTimeoutError::NotDue) => expected == state.revision && state.disposition is Armed
            && observed < state.deadline_at_ms,
        Err(TurnTimeoutError::Invalid) => expected == state.revision && state.disposition is Armed
            && observed >= state.deadline_at_ms && state.revision == u64::MAX,
    }
}

pub open spec fn superseded_timeout_rule(
    state: TimeoutState, expected: u64, next: Result<TimeoutState, TurnTimeoutError>,
) -> bool {
    let allowed = expected == state.revision
        && (state.disposition is Armed || state.disposition is Dormant);
    match next {
        Ok(next) => allowed && next.revision == state.revision + 1 && next == TimeoutState {
            revision: next.revision, disposition: TimeoutDisposition::Superseded, ..state
        },
        Err(TurnTimeoutError::Conflict) => !allowed,
        Err(TurnTimeoutError::Invalid) => allowed && state.revision == u64::MAX,
        Err(TurnTimeoutError::NotDue) => false,
    }
}

pub open spec fn approval_custody_rule<Budget>(
    state: TimeoutState, expected: u64, approval: Option<Budget>, budget: Result<Budget, TurnTimeoutError>,
) -> bool {
    let allowed = expected == state.revision && state.cause is ApprovalBudget
        && (state.disposition is Armed || state.disposition is Dormant);
    if allowed && approval is Some {
        budget == Ok::<Budget, TurnTimeoutError>(approval->0)
    } else {
        budget == Err::<Budget, TurnTimeoutError>(TurnTimeoutError::Conflict)
    }
}

pub open spec fn approval_change_rule(
    state: TimeoutState, same_budget: bool, window: ApprovalWindow, now: i64,
    next: Result<TimeoutState, TurnTimeoutError>,
) -> bool {
    if same_budget && now <= state.observed_at_ms {
        next == Ok::<TimeoutState, TurnTimeoutError>(state)
    } else if state.revision == u64::MAX {
        next == Err::<TimeoutState, TurnTimeoutError>(TurnTimeoutError::Invalid)
    } else {
        next is Ok && {
            let next = next->Ok_0;
            &&& next.cause == state.cause
            &&& next.revision == state.revision + 1
            &&& next.observed_at_ms == if now > state.observed_at_ms { now } else { state.observed_at_ms }
            &&& next.waiting_since_ms == if window.since_ms is Some { window.since_ms->0 } else { state.waiting_since_ms }
            &&& next.deadline_at_ms == if window.deadline_ms is Some { window.deadline_ms->0 } else { state.deadline_at_ms }
            &&& if window.deadline_ms is Some { next.disposition is Armed } else { next.disposition is Dormant }
        }
    }
}

pub open spec fn approval_resolution_rule(
    state: TimeoutState, resolution: ApprovalResolution, next: TimeoutState,
) -> bool {
    if resolution is Approved {
        next == state
    } else {
        &&& next == TimeoutState {
            cause: next.cause, deadline_at_ms: state.observed_at_ms,
            disposition: TimeoutDisposition::Armed, ..state
        }
        &&& resolution is Denied ==> next.cause is ApprovalDenied
        &&& resolution is Expired ==> next.cause is ApprovalExpired
        &&& resolution is Disconnected ==> next.cause is ApprovalDisconnected
    }
}

pub open spec fn timeout_failure_rule(cause: TurnTimeoutCause, failure: (&str, &str)) -> bool {
    match cause {
        TurnTimeoutCause::ServiceDeadline => failure.0@ == "agent_turn_timeout"@ && failure.1@ == "The server ended this turn because its time limit was reached. Earlier work may have completed. Review the conversation before sending a new message; this turn will not be replayed automatically."@,
        TurnTimeoutCause::ApprovalBudget => failure.0@ == "approval_timeout"@ && failure.1@ == "The turn ended because its confirmed approval wait exceeded the allowed time. Earlier work may have completed. Execution cleanup is still required before continuing."@,
        TurnTimeoutCause::ApprovalDenied => failure.0@ == "approval_denied"@ && failure.1@ == "The required approval was denied. This turn has ended and will not be replayed automatically."@,
        TurnTimeoutCause::ApprovalExpired => failure.0@ == "approval_expired"@ && failure.1@ == "The required approval expired. This turn has ended and will not be replayed automatically."@,
        TurnTimeoutCause::ApprovalDisconnected => failure.0@ == "approval_wait_disconnected"@ && failure.1@ == "The approval wait ended without a resumable operation. This turn has ended and will not be replayed automatically."@,
    }
}

}
