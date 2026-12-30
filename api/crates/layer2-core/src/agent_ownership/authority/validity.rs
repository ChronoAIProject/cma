use super::provenance::{HeartbeatMark, TrustedRetryExpiry};
use cma_operation_runner::ownership::{
    authority_signal_action, AuthorityObservation, AuthorityRetirementState, AuthoritySignal,
    AuthoritySignalAction,
};
use tokio::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Validity {
    Live {
        until: Instant,
        heartbeat_mark: Option<HeartbeatMark>,
    },
    ReceiverCancelled {
        previous_until: Instant,
        source: &'static str,
    },
    Expired {
        previous_until: Instant,
        mark: Option<HeartbeatMark>,
    },
    Retiring {
        intent: crate::agent_ownership::RetirementIntent,
    },
    RetryExpired {
        proof: TrustedRetryExpiry,
    },
    Unpublished,
    Revoked(&'static str),
}

impl Validity {
    // formal: blocked — Sample the Tokio deadline and apply the runner's validity transition. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(super) fn observe(&mut self, now: Instant) {
        self.signal(now, AuthoritySignal::Observe);
    }

    // formal: blocked — Convert the held Tokio deadline and apply the selected transition to the watched state. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(super) fn signal(
        &mut self,
        now: Instant,
        signal: AuthoritySignal<&'static str>,
    ) -> AuthoritySignalAction<Instant, HeartbeatMark, &'static str> {
        let evidence = match *self {
            Self::Live {
                until,
                heartbeat_mark,
            } => AuthorityObservation::Live {
                until,
                heartbeat_mark,
                remaining_ns: super::super::remaining_ns(until, now),
            },
            Self::ReceiverCancelled { .. } => AuthorityObservation::ReceiverCancelled,
            Self::Expired { .. }
            | Self::Retiring { .. }
            | Self::RetryExpired { .. }
            | Self::Unpublished
            | Self::Revoked(_) => AuthorityObservation::Closed,
        };
        let action = authority_signal_action(evidence, signal);
        match action {
            AuthoritySignalAction::Expire {
                until,
                heartbeat_mark,
            } => {
                *self = Self::Expired {
                    previous_until: until,
                    mark: heartbeat_mark,
                };
            }
            AuthoritySignalAction::Revoke(source) => *self = Self::Revoked(source),
            AuthoritySignalAction::CancelReceiver { until, reason } => {
                *self = Self::ReceiverCancelled {
                    previous_until: until,
                    source: reason,
                };
            }
            AuthoritySignalAction::AlreadyCancelled | AuthoritySignalAction::Keep => {}
        }
        action
    }

    // formal: blocked — Project the tag of the legacy validity state with its Tokio deadline and private retry evidence. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(super) fn retirement_state(self) -> AuthorityRetirementState {
        match self {
            Self::Live { .. } => AuthorityRetirementState::Live,
            Self::ReceiverCancelled { .. } => AuthorityRetirementState::ReceiverCancelled,
            Self::Expired { .. } => AuthorityRetirementState::Expired,
            Self::Retiring { .. } => AuthorityRetirementState::Retiring,
            Self::RetryExpired { .. } => AuthorityRetirementState::RetryExpired,
            Self::Unpublished => AuthorityRetirementState::Unpublished,
            Self::Revoked(_) => AuthorityRetirementState::Revoked,
        }
    }

    pub(super) fn deadline(self) -> Option<Instant> {
        match self {
            Self::Live { until, .. } => Some(until),
            _ => None,
        }
    }

    // formal: blocked — Pass the Tokio sample to the runner and apply the selected revocation or expiry. | authority_expiry_at_the_cutoff_precedes_revocation_and_retirement
    pub(super) fn revoke(&mut self, now: Instant, source: &'static str) {
        self.signal(now, AuthoritySignal::Revoke(source));
    }
}
