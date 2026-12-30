//! Transaction-scoped reads of the paused Agents retained by a Revive.

use layer2_core::sandbox::{
    store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS},
    Agent,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub mod rules;
use rules::{
    paused_agent_lineage_matches, revive_agent_query_limit, revive_agent_slot_available,
    PausedAgentLineage,
};

const CAPACITY: u32 = {
    assert!(MAX_SANDBOX_LIFECYCLE_AGENTS <= u32::MAX as usize);
    MAX_SANDBOX_LIFECYCLE_AGENTS as u32
};

#[derive(Debug)]
pub enum RetainedReviveAgentReadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

/// The extra row distinguishes a full valid roster from an oversized one.
// formal: core — Read up to the capacity and one overflow row. | BSON query arguments | Encode the original Sandbox filter, status, sort, and checked limit. | retained_revive_agents::rules::revive_agent_query_limit
pub fn paused_agent_query(sandbox_id: &str) -> (Document, Document, i64) {
    (
        doc! {"sandbox_id": sandbox_id, "status": "paused"},
        doc! {"_id": 1},
        revive_agent_query_limit(CAPACITY),
    )
}

/// Read the original sorted roster using the caller's transaction and decoder.
// formal: blocked — Query and decode the retained rows while applying the verified count and lineage guards. | MongoDB cursor and Agent decoder | retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
pub async fn read_paused_agents(
    collection: &Collection<Document>,
    session: &mut ClientSession,
    sandbox_id: &str,
    owner: &str,
    decode: impl Fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Vec<Agent>, RetainedReviveAgentReadError> {
    use RetainedReviveAgentReadError::{Domain, Driver};

    let (filter, sort, limit) = paused_agent_query(sandbox_id);
    let mut cursor = collection
        .find(filter)
        .sort(sort)
        .limit(limit)
        .session(&mut *session)
        .await
        .map_err(Driver)?;
    let mut agents = Vec::new();
    while let Some(row) = cursor.next(&mut *session).await {
        let row = row.map_err(Driver)?;
        if !revive_agent_slot_available(agents.len(), CAPACITY) {
            return Err(Domain(SandboxStoreError::Corrupt(
                "too many Agents for retained Revive".into(),
            )));
        }
        let agent = decode(&row).map_err(Domain)?;
        let lineage = PausedAgentLineage {
            sandbox_id: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
            status: agent.status.as_str(),
        };
        if !paused_agent_lineage_matches(&lineage, sandbox_id, owner) {
            return Err(Domain(SandboxStoreError::Conflict));
        }
        agents.push(agent);
    }
    Ok(agents)
}
