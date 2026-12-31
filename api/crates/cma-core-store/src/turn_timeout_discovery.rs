//! Storage query and retained BSON format for Agent turn-timeout discovery.

use std::time::Duration;

use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use mongodb::{
    bson::{doc, Document},
    options::{FindOptions, Hint},
};

mod page;
pub mod rules;
pub use page::page;
pub use rules::PAGE_SIZE;

#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: AgentId,
    pub deadline_at_ms: i64,
}

/// Retained migration index in the original BSON field order.
// formal: blocked — Construct the fixed name and ordered index keys. | BSON document builder | The name and the three keys are fixed. | turn_timeout_discovery::due_query_preserves_floor_index_and_cursor
pub fn index() -> Document {
    use rules::{DEADLINE, INDEX_NAME, STATE};

    doc! {"name": INDEX_NAME, "key": {STATE: 1, DEADLINE: 1, "_id": 1}}
}

/// Render the due-page plan and its exclusive continuation to MongoDB.
// formal: core — Apply the retained floor and exact due-page plan to the MongoDB query. | turn_timeout_discovery::rules::due_page
pub fn query(
    retained_floor: bool,
    after: Option<&Candidate>,
    now_ms: i64,
) -> Option<(Document, FindOptions)> {
    let plan = rules::due_page(
        retained_floor,
        now_ms,
        after.map(|candidate| (candidate.deadline_at_ms, candidate.id.as_str())),
    )?;
    let deadline = plan.deadline_field;
    let state = plan.state_field;
    let id = plan.id_field;
    let due = plan.due_operator;
    let beyond = plan.continuation_operator;
    let mut filter = doc! {state: plan.state, deadline: {due: plan.cutoff_ms}};
    if let Some((after_ms, agent)) = plan.after {
        filter.insert(
            plan.alternatives_operator,
            vec![
                doc! {deadline: {beyond: after_ms}},
                doc! {deadline: after_ms, id: {beyond: agent}},
            ],
        );
    }
    let options = FindOptions::builder()
        .hint(Hint::Name(plan.index.into()))
        .sort(doc! {deadline: 1, id: 1})
        .projection(doc! {id: 1, deadline: 1})
        .limit(i64::from(plan.rows))
        .batch_size(plan.rows)
        .max_time(Duration::from_secs(plan.query_seconds))
        .build();
    Some((filter, options))
}

/// Decode the projected Agent ID and strictly signed 64-bit deadline.
// formal: core — Carry the original projected fields or the exact corruption refusal. | turn_timeout_discovery::rules::due_candidate
pub fn read_candidate(row: &Document) -> Result<Candidate, SandboxStoreError> {
    let deadline = row
        .get_document("record")
        .and_then(|record| record.get_document("conversation"))
        .and_then(|conversation| conversation.get_document("turn_timeout"))
        .and_then(|policy| policy.get_i64("deadline_at_ms"))
        .ok();
    let (agent, deadline_at_ms) = rules::due_candidate(row.get_str("_id").ok(), deadline)
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid turn policy due row".into()))?;
    Ok(Candidate {
        id: AgentId(agent.into()),
        deadline_at_ms,
    })
}
