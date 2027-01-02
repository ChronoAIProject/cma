use super::*;
use std::collections::BTreeMap;

use crate::store::{
    agent_capacity_recovery::{lineage, source::capture_segmented_scoped},
    agent_log_segments::transaction_scope::TransactionScope,
};
use layer2_core::{
    sandbox::{Agent, Workspace},
    AgentId,
};

pub(in crate::store) struct NativeFacts {
    pub(super) agents: Vec<Agent>,
    pub(super) workspaces: Vec<Workspace>,
    segmented: BTreeMap<AgentId, (Agent, u64, u64)>,
    reopen: BTreeMap<AgentId, Vec<u8>>,
}

impl NativeFacts {
    async fn capture(
        store: &MongoSandboxStore,
        id: &SandboxId,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self, ApplyError> {
        Self::capture_mode(store, id, scope, false).await
    }

    pub(in crate::store) async fn capture_reopen(
        store: &MongoSandboxStore,
        id: &SandboxId,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self, ApplyError> {
        Self::capture_mode(store, id, scope, true).await
    }

    async fn capture_mode(
        store: &MongoSandboxStore,
        id: &SandboxId,
        scope: &mut TransactionScope<'_>,
        require_reopen: bool,
    ) -> Result<Self, ApplyError> {
        let agents =
            lineage::agents(store.core(), id, scope, crate::store::agents::read_agent).await?;
        let workspaces = lineage::workspaces(store.core(), id, scope).await?;
        let mut rows = BTreeMap::new();
        let mut reopen = BTreeMap::new();
        for agent in &agents {
            if let Some(source) = capture_segmented_scoped(store.logs(), agent, scope).await? {
                if require_reopen {
                    reopen.insert(
                        agent.id.clone(),
                        super::reopen::proof(store, &source, scope).await?,
                    );
                }
                rows.insert(
                    agent.id.clone(),
                    (
                        agent.clone(),
                        source.max_opened_generation(),
                        source.max_retired_generation(),
                    ),
                );
            }
        }
        Ok(Self {
            agents,
            workspaces,
            segmented: rows,
            reopen,
        })
    }

    pub(super) fn reopen_proof(&self, agent: &Agent) -> Result<&[u8], ApplyError> {
        self.for_agent(agent)?;
        self.reopen
            .get(&agent.id)
            .map(Vec::as_slice)
            .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))
    }

    pub(super) fn for_agent(&self, agent: &Agent) -> Result<Option<(u64, u64)>, ApplyError> {
        let stored = self
            .segmented
            .get(&agent.id)
            .map(|(source, opened, retired)| (source, *opened, *retired));
        cma_core_store::sandbox_storage::executing_home_recovery::rules::recovery_agent_generations(
            stored,
            agent,
            Agent::eq,
        )
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

/// Consume the scope before the original domain helpers use the still-open
/// transaction. No captured/native evidence is returned for reuse elsewhere.
pub(in crate::store::sandbox_unpublished_recovery) async fn load_scoped(
    store: &MongoSandboxStore,
    id: &SandboxId,
    mut scope: TransactionScope<'_>,
) -> Result<(SandboxUnpublishedRecoverySnapshot, u64), ApplyError> {
    let facts = NativeFacts::capture(store, id, &mut scope).await?;
    load_with_sources(store, id, scope.release(), Some(&facts)).await
}

pub(in crate::store::sandbox_unpublished_recovery) async fn apply_scoped(
    store: &MongoSandboxStore,
    request: &SandboxUnpublishedRecoveryRequest,
    credit: Option<&CreditPreflight>,
    mut scope: TransactionScope<'_>,
) -> Result<Receipt, ApplyError> {
    let facts = NativeFacts::capture(store, &request.snapshot.sandbox.id, &mut scope).await?;
    apply_with_sources(store, request, credit, scope.release(), Some(&facts)).await
}

pub(in crate::store::sandbox_unpublished_recovery) async fn load_retained_scoped(
    store: &MongoSandboxStore,
    id: &SandboxId,
    mut scope: TransactionScope<'_>,
) -> Result<layer2_core::sandbox::RetainedRecoverySnapshot, ApplyError> {
    let facts = NativeFacts::capture(store, id, &mut scope).await?;
    load_retained_with_sources(store, id, scope.release(), Some(&facts)).await
}
