use super::{
    provenance::{HeartbeatMark, TrustedRetryExpiry},
    remaining_ns, RetirementIntent,
};
use crate::ownership::{
    authority_signal_action, AuthorityObservation, AuthorityRetirementState, AuthoritySignal,
    AuthoritySignalAction,
};
use tokio::time::Instant;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("validity_spec.rs");

/// Process-local validity of an Agent authority. The watch owner supplies the clock sample.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validity<Deadline = Instant> {
    Live {
        until: Deadline,
        heartbeat_mark: Option<HeartbeatMark<Deadline>>,
    },
    ReceiverCancelled {
        previous_until: Deadline,
        source: &'static str,
    },
    Expired {
        previous_until: Deadline,
        mark: Option<HeartbeatMark<Deadline>>,
    },
    Retiring {
        intent: RetirementIntent,
    },
    RetryExpired {
        proof: TrustedRetryExpiry<Deadline>,
    },
    Unpublished,
    Revoked(&'static str),
}

impl Validity {
    // formal: core — Observe the supplied sample through the proved validity observation. | agent_ownership::validity::validity_observe_at_span
    pub fn observe(&mut self, now: Instant) {
        self.observe_changed(now);
    }

    // formal: core — Project the native deadline span and apply the exact expiry and watch-notification decision. | agent_ownership::validity::validity_observe_at_span
    pub(in crate::agent_ownership) fn observe_changed(&mut self, now: Instant) -> bool {
        let span = self.deadline().map_or(0, |until| remaining_ns(until, now));
        let (next, changed) = validity_observe_at_span(*self, span);
        *self = next;
        changed
    }

    // formal: blocked — Project the native Tokio span and apply validity_signal_at_span. | local_validity_expires_at_equality_before_signals
    pub fn signal(
        &mut self,
        now: Instant,
        signal: AuthoritySignal<&'static str>,
    ) -> AuthoritySignalAction<Instant, HeartbeatMark, &'static str> {
        let span = self.deadline().map_or(0, |until| remaining_ns(until, now));
        let (next, action) = validity_signal_at_span(*self, span, signal);
        *self = next;
        action
    }

    // formal: blocked — Apply validity_signal_at_span through signal to the native Tokio deadline. | local_validity_expires_at_equality_before_signals
    pub fn revoke(&mut self, now: Instant, source: &'static str) {
        self.signal(now, AuthoritySignal::Revoke(source));
    }
    // formal: core — Forward the native deadline representation to the checked retirement tag rule. | agent_ownership::validity::validity_retirement_state
    pub fn retirement_state(self) -> AuthorityRetirementState {
        validity_retirement_state(self)
    }

    // formal: core — Forward the native deadline representation to the checked deadline projection. | agent_ownership::validity::validity_deadline
    pub fn deadline(self) -> Option<Instant> {
        validity_deadline(self)
    }
}

// Rule — Expiry retains the exact live deadline and mark. Cancellation retains the deadline and selected cause. Revocation records the selected cause. In all other cases preserve the full state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_signal_result(state, remaining_ns, signal, result.0, result.1)))]
pub fn validity_signal_at_span<Deadline: Copy>(
    state: Validity<Deadline>,
    remaining_ns: i128,
    signal: AuthoritySignal<&'static str>,
) -> (
    Validity<Deadline>,
    AuthoritySignalAction<Deadline, HeartbeatMark<Deadline>, &'static str>,
) {
    let evidence = match state {
        Validity::Live {
            until,
            heartbeat_mark,
        } => AuthorityObservation::Live {
            until,
            heartbeat_mark,
            remaining_ns,
        },
        Validity::ReceiverCancelled { .. } => AuthorityObservation::ReceiverCancelled,
        Validity::Expired { .. }
        | Validity::Retiring { .. }
        | Validity::RetryExpired { .. }
        | Validity::Unpublished
        | Validity::Revoked(_) => AuthorityObservation::Closed,
    };
    let action = authority_signal_action(evidence, signal);
    let next = match action {
        AuthoritySignalAction::Expire {
            until,
            heartbeat_mark,
        } => Validity::Expired {
            previous_until: until,
            mark: heartbeat_mark,
        },
        AuthoritySignalAction::Revoke(source) => Validity::Revoked(source),
        AuthoritySignalAction::CancelReceiver { until, reason } => Validity::ReceiverCancelled {
            previous_until: until,
            source: reason,
        },
        AuthoritySignalAction::AlreadyCancelled | AuthoritySignalAction::Keep => state,
    };
    (next, action)
}

// Rule — Report the exact validity tag used to admit retirement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_retirement_state_result(state, result)))]
pub fn validity_retirement_state<Deadline: Copy>(
    state: Validity<Deadline>,
) -> AuthorityRetirementState {
    match state {
        Validity::Live { .. } => AuthorityRetirementState::Live,
        Validity::ReceiverCancelled { .. } => AuthorityRetirementState::ReceiverCancelled,
        Validity::Expired { .. } => AuthorityRetirementState::Expired,
        Validity::Retiring { .. } => AuthorityRetirementState::Retiring,
        Validity::RetryExpired { .. } => AuthorityRetirementState::RetryExpired,
        Validity::Unpublished => AuthorityRetirementState::Unpublished,
        Validity::Revoked(_) => AuthorityRetirementState::Revoked,
    }
}

// Rule — Only live validity carries a deadline that can bound work. Return it exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_deadline_result(state, result)))]
pub fn validity_deadline<Deadline: Copy>(state: Validity<Deadline>) -> Option<Deadline> {
    match state {
        Validity::Live { until, .. } => Some(until),
        _ => None,
    }
}

/// Rule — An observation changes the watch only when a live deadline has
/// expired. Preserve the original deadline and heartbeat mark at expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_observe_result(state, span, result)))]
pub fn validity_observe_at_span<Deadline: Copy>(
    state: Validity<Deadline>,
    span: i128,
) -> (Validity<Deadline>, bool) {
    let (next, action) = validity_signal_at_span(state, span, AuthoritySignal::Observe);
    (next, matches!(action, AuthoritySignalAction::Expire { .. }))
}

/// Rule — Only an unpublished owner selects the unpublished path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_unpublished_result(state, result)))]
pub fn validity_is_unpublished<Deadline: Copy>(state: Validity<Deadline>) -> bool {
    matches!(state, Validity::Unpublished)
}

/// Rule — Only explicit receiver cancellation selects the cancelled path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures validity_receiver_cancelled_result(state, result)))]
pub fn validity_is_receiver_cancelled<Deadline: Copy>(state: Validity<Deadline>) -> bool {
    matches!(state, Validity::ReceiverCancelled { .. })
}
