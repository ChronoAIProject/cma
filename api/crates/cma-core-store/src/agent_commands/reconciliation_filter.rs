//! BSON expressions and reason tags for persisted command reconciliation.

use mongodb::bson::{doc, Document};

use super::command_review::RECONCILIATION_MARKER as FIELD;
pub use super::reconciliation_reason::Reason;
pub use rules::{STOP_RESPONSE_FAILURE_CHECKED, STOP_RESPONSE_RECHECK};

#[doc(hidden)]
pub mod rules;

pub const DISPATCH: &str = "record.work.dispatch";

// formal: core — Build the expression for active reconciliation markers. | BSON | Render the conditions of the rule on the stored marker, revision and dispatch. | agent_commands::reconciliation_filter::rules::active_marker
pub fn active() -> Document {
    let rule = rules::active_marker();
    let (revision, row_revision) = rule.revision;
    let (sequence, missing) = rule.sequence;
    doc! {(rule.every):[
        {(rule.equal):[format!("${FIELD}.{}", rule.version.0),rule.version.1]},
        {(rule.equal):[{(rule.fallback):[format!("${FIELD}.{revision}"),null]},
            {(rule.fallback):[row_revision,null]}]},
        {(rule.either):[
            {(rule.equal):[{(rule.type_of):format!("${FIELD}.{sequence}")},missing]},
            {(rule.equal):[format!("${FIELD}.{sequence}"),format!("${DISPATCH}.{sequence}")]},
        ]},
        {(rule.either):[
            {(rule.equal):[format!("${FIELD}.{}", rule.parked.0),rule.parked.1]},
            {(rule.later):[format!("${FIELD}.{}", rule.retry.0),rule.retry.1]},
        ]},
    ]}
}

// formal: core — Build the expression for markers that command discovery passes over. | BSON | Exclude the unchecked park of the rule from the active markers. | agent_commands::reconciliation_filter::rules::unchecked_park
pub fn blocks_discovery() -> Document {
    let rule = rules::unchecked_park();
    let reason = format!("${FIELD}.{}", rule.reason);
    doc! {(rule.every): [active(), {(rule.negate): [{(rule.every): [
        {(rule.equal): [format!("${FIELD}.{}", rule.parked.0), rule.parked.1]},
        {(rule.member): [&reason, rule.reasons]},
        {(rule.either): [
            {(rule.different): [{(rule.fallback): [format!("${FIELD}.{}", rule.checked.0), false]}, rule.checked.1]},
            {(rule.different): [{(rule.fallback): [format!("${FIELD}.{}", rule.recheck), null]}, reason]},
        ]},
    ]}]}]}
}
