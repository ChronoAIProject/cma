//! Decisions for receiver recovery, containment, and drain.

use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    ownership::OwnershipError,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviveFrom<'a> {
    Allocation,
    RetainedRuntime {
        runtime: &'a str,
        boot: &'a str,
        home: &'a str,
    },
    AgentSlot,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiverIdentity<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Rule — A live revive may use an allocation or the original runtime and home with a different boot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_replacement_result(kind, phase, generation, source, replacement, result)))]
pub fn matches_revive_replacement(
    kind: MajorOpKind,
    phase: OpExecPhase,
    generation: u64,
    source: ReviveFrom<'_>,
    replacement: ReceiverIdentity<'_>,
) -> bool {
    if !matches!(kind, MajorOpKind::ReviveSandbox)
        || !matches!(phase, OpExecPhase::Executing)
        || generation == 0
        || replacement.runtime.is_empty()
        || replacement.boot.is_empty()
        || replacement.home.is_empty()
    {
        return false;
    }
    match source {
        ReviveFrom::Allocation => true,
        ReviveFrom::RetainedRuntime {
            runtime,
            boot,
            home,
        } => runtime == replacement.runtime && boot != replacement.boot && home == replacement.home,
        ReviveFrom::AgentSlot => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HandoffFailure {
    ReceiverUnavailable(String),
    Ownership(OwnershipError),
}

/// Rule — Keep receiver unavailability for retry. A release error is retryable only when enabled and unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures handoff_retry_result(failure, contain_release_failures, result)))]
pub fn require_retryable(
    failure: HandoffFailure,
    contain_release_failures: bool,
) -> Result<OwnershipError, OwnershipError> {
    match failure {
        HandoffFailure::ReceiverUnavailable(detail) => Ok(OwnershipError::Unavailable(detail)),
        HandoffFailure::Ownership(error @ OwnershipError::Unavailable(_))
            if contain_release_failures =>
        {
            Ok(error)
        }
        HandoffFailure::Ownership(error) => Err(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainCause {
    PreStop,
    Shutdown,
    OwnershipFailure,
    HttpFailure,
    StartupStalled,
}

impl DrainCause {
    /// Rule — Each drain cause keeps its existing telemetry label.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_label_result(self, result)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::PreStop => "prestop",
            Self::Shutdown => "shutdown",
            Self::OwnershipFailure => "ownership_failure",
            Self::HttpFailure => "http_failure",
            Self::StartupStalled => "startup_stalled",
        }
    }
}

/// Rule — Publish the proposed completion only while no earlier outcome is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_publish_result(retained, proposed, result)))]
pub fn drain_outcome_to_publish<T>(retained: &Option<T>, proposed: T) -> Option<T> {
    if retained.is_some() {
        return None;
    }
    Some(proposed)
}
