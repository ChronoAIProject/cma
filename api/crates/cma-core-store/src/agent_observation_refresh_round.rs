//! Allocate a process-wide read observation refresh round on the original member collection.

use layer2_core::sandbox::AgentReadError;
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, ReadPreference},
    Collection,
};
use std::sync::atomic::{AtomicI64, Ordering};
use tokio::time::Instant;

pub mod rules;
use rules::{next_refresh_round, refresh_member_plan, refresh_round_time_available};

// formal: core — Select only the exact current undrained member using the original protocol and expiry fields. | BSON query construction | Render the proved member query plan. | agent_observation_refresh_round::rules::refresh_member_plan
pub fn member_filter(member: &str, protocol: i64) -> Document {
    let plan = refresh_member_plan(member, protocol);
    doc! {
        (plan.id_field): plan.member,
        (plan.draining_field): plan.draining,
        (plan.protocol_field): plan.protocol,
        (plan.expiry_field): {(plan.type_operator): plan.expiry_type},
        (plan.expression): {(plan.comparison): [plan.expiry_reference, plan.current_time]},
    }
}

// formal: core — Allocate the next process-wide round only within the original deadline, then observe the exact live member. | Tokio monotonic clock, atomic counter, MongoDB membership read | Preserve deadline before counter reservation, the original atomic update, primary read, timeout and driver error order. Also decided by rules::next_refresh_round and rules::refresh_member_plan. | agent_observation_refresh_round::rules::refresh_round_time_available
pub async fn allocate_refresh_round(
    members: &Collection<Document>,
    member: &str,
    protocol: i64,
    deadline: Instant,
) -> Result<Option<i64>, AgentReadError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if !refresh_round_time_available(remaining.as_millis()) {
        return Err(unavailable("observation refresh round timed out"));
    }
    // Registration is single-use. All handles for this process share one
    // sequence, including delayed reads crossing a handle replacement.
    static NEXT: AtomicI64 = AtomicI64::new(1);
    let round = NEXT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, next_refresh_round)
        .map_err(|_| unavailable("observation refresh round exhausted"))?;
    // Observe completed drains on the primary without queuing a write
    // against the same member document as the heartbeat.
    let read = members
        .find_one(member_filter(member, protocol))
        .projection(doc! {"_id": 1})
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::linearizable())
        .max_time(remaining);
    tokio::time::timeout_at(deadline, async { read.await })
        .await
        .map_err(|_| unavailable("observation refresh round timed out"))?
        .map_err(unavailable)
        .map(|member| member.map(|_| round))
}

// formal: blocked — Render the original read observation unavailable error text. | Standard text formatting | The given reason follows one fixed prefix. | agent_observation_refresh_round::a_round_without_an_answer_keeps_its_reason
fn unavailable(error: impl std::fmt::Display) -> AgentReadError {
    AgentReadError::Unavailable(format!("read observation: {error}"))
}
