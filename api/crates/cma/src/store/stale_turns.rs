//! Resumable stale-turn discovery and sealed terminal settlement.

use std::sync::Arc;

use mongodb::{bson::Document, Collection};

use super::{agent_ownership::OWNERS, durability::majority_collection, MongoSandboxStore};

mod evidence;
use cma_core_store::stale_turns::scan;
mod settlement;

pub(in crate::store) use cma_core_store::stale_turns::proof_budget::find_with_proof_budget;
pub(crate) use cma_core_store::stale_turns::{proof_budget::ProofBudget, ScanError};
pub(crate) use evidence::{Candidate, Observation, QuietTurn};
pub(crate) use scan::{OwnedPosition, Page};

pub(crate) struct StaleTurnStore {
    store: Arc<MongoSandboxStore>,
    state: Collection<Document>,
}

impl StaleTurnStore {
    pub(crate) fn new(store: Arc<MongoSandboxStore>) -> Self {
        let database = store.client.database(&store.agents.namespace().db);
        Self {
            store,
            // Replica mode already grants this coordination collection. The
            // scan uses a BSON object key, disjoint from all string Agent IDs.
            state: majority_collection(&database, OWNERS),
        }
    }

    fn scan_store(&self) -> scan::ScanStore<'_> {
        scan::ScanStore {
            state: &self.state,
            agent_commands: &self.store.agent_commands,
            document_schema_version: super::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
        }
    }

    pub(crate) async fn claim(&self) -> Result<Option<scan::Lease>, ScanError> {
        self.scan_store().claim().await
    }

    pub(crate) async fn page(&self, lease: &scan::Lease) -> Result<scan::Page, ScanError> {
        self.scan_store().page(lease).await
    }

    pub(crate) async fn owned_page(
        &self,
        agents: &[layer2_core::AgentId],
        position: &OwnedPosition,
        lane: scan::Lane,
    ) -> Result<scan::Page, ScanError> {
        self.scan_store().owned_page(agents, position, lane).await
    }

    pub(crate) async fn advance(
        &self,
        lease: &scan::Lease,
        last_examined: Option<&str>,
        eof: bool,
    ) -> Result<bool, ScanError> {
        self.scan_store().advance(lease, last_examined, eof).await
    }
}
