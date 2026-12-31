//! A fresh observed hierarchy must still be live at the atomic Ready publication.
use super::*;
use layer2_core::sandbox::store::{AgentStartupClaim, AgentStartupReady};

use cma_core_store::agent_worker_transaction::{
    startup_source::SourceSteps,
    title_history::{self, TitleHistoryError},
};
use cma_core_store::guarded::GuardedWriteError;
use layer2_core::sandbox::store::PreparedAgentOpenContext;

pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::claim::StartupHierarchy;
pub(in crate::store) use cma_core_store::agent_log_segments::startup_failure::lineage::startup_write_filter;
#[cfg(test)]
pub(super) use cma_core_store::agent_worker_transaction::startup_parents::parent_fence;
pub(in crate::store) use cma_core_store::agent_worker_transaction::startup_source::StartupSource;

pub(in crate::store) async fn startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    let core = store.core();
    core.startup_hierarchy(agent, super::super::sandboxes::read_sandbox, session)
        .await
}

/// Load the hierarchy while allowing the failure writer to examine a foreign Workspace.
pub(in crate::store) async fn read_startup_hierarchy(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupHierarchy>, GuardedWriteError> {
    let core = store.core();
    core.read_startup_hierarchy(agent, super::super::sandboxes::read_sandbox, session)
        .await
}

/// Serialize startup with Pausing, child removal, and cleanup admission in the
/// same transaction as the Agent fence transition.
pub(in crate::store) async fn pin_startup_hierarchy(
    store: &MongoSandboxStore,
    hierarchy: &StartupHierarchy,
    session: &mut mongodb::ClientSession,
) -> Result<bool, GuardedWriteError> {
    let core = store.core();
    core.pin_startup_hierarchy(hierarchy, session).await
}

fn title_error(error: TitleHistoryError) -> GuardedWriteError {
    match error {
        TitleHistoryError::Invalid(reason) => GuardedWriteError::Invalid(reason),
        TitleHistoryError::Driver(error) => error.into(),
    }
}

pub(super) async fn proof_revision(
    store: &MongoSandboxStore,
    current: &Agent,
    observed: &PreparedAgentOpenContext,
    session: &mut mongodb::ClientSession,
) -> Result<u64, ApplyError> {
    super::super::native_prepared::open_ready_proof_revision(
        store,
        current,
        &observed.sandbox,
        &observed.workspace,
        &observed.worktree,
        session,
    )
    .await
    .map_err(ApplyError::Domain)?
    .ok_or(ApplyError::PreparedIneligible)
}

pub(in crate::store) async fn verify_startup_source(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    session: &mut mongodb::ClientSession,
) -> Result<StartupSource, GuardedWriteError> {
    let steps: SourceSteps<MongoSandboxStore> = SourceSteps {
        reads: super::rebuild_parents::startup_reads(store),
        readback: super::prepared_replay::readback_steps(),
        titled: |store, (row, current), claim, session| {
            Box::pin(async move {
                let validate = crate::sandbox::validate_skill_selection;
                title_history::matches(store, row, current, claim, validate, session)
                    .await
                    .map_err(title_error)
            })
        },
    };
    let core = store.core();
    core.verify_startup_source((store, &steps), claim, proof, session)
        .await
}
