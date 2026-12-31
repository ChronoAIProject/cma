//! Select and check Agent rows before purging a retired Sandbox.

use mongodb::bson::{doc, Bson, Document};

pub mod rules;

use rules::{classify_row, purge_selector, RowDisposition, TimeoutShape};

/// Select rows whose mirrored or retained Sandbox ID names the same Sandbox.
// formal: core — Apply the exact two Sandbox selectors to the same requested ID. | turn_timeout_purge::rules::purge_selector
pub fn agent_filter(sandbox: &str) -> Document {
    let plan = purge_selector(sandbox);
    doc! {(plan.disjunction): [
        {(plan.mirrored_field): plan.sandbox},
        {(plan.retained_field): plan.sandbox},
    ]}
}

/// Classify the original stored Sandbox IDs and timeout evidence.
// formal: core — Pass the raw Sandbox IDs and observed timeout BSON shape to the purge rule. | turn_timeout_purge::rules::classify_row
pub fn row_disposition(row: &Document, sandbox: &str) -> RowDisposition {
    let record = row.get_document("record").ok();
    let mirrored = row.get_str("sandbox_id").ok();
    let retained = record.and_then(|record| record.get_str("sandbox_id").ok());
    let shape = match record.and_then(|record| record.get("conversation")) {
        None => TimeoutShape::Absent,
        Some(Bson::Document(conversation)) => match conversation.get("turn_timeout") {
            None => TimeoutShape::Absent,
            Some(Bson::Null) => TimeoutShape::Invalid,
            Some(_) => TimeoutShape::Present,
        },
        Some(_) => TimeoutShape::Invalid,
    };
    classify_row(sandbox, mirrored, retained, shape)
}
