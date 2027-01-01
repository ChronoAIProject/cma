//! Persisted reconciliation reasons and their disposition.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_reason_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const INVALID_EVIDENCE_CODE: &str = "invalid_evidence";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const STOP_RUNTIME_REPLACED: &str = "stop_response_runtime_replaced";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const STOP_TURN_CHANGED: &str = "stop_response_turn_changed";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const STOP_SOURCE_SETTLED: &str = "stop_response_source_settled";

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum Reason {
    MalformedEnvelope,
    InvalidLane,
    InvalidFold,
    LaneRead,
    MissingAgent,
    MissingLane,
    UnsupportedAgent,
    UnsupportedLane,
    AgentRead,
    EvidenceRead,
    EvidenceCapacity,
    MissingEvidence,
    InvalidEvidence,
    StopResponseRuntimeReplaced,
    StopResponseTurnChanged,
    StopResponseSourceSettled,
    ContinuationRead,
    ContinuationFold,
}

impl Reason {
    // Rule — Every reason is stored under its own code.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_code_result(self, result)))]
    pub const fn code(self) -> &'static str {
        match self {
            Self::MalformedEnvelope => "malformed_envelope",
            Self::InvalidLane => "invalid_lane",
            Self::InvalidFold => "invalid_fold",
            Self::LaneRead => "lane_read",
            Self::MissingAgent => "missing_agent",
            Self::MissingLane => "missing_lane",
            Self::UnsupportedAgent => "unsupported_agent",
            Self::UnsupportedLane => "unsupported_lane",
            Self::AgentRead => "agent_read",
            Self::EvidenceRead => "evidence_read",
            Self::EvidenceCapacity => "evidence_capacity",
            Self::MissingEvidence => "missing_evidence",
            Self::InvalidEvidence => INVALID_EVIDENCE_CODE,
            Self::StopResponseRuntimeReplaced => STOP_RUNTIME_REPLACED,
            Self::StopResponseTurnChanged => STOP_TURN_CHANGED,
            Self::StopResponseSourceSettled => STOP_SOURCE_SETTLED,
            Self::ContinuationRead => "continuation_read",
            Self::ContinuationFold => "continuation_fold",
        }
    }

    // Rule — A structurally invalid or target-loss command is permanently parked.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_parked_result(self, result)))]
    pub const fn parked(self) -> bool {
        matches!(
            self,
            Self::InvalidLane | Self::InvalidFold | Self::InvalidEvidence
        ) || self.stop_response_target_loss()
    }

    // Rule — Replaced runtime, changed turn and settled source are the only target-loss reasons.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconciliation_target_loss_result(self, result)))]
    pub const fn stop_response_target_loss(self) -> bool {
        matches!(
            self,
            Self::StopResponseRuntimeReplaced
                | Self::StopResponseTurnChanged
                | Self::StopResponseSourceSettled
        )
    }
}
