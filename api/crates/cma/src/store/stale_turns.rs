//! Resumable stale-turn discovery and sealed terminal settlement.

use std::sync::Arc;

use mongodb::{
    bson::{DateTime, Document},
    Collection,
};

use super::{agent_ownership::OWNERS, durability::majority_collection, MongoSandboxStore};

use cma_core_store::stale_turns::{evidence, scan};
mod settlement;

pub(in crate::store) use cma_core_store::stale_turns::proof_budget::find_with_proof_budget;
pub(crate) use cma_core_store::stale_turns::{proof_budget::ProofBudget, ScanError};
pub(crate) use evidence::{Candidate, QuietTurn};
pub(crate) use scan::{OwnedPosition, Page};

pub(crate) type Observation = evidence::Observation<crate::sandbox::LiveAgentTarget>;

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

    pub(crate) async fn observe(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
    ) -> Result<Observation, ScanError> {
        self.observe_checkpoint(candidate, now, budget, false).await
    }

    pub(crate) async fn observe_for_terminal(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
    ) -> Result<Observation, ScanError> {
        self.observe_checkpoint(candidate, now, budget, true).await
    }

    async fn observe_checkpoint(
        &self,
        candidate: &Candidate,
        now: DateTime,
        budget: &mut ProofBudget,
        read_existing_seal: bool,
    ) -> Result<Observation, ScanError> {
        let mut snapshot = self.store.client.start_session().snapshot(true).await?;
        evidence::EvidenceStore {
            agent_commands: &self.store.agent_commands,
            agents: &self.store.agents,
            sandboxes: &self.store.sandboxes,
            agent_log: &self.store.agent_log,
            read_agent: super::agents::read_agent,
            read_sandbox: super::sandboxes::read_sandbox,
            matches_requested_stop: super::agent_commands::targeted_control::matches_requested_stop,
            target: |agent_id, conversation_id, runtime_generation| {
                crate::sandbox::LiveAgentTarget {
                    agent_id,
                    conversation_id,
                    runtime_generation,
                }
            },
        }
        .observe(candidate, now, budget, read_existing_seal, &mut snapshot)
        .await
    }
}
