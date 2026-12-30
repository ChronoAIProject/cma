//! BSON expressions and reason tags for persisted command reconciliation.

use mongodb::bson::{doc, Document};

use super::command_review::RECONCILIATION_MARKER as FIELD;

pub const STOP_RESPONSE_FAILURE_CHECKED: &str = "stop_response_failure_checked";
pub const STOP_RESPONSE_RECHECK: &str = "stop_response_recheck_reason";
pub const DISPATCH: &str = "record.work.dispatch";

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
    // formal: no decision — Map each reason tag to its existing persisted code.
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
            Self::InvalidEvidence => "invalid_evidence",
            Self::StopResponseRuntimeReplaced => "stop_response_runtime_replaced",
            Self::StopResponseTurnChanged => "stop_response_turn_changed",
            Self::StopResponseSourceSettled => "stop_response_source_settled",
            Self::ContinuationRead => "continuation_read",
            Self::ContinuationFold => "continuation_fold",
        }
    }

    // formal: blocked — Classify whether a stored reason is permanent. | Inherited reason classification | Retain the exact original variants.
    pub const fn parked(self) -> bool {
        matches!(
            self,
            Self::InvalidLane | Self::InvalidFold | Self::InvalidEvidence
        ) || self.stop_response_target_loss()
    }

    // formal: blocked — Match the stored target-loss reasons. | Inherited reason classification | Preserve the exact three variants.
    pub const fn stop_response_target_loss(self) -> bool {
        matches!(
            self,
            Self::StopResponseRuntimeReplaced
                | Self::StopResponseTurnChanged
                | Self::StopResponseSourceSettled
        )
    }
}

pub const STOP_RESPONSE_TARGET_LOSS: [Reason; 3] = [
    Reason::StopResponseRuntimeReplaced,
    Reason::StopResponseTurnChanged,
    Reason::StopResponseSourceSettled,
];

// formal: no decision — Build the same fixed MongoDB expression for active reconciliation markers.
pub fn active() -> Document {
    doc! {"$and":[
        {"$eq":[format!("${FIELD}.version"),1_i32]},
        {"$eq":[{"$ifNull":[format!("${FIELD}.command_revision"),null]},
            {"$ifNull":["$revision",null]}]},
        {"$or":[
            {"$eq":[{"$type":format!("${FIELD}.operation_sequence")},"missing"]},
            {"$eq":[format!("${FIELD}.operation_sequence"),
                format!("${DISPATCH}.operation_sequence")]},
        ]},
        {"$or":[
            {"$eq":[format!("${FIELD}.parked"),true]},
            {"$gt":[format!("${FIELD}.retry_after"),"$$NOW"]},
        ]},
    ]}
}

// formal: no decision — Build the fixed MongoDB expression for command discovery.
pub fn blocks_discovery() -> Document {
    doc! {"$and": [active(), {"$not": [{"$and": [
        {"$eq": [format!("${FIELD}.parked"), true]},
        {"$in": [format!("${FIELD}.reason"), STOP_RESPONSE_TARGET_LOSS.map(Reason::code)]},
        {"$or": [
            {"$ne": [{"$ifNull": [format!("${FIELD}.{STOP_RESPONSE_FAILURE_CHECKED}"), false]}, true]},
            {"$ne": [{"$ifNull": [format!("${FIELD}.{STOP_RESPONSE_RECHECK}"), null]}, format!("${FIELD}.reason")]},
        ]},
    ]}]}]}
}
