//! The log store of an application whose database is the peer of one test.
use super::adoption_witness::starting;
use super::agent_log_legacy_proof::{FixtureReads, LentStore};
use super::mongo_peer::Peer;
use super::pending_adoption::read_sandbox;
use cma_core_store::{
    agent_admission_errors::ApplyError,
    agent_log_segments::log_store::AgentLogs,
    agent_worker_transaction::{
        adoption_witness::unavailable, pending_adoption::selection::AdoptionStore,
    },
    CoreStore,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentWorkLease};
use mongodb::bson::Document;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub(super) struct PeerLog {
    pub(super) base: LentStore,
    core: CoreStore,
    /// The workers that an admission woke.
    pub(super) woken: Arc<Mutex<Vec<&'static str>>>,
}

impl PeerLog {
    pub(super) fn new(peer: &Peer) -> Self {
        Self {
            base: LentStore::on(peer.client.clone(), "peer_fixture", true),
            core: peer.store(),
            woken: Arc::default(),
        }
    }

    pub(super) fn core(&self) -> &CoreStore {
        &self.core
    }

    pub(super) fn logs(&self) -> AgentLogs<'_, Self, FixtureReads> {
        self.base.lend(self, |_, _| true)
    }

    pub(super) fn adoption(&self, enabled: bool) -> AdoptionStore<'_, Self, FixtureReads> {
        AdoptionStore {
            log: self.logs(),
            core: &self.core,
            enabled,
            read_agent,
            read_sandbox,
        }
    }
}

/// A starting Agent whose worker holds it until the year 2100.
pub(super) fn leased() -> Agent {
    let mut agent = starting();
    agent.work.lease = Some(AgentWorkLease {
        holder: "work holder".into(),
        fence: 5,
        expires_at: "2100-01-01T00:00:00Z".into(),
    });
    agent
}

/// The peer's row carries the revision and the end of the work lease of that Agent.
fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
    let mut agent = leased();
    agent.revision =
        row.get_i64("revision")
            .map_err(|_| SandboxStoreError::Corrupt("agent fixture".into()))? as u64;
    match (
        row.get_str("work_lease_expires_at"),
        agent.work.lease.as_mut(),
    ) {
        (Ok(expires), Some(lease)) => lease.expires_at = expires.into(),
        _ => agent.work.lease = None,
    }
    Ok(agent)
}

/// The category of a refusal.
pub(super) fn refusal(error: ApplyError) -> &'static str {
    match error {
        ApplyError::Driver(_) => "driver",
        ApplyError::AgentDuplicate => "duplicate",
        ApplyError::Domain(error) if error == unavailable() => "unresolved",
        ApplyError::Domain(SandboxStoreError::Corrupt(_)) => "corrupt",
        ApplyError::Domain(SandboxStoreError::Conflict) => "conflict",
        ApplyError::Domain(_) => "other",
    }
}
