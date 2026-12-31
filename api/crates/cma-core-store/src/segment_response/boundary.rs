//! Find only a coordinate; the shared interval reader still proves its source.
use layer2_core::{ids::AgentId, sandbox::store::SandboxStoreError};
use mongodb::{
    options::{Hint, ReadConcern},
    ClientSession,
};

use super::{ReadObservation, ReadPort};
use crate::segment_response_boundary::{
    read_boundary,
    rules::{plan, BoundaryScan},
};

// formal: blocked — MongoDB SessionCursor and asynchronous read observation execute segment_response_boundary::rules::plan and segment_response_boundary::rules::coordinate. | segment_response_suffix::a_suffix_reads_the_next_turn_and_then_its_own_interval
pub(super) async fn next_turn(
    store: &impl ReadPort,
    agent_id: &AgentId,
    turn: u64,
    through: u64,
    session: &mut ClientSession,
) -> Result<Option<u64>, SandboxStoreError> {
    // The plan validates signed coordinates before the driver's range lookup.
    // Keep read accounting around the exact original next-turn query.
    let interval = plan(turn, through);
    if interval == BoundaryScan::Exhausted {
        return Ok(None);
    }
    let mut read = store.observe_read(store.agent_log().name());
    let observation = &mut read;
    let result = read_boundary(interval, agent_id.as_str(), |filter| async move {
        let mut cursor = store
            .agent_log()
            .find(filter)
            // Pin the existing sequence index: even without a witness the server
            // examines at most the bounded candidate interval, never lifetime rows.
            .hint(Hint::Name("agent_log_sequence".into()))
            .sort(mongodb::bson::doc! { "seq": 1 })
            .projection(mongodb::bson::doc! { "_id": 0, "seq": 1 })
            .limit(1)
            .batch_size(1)
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        observation
            .next(&mut cursor, session)
            .await
            .map_err(unavailable)
    })
    .await?;
    read.complete();
    Ok(result)
}

// formal: no decision — Keep the driver error text as storage unavailability.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
