//! Find only a coordinate; the shared interval reader still proves its source.
use cma_core_store::segment_response_boundary::{read_boundary, rules};
use layer2_core::{ids::AgentId, sandbox::store::SandboxStoreError};
use mongodb::{
    bson::doc,
    options::{Hint, ReadConcern},
    ClientSession,
};

use crate::store::{mongo_read_telemetry::Read, sandbox_mongo::MongoSandboxStore};

pub(super) async fn next_turn(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    turn: u64,
    through: u64,
    session: &mut ClientSession,
) -> Result<Option<u64>, SandboxStoreError> {
    let plan = rules::plan(turn, through);
    if plan == rules::BoundaryScan::Exhausted {
        return Ok(None);
    }
    let mut read = Read::find(store.agent_log.name());
    let telemetry = &mut read;
    let next = read_boundary(plan, agent_id.as_str(), |filter| async move {
        let mut cursor = store
            .agent_log
            .find(filter)
            // Pin the existing sequence index: even without a witness the server
            // examines at most the bounded candidate interval, never lifetime rows.
            .hint(Hint::Name("agent_log_sequence".into()))
            .sort(doc! { "seq": 1 })
            .projection(doc! { "_id": 0, "seq": 1 })
            .limit(1)
            .batch_size(1)
            .read_concern(ReadConcern::snapshot())
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        telemetry
            .next_in_session(&mut cursor, session)
            .await
            .map_err(unavailable)
    })
    .await?;
    read.complete();
    Ok(next)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
