//! First adoption belongs to the original lifecycle publication and live lease.
use super::*;
use crate::store::agent_log_segments::{capture, writer_admission::PENDING_WORKER_PREFIX};
use crate::store::sandboxes::read_sandbox;
use cma_core_store::agent_worker_transaction::pending_adoption::{
    selection::{self, AdoptionStore, Selection},
    staging,
};

pub(in crate::store) use cma_core_store::agent_worker_transaction::adoption_witness as witness;
pub(in crate::store) use cma_core_store::agent_worker_transaction::pending_adoption::{
    prepared::Prepared, retirement, selection::Source,
};
#[cfg(test)]
pub(crate) mod test_hooks;

// formal: no decision — Supply the application's handles, its adoption switch and its row readers.
fn adoption_store(store: &MongoSandboxStore) -> AdoptionStore<'_, MongoSandboxStore> {
    AdoptionStore {
        log: store,
        core: store.core(),
        enabled: store.segment_adoption_enabled,
        read_agent,
        read_sandbox,
    }
}

// formal: no decision — Report the selection under its own name in the error of this transaction.
pub(super) async fn select(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    segmented: bool,
    observed: Option<AgentWorkPublicationParents>,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let store = adoption_store(store);
    let selection =
        selection::select(&store, row, current, mutation, segmented, observed, scope).await?;
    match selection {
        Selection::Ordinary => Ok(()),
        Selection::Stage(source) => Err(ApplyError::StagePending(source)),
        Selection::Replayed => Err(ApplyError::PendingReplayed),
    }
}

// formal: no decision — Admit the witness and stage its log in this order.
pub(super) async fn prepare(
    store: &MongoSandboxStore,
    source: Source,
) -> Result<Option<Prepared>, SandboxStoreError> {
    #[cfg(test)]
    let database = &store.agents.namespace().db;
    #[cfg(test)]
    test_hooks::stop(database, test_hooks::Boundary::BeforeAdmission).await;
    let store = adoption_store(store);
    let Some(admitted) = staging::admit_source(&store, &source).await? else {
        return Ok(None);
    };
    #[cfg(test)]
    test_hooks::stop(database, test_hooks::Boundary::Admitted).await;
    staging::stage(&store, source, admitted).await.map(Some)
}

// formal: no decision — Capture the staged source in the transaction of its publication.
pub(super) async fn capture_prepared(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    prepared: &Prepared,
    scope: &mut TransactionScope<'_>,
) -> Result<capture::CapturedLog, ApplyError> {
    let store = adoption_store(store);
    Ok(prepared
        .capture(&store, row, current, mutation, scope)
        .await?)
}

impl PublicationReceipt {
    pub(in crate::store) fn pending_adoption(&self) -> bool {
        self.segmented
            .as_ref()
            .is_some_and(|receipt| receipt.operation.key.starts_with(PENDING_WORKER_PREFIX))
    }
}
