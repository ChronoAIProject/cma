//! Select and check Agent rows before purging a retired Sandbox.

use crate::{sandbox_custody_validation::allows_decoded_agent_purge, CoreStore};
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

pub mod rules;

use rules::{classify_row, purge_selector, RowDisposition, TimeoutShape};

/// Why the Agents of a Sandbox may not be purged now.
#[derive(Debug)]
pub enum PurgeAgentsError {
    Conflict,
    Driver(mongodb::error::Error),
}

/// Read every Agent row whose mirrored or retained Sandbox is this one, in the
/// purge transaction. Both must agree, and every retained turn timeout must be
/// absent or a validated settled timeout of the same Agent incarnation.
// formal: blocked — Read the Agent rows of both Sandbox addresses and check each of them. | MongoDB cursor and the row reader of the caller | The driver reads in the session of the purge. Decided by turn_timeout_purge::rules::purge_selector, turn_timeout_purge::rules::classify_row and sandbox_custody_validation::allows_decoded_agent_purge. | turn_timeout_purge::every_agent_of_the_sandbox_is_checked_in_the_purge_session
pub async fn load_purgeable_agents(
    store: &CoreStore,
    id: &SandboxId,
    session: &mut ClientSession,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Vec<Document>, PurgeAgentsError> {
    let mut cursor = store
        .agents()
        .find(agent_filter(id.as_str()))
        .batch_size(16)
        .session(&mut *session)
        .await
        .map_err(PurgeAgentsError::Driver)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<_>>()
        .await
        .map_err(PurgeAgentsError::Driver)?;
    for document in &documents {
        match row_disposition(document, id.as_str()) {
            RowDisposition::Allow => {}
            RowDisposition::Refuse => return Err(PurgeAgentsError::Conflict),
            RowDisposition::Decode => {
                let agent = read_agent(document).map_err(|_| PurgeAgentsError::Conflict)?;
                if !agent_purgeable(id, &agent) {
                    return Err(PurgeAgentsError::Conflict);
                }
            }
        }
    }
    Ok(documents)
}

// formal: core — Accept only the settled timeout of an Agent of this Sandbox. | Layer 2 Agent and its timeout check | Pass both Sandboxes, the presence of the timeout and the answer of Layer 2. | sandbox_custody_validation::allows_decoded_agent_purge
fn agent_purgeable(id: &SandboxId, agent: &Agent) -> bool {
    allows_decoded_agent_purge(
        id.as_str(),
        agent.sandbox_id.as_str(),
        agent.conversation.turn_timeout.is_some(),
        || agent.blocks_retired_sandbox_purge(),
    )
}

/// Select rows whose mirrored or retained Sandbox ID names the same Sandbox.
// formal: core — Apply the exact two Sandbox selectors to the same requested ID. | turn_timeout_purge::rules::purge_selector
pub fn agent_filter(sandbox: &str) -> Document {
    let plan = purge_selector(sandbox);
    doc! {(plan.disjunction): [
        {(plan.mirrored_field): plan.sandbox},
        {(plan.retained_field): plan.sandbox},
    ]}
}

/// Observe whether a stored Agent row holds timeout evidence, without decoding it.
// formal: blocked — Name the stored shape of the timeout: absent, malformed or present. | BSON Document | classify_row decides from this shape and refuses every row without both Sandbox IDs. | turn_timeout_purge::every_stored_timeout_shape_keeps_its_own_name
pub fn timeout_shape(row: &Document) -> TimeoutShape {
    let record = row.get_document("record").ok();
    match record.and_then(|record| record.get("conversation")) {
        None => TimeoutShape::Absent,
        Some(Bson::Document(conversation)) => match conversation.get("turn_timeout") {
            None => TimeoutShape::Absent,
            Some(Bson::Null) => TimeoutShape::Invalid,
            Some(_) => TimeoutShape::Present,
        },
        Some(_) => TimeoutShape::Invalid,
    }
}

/// Classify the original stored Sandbox IDs and timeout evidence.
// formal: core — Pass the raw Sandbox IDs and observed timeout BSON shape to the purge rule. | turn_timeout_purge::rules::classify_row
pub fn row_disposition(row: &Document, sandbox: &str) -> RowDisposition {
    let record = row.get_document("record").ok();
    let mirrored = row.get_str("sandbox_id").ok();
    let retained = record.and_then(|record| record.get_str("sandbox_id").ok());
    classify_row(sandbox, mirrored, retained, timeout_shape(row))
}
