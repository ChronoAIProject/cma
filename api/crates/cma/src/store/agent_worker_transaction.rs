//! Atomic Mongo publication for one fenced agent work step.

#[cfg(test)]
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkPublication, AgentWorkPublicationParents, SandboxStoreError,
};
#[cfg(test)]
use layer2_core::sandbox::AgentStatus;
use layer2_core::sandbox::{Agent, AgentLogEntry, Worktree};
use mongodb::bson::{doc, Document};
use mongodb::ClientSession;

use super::agent_control_attempt::APPEND_EVENT;
use super::agent_control_lineage::READERS;
use super::agent_control_receipt::stop_parts;
use super::agent_control_transaction::restart_publication::settle_stop_budget;
use super::agent_log_integrity::ensure_append_batch_size;
use super::agent_ownership::FenceError;
use super::agents::read_agent;
use super::sandbox_events::append_in_transaction;
use super::sandbox_mongo::{
    commit_transaction, is_transient, wait_for_reconciliation, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};

mod owner_stop;
pub(super) mod pending_adoption;
pub(super) mod restart_ready;
#[cfg(test)]
pub(crate) use pending_adoption::test_hooks as adoption_probe;
pub(super) mod prepared_replay;
mod publication_transaction;
mod rebuild_parents;
pub(super) use publication_transaction::commit_connection as commit_agent_connection_work;
use publication_transaction::{PreparedPublication, PublicationGuards};
pub(super) mod prepared_open_ready;
pub(super) use prepared_open_ready::{pin_startup_hierarchy, startup_hierarchy};
pub(super) use publication_transaction::publish_startup_ready;
pub(super) use rebuild_parents::{fence_startup_receiver, owner_fence, startup_custody};
#[cfg(test)]
pub(crate) mod skill_result_test_support;
pub(crate) mod startup_open;
pub(crate) mod startup_transaction;
use super::agent_log_segments::transaction_scope::TransactionScope;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
#[cfg(test)]
use cma_core_store::agent_worker_transaction::publication_step::numbered_publication;
use cma_core_store::{
    agent_worker_transaction::{
        publication_apply::{
            apply_publication, PublicationError as ApplyError, PublicationSteps, PublishingStore,
            WorkStep,
        },
        publication_history,
        publication_write::PublishedAgent,
    },
    work_publication::FenceError as CoreFenceError,
};
use futures_util::future::BoxFuture;
#[cfg(test)]
pub(crate) mod prepared_open_fixture;
#[cfg(test)]
mod prepared_open_ready_tests;

/// The core store's receipt of a publication that this store recorded.
pub(super) type PublicationReceipt =
    cma_core_store::agent_worker_transaction::publication_receipt::PublicationReceipt;

pub(super) async fn commit_agent_work(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
) -> Result<(), SandboxStoreError> {
    publication_transaction::commit(store, mutation, None, None, None)
        .await
        .map(|_| ())
}

pub(super) async fn commit_agent_skill_result(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    guard: &layer2_core::sandbox::store::AgentSkillResultGuard,
) -> Result<(), SandboxStoreError> {
    publication_transaction::commit(store, mutation, None, None, Some(guard))
        .await
        .map(|_| ())
}

pub(super) async fn try_publish_agent_work(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    parents: AgentWorkPublicationParents,
) -> Result<AgentWorkPublication, SandboxStoreError> {
    publication_transaction::try_publish(store, mutation, parents).await
}

pub(super) async fn commit_prepared_agent_open_ready(
    store: &MongoSandboxStore,
    mutation: AgentWorkMutation,
    observed: layer2_core::sandbox::store::PreparedAgentOpenContext,
    proof: &layer2_core::sandbox::store::AgentStartupReady,
) -> Result<bool, SandboxStoreError> {
    publication_transaction::commit(store, mutation, Some((&observed, proof)), None, None).await
}

pub(super) use publication_transaction::commit_repeated_failure;

/// What this store adds to the publication of a work step.
const PUBLICATION_STEPS: PublicationSteps<MongoSandboxStore, DurableAgentControlReceipt> =
    PublicationSteps {
        readers: READERS,
        sandbox_fields: super::sandboxes::sandbox_replacement_fields,
        prepared_rows: super::native_prepared::COLLECTION,
        hold_obligation: |store, sandbox, session| {
            Box::pin(super::native_retirement_action::fence_obligation(
                store, sandbox, session,
            ))
        },
        fence_authority,
        prepared_revision: |store, current, observed, session| {
            Box::pin(prepared_open_ready::proof_revision(
                store, current, observed, session,
            ))
        },
        settle_budget: settle_stop_budget,
        stop_parts,
        record_saved: |store, (sandbox, previous_revision), session| {
            Box::pin(super::sandbox_usage::save::record_saved(
                store,
                session,
                sandbox,
                previous_revision,
            ))
        },
        settle_first_message,
        append_event: APPEND_EVENT,
    };

/// Settle the command of a first message that one of these entries ends.
// formal: no decision — Supply the command ledger of this store.
pub(super) fn settle_first_message<'a>(
    store: &'a MongoSandboxStore,
    (current, logs): (&'a Agent, &'a [AgentLogEntry]),
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), super::agent_commands::ApplyError>> {
    use super::agent_commands::reconcile::settle_interrupted_first_message;
    Box::pin(settle_interrupted_first_message(
        store, current, logs, session,
    ))
}

/// Write the owner row of the published Agent.
// formal: blocked — Keep the category and the payload of a refused owner. | Two error types with a MongoDB driver payload | Core Store proves agent_worker_transaction::publication_apply::rules::publication_check and its order. Only the category is carried over here. | store::agent_worker_transaction::skill_result_test_support
fn fence_authority<'a>(
    store: &'a MongoSandboxStore,
    source: PublishedAgent<'a>,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), CoreFenceError>> {
    Box::pin(async move {
        #[cfg(test)]
        if numbered_publication(source.current, source.mutation, MajorOpKind::StopAgent) {
            use pending_adoption::test_hooks::{self, Boundary};
            test_hooks::stop(
                &store.agents.namespace().db,
                Boundary::BeforeInteractionFenceAuthority,
            )
            .await;
        }
        let agent = &source.mutation.agent.id;
        let fenced = store.fence_agent_effect_transaction(agent, session).await;
        fenced.map_err(|error| match error {
            FenceError::Domain(error) => CoreFenceError::Domain(error),
            FenceError::Driver(error) => CoreFenceError::Driver(error),
        })
    })
}

// formal: no decision — Supply the switches, the rows and the steps of this store.
async fn apply_publication_observed(
    store: &MongoSandboxStore,
    mutation: &AgentWorkMutation,
    observed: Option<PreparedPublication<'_>>,
    repeated_marker: Option<&AgentLogEntry>,
    history_cache: &mut publication_history::AttemptHistory,
    guards: PublicationGuards<'_>,
    scope: TransactionScope<'_>,
) -> Result<PublicationReceipt, ApplyError> {
    let publishing = PublishingStore {
        adoption: pending_adoption::adoption_store(store),
        steps: &PUBLICATION_STEPS,
        single_marker: store.retry_single_marker_enabled,
        bounded_retries: store.bounded_close_retries,
        missing_runtime_stop: store.missing_runtime_stop_enabled,
        audits: &store.retry_audits,
        notices: store.notice_publication.as_deref(),
    };
    let step = WorkStep {
        mutation,
        prepared: observed,
        repeated_marker,
        rebuild_parents: guards.rebuild_parents,
        skill_result: guards.skill_result,
        adoption: guards.adoption,
        adoption_not_selected: guards.adoption_not_selected,
        observed_connection: guards.observed_connection,
    };
    apply_publication(&publishing, &step, history_cache, scope).await
}
