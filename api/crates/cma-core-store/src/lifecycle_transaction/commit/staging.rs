//! Stage one lifecycle phase in the scope and the session of its transaction.

use super::rules::{
    active_turn_changes, change_is_written_here, checkpoint_fence_follows_scope, lifecycle_guard,
    LifecycleEvent, LifecycleGuard,
};
use super::{LifecycleCalls, LifecycleChange, LifecycleError, Step};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::agent_log_segments::writer_plan::AppendCapacity;
use crate::lifecycle_execution::cleanup::CleanupRestoreRecords;
use crate::lifecycle_transaction::checkpoint_receipt::CheckpointBeginReads;
use crate::lifecycle_transaction::integrity_write::{
    classify_aggregate_write, classify_log_write, materialize_logs,
};
use crate::lifecycle_transaction::readback_rules::first_match;
use crate::lifecycle_transaction::reconciliation::{LifecycleReadback, LifecycleReceipt};
use crate::lifecycle_transaction::segmented::{SegmentedChange, SegmentedPublisher};
use crate::sandbox_transactions::image_update_recovery::recovery_quiescence_filter;
use crate::sandbox_transactions::retained_agents::LogAppend;
use crate::sandbox_transactions::{conflict, ApplyError};
use crate::work_claim_authority::sandbox_claim;
use crate::work_lease_update::{replacement, OWN_RUNTIME_VERSIONS};
use crate::worktrees::rules::cas_matched_one;
use crate::{work_publication, CoreStore, DOCUMENT_SCHEMA_VERSION};
use cma_kit_mongo::signed;
use layer2_core::sandbox::store::{
    validate_lifecycle_mutation, SandboxLifecycleMutation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentLogEntry, Sandbox, SandboxEventKind, Workspace};
use layer2_core::{AgentId, SandboxId};
use mongodb::bson::{doc, Document, RawDocumentBuf};
use mongodb::{ClientSession, Collection};
use std::collections::BTreeMap;

/// Reads and segment publications of the other owners on one open scope.
struct ScopedSteps<'a, 'session, S: LifecycleReadback, L> {
    store: &'a S,
    scope: &'a mut TransactionScope<'session>,
    calls: &'a LifecycleCalls<S, L>,
}

impl<S: LifecycleReadback, L> CheckpointBeginReads for ScopedSteps<'_, '_, S, L> {
    // formal: no decision — Read one row by its ID in the scope.
    async fn read_row(
        &mut self,
        collection: &Collection<Document>,
        id: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.scope.find_one(collection, doc! {"_id": id}).await
    }

    // formal: no decision — Forward to the caller's reader.
    async fn read_workspaces(&mut self, sandbox: &SandboxId) -> Result<Vec<Workspace>, ApplyError> {
        (self.calls.read_workspaces)(self.store, sandbox, self.scope).await
    }
}

impl<S: LifecycleReadback, L> SegmentedPublisher for ScopedSteps<'_, '_, S, L> {
    type Recorded = S::Segment;

    // formal: no decision — Forward to the caller's encoder.
    fn replacement_fields(&self, next: &Agent) -> Result<Document, SandboxStoreError> {
        (self.calls.agent_fields)(next)
    }

    // formal: no decision — Forward to the caller's writer.
    fn publish<'a>(&'a mut self, change: SegmentedChange<'a>) -> Step<'a, S::Segment> {
        (self.calls.publish_segments)(self.store, self.scope, change)
    }
}

/// One changed Agent whose log has no segments, ready to be written.
#[doc(hidden)]
pub struct PreparedAgent<'a> {
    pub stored: &'a Agent,
    pub next: Agent,
    pub log: LogAppend,
}

/// Every log entry of a change, and the Agents that are still to be written.
#[doc(hidden)]
pub struct PreparedChanges<'a> {
    /// The stored Agents with the length of the log that was read for them.
    pub rows: Vec<(Agent, u64)>,
    pub logs: Vec<AgentLogEntry>,
    pub agents: Vec<PreparedAgent<'a>>,
}

impl CoreStore {
    /// Stage every write of the change. The caller commits or aborts.
    #[doc(hidden)]
    // formal: blocked — Fence the work, the checkpoint and the owners at their places, then write the Sandbox, its Agents, logs and events. | MongoDB transaction and lifecycle aggregates | Decided by lifecycle_transaction::commit::rules::checkpoint_fence_follows_scope. | lifecycle_commit::an_unanswered_start_stages_nothing
    pub async fn stage_lifecycle<S, L: Send>(
        &self,
        store: &S,
        change: LifecycleChange<'_>,
        mut scope: TransactionScope<'_>,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<LifecycleReceipt<S::Segment>, LifecycleError>
    where
        S: LifecycleReadback + CleanupRestoreRecords,
    {
        let mutation = change.mutation;
        store.fence(scope.session()).await?;
        let current = self
            .lifecycle_sandbox(store, &mutation.guard.sandbox_id, &mut scope)
            .await?;
        let agents = (calls.read_agents)(store, &current.id, &mut scope).await?;
        let segmented = scope
            .find_one(&self.agents(), segmented_agent_filter(&current.id))
            .await
            .map_err(ApplyError::Driver)?;
        let fence_later = checkpoint_fence_follows_scope(segmented);
        let sandboxes = (&current, &mutation.sandbox);
        // A checkpoint proof stays inside the exclusive scope. All later writes
        // still share this transaction.
        let mut checkpoint_children = None;
        if !fence_later {
            (calls.fence_checkpoint_in_scope)(store, sandboxes, &agents, &mut scope).await?;
            checkpoint_children = self
                .capture_checkpoint_children(
                    store.checkpoint_children(),
                    &mut ScopedSteps {
                        store,
                        scope: &mut scope,
                        calls,
                    },
                    &current,
                    &mutation.sandbox,
                    &agents,
                )
                .await?;
        }
        let recorded = self
            .publish_segmented_changes(
                &mut ScopedSteps {
                    store,
                    scope: &mut scope,
                    calls,
                },
                &agents,
                mutation,
            )
            .await?;
        let session = scope.release();
        if fence_later {
            (calls.fence_checkpoint)(store, sandboxes, &agents, session).await?;
        }
        let prepared = self
            .prepare_changes(store, &agents, (mutation, &recorded), session, calls)
            .await?;
        validate_lifecycle_mutation(&current, &prepared.rows, mutation)
            .map_err(ApplyError::Domain)?;
        (calls.fence_reopened_owners)(store, mutation, session).await?;
        self.advance_lifecycle_sandbox(store, &current, change, session, calls)
            .await?;
        self.write_prepared_agents(prepared.agents, session, calls)
            .await?;
        let mut events = Vec::with_capacity(mutation.events.len());
        for kind in &mutation.events {
            let at = mutation.appended_at.clone();
            events.push((calls.append_event)(store, session, &current.id, at, kind.clone()).await?);
        }
        Ok(LifecycleReceipt {
            segmented: recorded.into_values().collect(),
            sandbox: mutation.sandbox.clone(),
            agents: mutation
                .agents
                .iter()
                .map(|change| change.agent.clone())
                .collect(),
            logs: prepared.logs,
            events,
            checkpoint_children,
        })
    }

    // formal: blocked — Read and decode the Sandbox. Without its row there is none. | MongoDB driver and BSON | No choice here. | lifecycle_commit::an_unanswered_start_stages_nothing
    async fn lifecycle_sandbox<S: LifecycleReadback>(
        &self,
        store: &S,
        id: &SandboxId,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Sandbox, ApplyError> {
        let row = scope
            .find_one(&self.sandboxes(), doc! { "_id": id.as_str() })
            .await
            .map_err(ApplyError::Driver)?
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        store.read_sandbox(&row).map_err(ApplyError::Domain)
    }

    /// Read the whole log of every Agent without segments and number its new entries.
    #[doc(hidden)]
    // formal: blocked — Prepare each changed Agent in the order of the change. | MongoDB transaction and Agent aggregates | Decided by lifecycle_transaction::readback_rules::first_match, lifecycle_transaction::commit::rules::change_is_written_here and lifecycle_transaction::commit::rules::active_turn_changes. | lifecycle_commit::only_a_stored_agent_is_prepared
    pub async fn prepare_changes<'a, S: LifecycleReadback, L: Send>(
        &self,
        store: &S,
        agents: &'a [Agent],
        (mutation, recorded): (&SandboxLifecycleMutation, &BTreeMap<AgentId, S::Segment>),
        session: &mut ClientSession,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<PreparedChanges<'a>, ApplyError> {
        let mut prepared = PreparedChanges {
            rows: agents
                .iter()
                .map(|agent| (agent.clone(), agent.conversation.last_seq))
                .collect(),
            logs: Vec::new(),
            agents: Vec::new(),
        };
        for change in &mutation.agents {
            let index = first_match(
                agents,
                &change.agent.id,
                |agent: &Agent, changed: &AgentId| agent.id == *changed,
            )
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
            let stored = &agents[index];
            let segments = recorded.get(&stored.id).map(calls.segment_logs);
            prepared
                .logs
                .extend(segments.into_iter().flatten().cloned());
            if !change_is_written_here(segments) {
                continue;
            }
            let log = (calls.read_log)(store, session, stored).await?;
            let mut entries = materialize_logs(
                &stored.id,
                stored.conversation.last_seq,
                &change.logs,
                &mutation.appended_at,
            )
            .map_err(ApplyError::Domain)?;
            let mut next = change.agent.clone();
            if active_turn_changes(
                stored.conversation.active_turn,
                next.conversation.active_turn,
            ) {
                self.finish_lifecycle_text(stored, &mut next, &mut entries, session)
                    .await?;
            }
            prepared.rows[index].1 = (calls.entry_count)(&log);
            let log = (calls.append)(
                (stored, &next),
                &entries,
                AppendCapacity::StopOrFailure,
                log,
            )
            .map_err(ApplyError::Domain)?;
            prepared.agents.push(PreparedAgent { stored, next, log });
            prepared.logs.extend(entries);
        }
        Ok(prepared)
    }

    /// Replace the Sandbox under its guard and meter the written revision.
    #[doc(hidden)]
    // formal: blocked — Build the guard and the replacement, write them and refuse a row that did not match. | MongoDB driver and BSON | Decided by worktrees::rules::cas_matched_one. | lifecycle_commit::an_unanswered_write_advances_nothing
    pub async fn advance_lifecycle_sandbox<S: LifecycleReadback + CleanupRestoreRecords, L>(
        &self,
        store: &S,
        current: &Sandbox,
        change: LifecycleChange<'_>,
        session: &mut ClientSession,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<(), ApplyError> {
        let next = &change.mutation.sandbox;
        let filter = store.versioned(lifecycle_filter(current, change)?);
        let fields = (calls.sandbox_fields)(next).map_err(ApplyError::Domain)?;
        let advanced = self
            .sandboxes()
            .update_one(filter, replacement(fields, OWN_RUNTIME_VERSIONS))
            .session(&mut *session)
            .await
            .map_err(classify_aggregate_write)?;
        if !cas_matched_one(advanced.matched_count) {
            return Err(conflict());
        }
        (calls.record_saved)(store, session, next, current.revision).await
    }

    /// Write every prepared Agent first, then all their new log entries.
    // formal: blocked — Write the rows in the order of the change, then the entries in the same order. | MongoDB driver and BSON | No choice here. A failed write ends the transaction. | lifecycle_commit::an_unanswered_write_advances_nothing
    async fn write_prepared_agents<S: LifecycleReadback, L>(
        &self,
        agents: Vec<PreparedAgent<'_>>,
        session: &mut ClientSession,
        calls: &LifecycleCalls<S, L>,
    ) -> Result<(), ApplyError> {
        let mut entries = Vec::new();
        for PreparedAgent { stored, next, log } in agents {
            entries.extend(log.documents);
            let fields = (calls.agent_fields)(&next).map_err(ApplyError::Domain)?;
            self.advance_lifecycle_agent(stored, &next, fields, log.integrity, session)
                .await?;
        }
        let logs = self.agent_log_rows().clone_with_type::<RawDocumentBuf>();
        for entry in &entries {
            logs.insert_one(entry)
                .session(&mut *session)
                .await
                .map_err(classify_log_write)?;
        }
        Ok(())
    }
}

/// An Agent whose log is kept in segments, or in a format of a later schema.
#[doc(hidden)]
// formal: blocked — Name an Agent of one Sandbox whose log has segments. | BSON | No choice here. The filter holds the comparison. | lifecycle_commit::a_segmented_log_fences_its_checkpoint_first
pub fn segmented_agent_filter(sandbox: &SandboxId) -> Document {
    doc! {
        "sandbox_id": sandbox.as_str(),
        "$or": [
            {"document_schema_version": {"$ne": DOCUMENT_SCHEMA_VERSION}},
            {"agent_log_format": {"$exists": true}},
        ],
    }
}

/// The event under the name that the rules decide. A new kind has to be placed here.
#[doc(hidden)]
// formal: blocked — Name the stored event of Layer 2. | Serde JSON value carried by SandboxEventKind | Decided by lifecycle_transaction::commit::rules::lifecycle_guard. | lifecycle_commit::the_ending_event_counts_wherever_it_stands
pub fn lifecycle_event(event: &SandboxEventKind) -> LifecycleEvent {
    match event {
        SandboxEventKind::RuntimeRecoveryQuiesced { .. } => LifecycleEvent::RecoveryQuiesced,
        SandboxEventKind::Created
        | SandboxEventKind::StatusChanged { .. }
        | SandboxEventKind::WorkspaceCreated { .. }
        | SandboxEventKind::WorkspaceReady { .. }
        | SandboxEventKind::WorkspaceFailed { .. }
        | SandboxEventKind::WorkspaceRemoved { .. }
        | SandboxEventKind::WorktreeCreated { .. }
        | SandboxEventKind::WorktreeRemoved { .. }
        | SandboxEventKind::AgentCreated { .. }
        | SandboxEventKind::AgentStatusChanged { .. }
        | SandboxEventKind::AgentDeleted { .. }
        | SandboxEventKind::CredentialChanged { .. }
        | SandboxEventKind::CredentialRenewalApprovalRequired { .. }
        | SandboxEventKind::ServiceAccessGranted { .. }
        | SandboxEventKind::ServiceAccessRevised { .. }
        | SandboxEventKind::RuntimeRecoveryAdmitted { .. }
        | SandboxEventKind::PauseCancellationRequested { .. }
        | SandboxEventKind::RecoveryPauseCancelled { .. }
        | SandboxEventKind::Revived
        | SandboxEventKind::HomeRestored { .. }
        | SandboxEventKind::Rotated { .. }
        | SandboxEventKind::Failed { .. }
        | SandboxEventKind::Historical(_) => LifecycleEvent::Other,
    }
}

/// What the stored Sandbox must still hold.
#[doc(hidden)]
// formal: core — Name the revision, and add the operation or the claim that this change needs. | lifecycle_transaction::commit::rules::lifecycle_guard
pub fn lifecycle_filter(
    current: &Sandbox,
    change: LifecycleChange<'_>,
) -> Result<Document, ApplyError> {
    let revision = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "revision": signed(current.revision, "sandbox lifecycle revision")
            .map_err(|_| conflict())?,
    };
    let transition = current.admitted_retained_runtime_transition().is_some();
    let guard = lifecycle_guard(
        &change.mutation.events,
        lifecycle_event,
        change.recovery.is_some(),
        transition,
    );
    let filter = match (guard, change.recovery) {
        (LifecycleGuard::Recovery, Some(ctx)) => {
            recovery_quiescence_filter(ctx, current, revision).map_err(ApplyError::Domain)?
        }
        // A retained transition holds its original, unexpired claim even when
        // renewable work is disabled on this worker.
        (LifecycleGuard::Claim, _) => {
            doc! {"$and": [revision, sandbox_claim(current).map_err(ApplyError::Domain)?]}
        }
        (LifecycleGuard::Revision, _) => revision,
        (LifecycleGuard::Refuse | LifecycleGuard::Recovery, _) => return Err(conflict()),
    };
    work_publication::sandbox(filter, current.id.as_str()).map_err(ApplyError::Domain)
}
