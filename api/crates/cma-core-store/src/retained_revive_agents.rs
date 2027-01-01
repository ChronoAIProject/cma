//! Transaction-scoped reads of Agents retained by a Sandbox operation.

use std::future::Future;

use layer2_core::sandbox::{
    store::{SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS},
    Agent,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::sandbox_transactions::ApplyError;

mod retained_page;
mod roster;
pub mod rules;
mod settlement;

pub use retained_page::{retained_agents, try_retained_agents};
pub use roster::verify_pause_profile_roster;
use rules::{
    paused_agent_lineage_matches, ready_agent_settlement, retained_page_complete,
    revive_agent_query_limit, revive_agent_slot_available, PausedAgentLineage,
    ReadyAgentSettlement, SettlementLease, SettlementRequest,
};
pub use settlement::{ready_settlement, RetainedAgentPublication};

pub(crate) const CAPACITY: u32 = {
    assert!(MAX_SANDBOX_LIFECYCLE_AGENTS <= u32::MAX as usize);
    MAX_SANDBOX_LIFECYCLE_AGENTS as u32
};

#[derive(Debug)]
pub enum RetainedReviveAgentReadError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<RetainedReviveAgentReadError> for ApplyError {
    // formal: blocked — Keep the category of a failed page read. | Layer 2 store error and MongoDB driver error | Both categories keep their own error. | phase_write::an_error_keeps_its_kind_and_its_text
    fn from(error: RetainedReviveAgentReadError) -> Self {
        match error {
            RetainedReviveAgentReadError::Domain(error) => Self::Domain(error),
            RetainedReviveAgentReadError::Driver(error) => Self::Driver(error),
        }
    }
}

/// Read through the caller's current transaction with its collection schema and page limits.
pub trait RetainedAgentReadScope {
    fn read_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> impl Future<Output = mongodb::error::Result<Vec<Document>>> + Send;

    fn read_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send;
}

impl RetainedAgentReadScope for TransactionScope<'_> {
    // formal: no decision — Forward the original read through the same transaction.
    async fn read_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> mongodb::error::Result<Vec<Document>> {
        self.find_page(collection, filter, sort, limit).await
    }

    // formal: no decision — Forward the original projection through the same transaction.
    async fn read_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> mongodb::error::Result<Option<Document>> {
        self.find_projected(collection, filter, projection).await
    }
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

/// Sort the retained page by its persisted Agent IDs.
// formal: no decision — Return the fixed BSON sort and existing lifecycle capacity.
pub fn retained_agent_page_order() -> (Document, u32) {
    (doc! {"_id": 1}, CAPACITY)
}

/// A full page must exclude all captured IDs when probing for overflow.
// formal: blocked — Validate the original BSON identities and build the overflow probe using the proved page capacity. | BSON values and query documents | Decided by retained_revive_agents::rules::revive_agent_slot_available. | retained_revive_agents::retained_agent_page_validates_ids_before_probing_overflow
pub fn retained_agent_overflow_query(
    rows: &[Document],
    filter: Document,
) -> Result<Option<(Document, Document)>, SandboxStoreError> {
    let captured_ids = rows
        .iter()
        .map(retained_agent_id)
        .collect::<Result<Vec<_>, _>>()?;
    if revive_agent_slot_available(rows.len(), CAPACITY) {
        return Ok(None);
    }
    // A range predicate would miss some extra malformed BSON ID types.
    let predicate = doc! {"$and": [filter, doc! {"_id": {"$nin": captured_ids}}]};
    Ok(Some((predicate, doc! {"_id": 1})))
}

/// A present overflow row is usable as evidence only if its ID is a BSON string.
// formal: core — Accept the page only without a further row, and refuse a further row without a valid ID. | retained_revive_agents::rules::retained_page_complete
pub fn retained_agent_page_complete(
    overflow: Option<&Document>,
) -> Result<bool, SandboxStoreError> {
    retained_page_complete(overflow.map(retained_agent_id))
}

// formal: blocked — Read the original BSON Agent ID and preserve the accessor error. | BSON values | The BSON accessor alone refuses an ID. | retained_revive_agents::retained_agent_page_validates_ids_before_probing_overflow
fn retained_agent_id(row: &Document) -> Result<&str, SandboxStoreError> {
    row.get_str("_id")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

/// Encode the settled child operation only for an authorized Ready publication.
// formal: core — Encode the exact settled operation marker, using checked BSON integers for the child fence and next revision. | BSON document | Call the settlement rule and encode its observed child operation and fence. | retained_revive_agents::rules::ready_agent_settlement
pub fn retained_agent_settlement_marker(
    current_status: &str,
    next_status: &str,
    lease: Option<&SettlementLease<'_>>,
    request: Option<&SettlementRequest<'_>>,
    next_revision: u64,
) -> Result<Option<Document>, SandboxStoreError> {
    let (operation_id, fence) =
        match ready_agent_settlement(current_status, next_status, lease, request) {
            ReadyAgentSettlement::Skip => return Ok(None),
            ReadyAgentSettlement::Conflict => return Err(SandboxStoreError::Conflict),
            ReadyAgentSettlement::Record {
                operation_id,
                fence,
            } => (operation_id, fence),
        };
    Ok(Some(doc! {
        "operation_id": operation_id,
        "op_fence": cma_kit_mongo::signed(fence, "Agent fence").map_err(SandboxStoreError::Corrupt)?,
        "observation_generation": cma_kit_mongo::signed(next_revision, "Agent revision")
            .map_err(SandboxStoreError::Corrupt)?,
    }))
}

/// Read the original sorted roster using the caller's transaction and decoder.
// formal: blocked — Query and decode the retained rows while applying the verified count and lineage guards. | MongoDB cursor and Agent decoder | Decided by retained_revive_agents::rules::revive_agent_slot_available and retained_revive_agents::rules::paused_agent_lineage_matches. | retained_revive_agents::paused_revive_agent_boundary_keeps_limit_and_lineage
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
