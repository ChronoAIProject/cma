//! BSON expressions and reason tags for persisted command reconciliation.

use mongodb::bson::{doc, Document};

use super::command_review::RECONCILIATION_MARKER as FIELD;
pub use super::reconciliation_reason::Reason;

pub const STOP_RESPONSE_FAILURE_CHECKED: &str = "stop_response_failure_checked";
pub const STOP_RESPONSE_RECHECK: &str = "stop_response_recheck_reason";
pub const DISPATCH: &str = "record.work.dispatch";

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
