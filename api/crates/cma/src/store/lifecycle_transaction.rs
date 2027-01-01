//! Atomic Mongo publication for one sandbox lifecycle phase.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::agent_ownership::{CapturedFenceError, FenceError};
use crate::store::transaction_terminal::{run_admitted, GuardedTerminal as _};
use cma_core_store::sandbox_transactions::image_update_recovery::recovery_quiescence_filter;
use std::collections::{BTreeMap, BTreeSet};

use cma_core_store::lifecycle_transaction::{
    checkpoint_receipt::{CheckpointBeginReads, CheckpointChildRecords},
    integrity_write::{classify_aggregate_write, classify_log_write, materialize_logs},
    reconciliation::{LifecycleReadback, LifecycleReceipt as CoreReceipt},
    reopen_refusal::{admitted_refusal_member, RefusalFenceError, ReopenRefusalRecords},
    segmented::{SegmentedChange, SegmentedPublisher},
};

use cma_core_store::sandbox_transactions::ApplyError as StoreError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{
    validate_lifecycle_mutation, ReopenRefusalFence, SandboxLifecycleMutation, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEvent, SandboxEventKind};
use mongodb::bson::{doc, Timestamp};

use super::agent_log::scan_complete_log_with_session;
use super::agent_log_integrity::{prepare_append, AppendCapacity, TransactionLogError};
use super::agent_log_segments::transaction_scope::{StoreScope, TransactionScope};
use super::agent_log_segments::writer_commit::{self, AggregateUpdate, PublicationInput, Recorded};
use super::agents::{agent_replacement_fields, read_agent};
use super::sandbox_events::{
    append_in_transaction, reconcile_event_with_snapshot_session, TransactionEventError,
};
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, wait_for_reconciliation, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_core_store::lifecycle_execution::agents::LifecycleLoadError;

const CHECKPOINT_CHILDREN: CheckpointChildRecords = CheckpointChildRecords {
    agent: read_agent,
    workspace: super::workspaces::read_workspace,
};

struct BeginReads<'a, 'session> {
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'session>,
}

impl CheckpointBeginReads for BeginReads<'_, '_> {
    async fn read_row(
        &mut self,
        collection: &mongodb::Collection<mongodb::bson::Document>,
        id: &str,
    ) -> mongodb::error::Result<Option<mongodb::bson::Document>> {
        self.scope.find_one(collection, doc! {"_id": id}).await
    }

    async fn read_workspaces(
        &mut self,
        sandbox: &layer2_core::SandboxId,
    ) -> Result<
        Vec<layer2_core::sandbox::Workspace>,
        cma_core_store::sandbox_transactions::ApplyError,
    > {
        use cma_core_store::sandbox_transactions::ApplyError as StoreError;
        super::agent_capacity_recovery::lineage::workspaces(self.store.core(), sandbox, self.scope)
            .await
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => StoreError::Domain(error),
                TransactionLogError::Driver(error) => StoreError::Driver(error),
            })
    }
}

impl SegmentedPublisher for BeginReads<'_, '_> {
    type Recorded = Recorded;

    fn replacement_fields(
        &self,
        next: &Agent,
    ) -> Result<mongodb::bson::Document, SandboxStoreError> {
        agent_replacement_fields(next)
    }

    fn publish<'a>(
        &'a mut self,
        change: SegmentedChange<'a>,
    ) -> BoxFuture<'a, Result<Recorded, StoreError>> {
        Box::pin(async move {
            writer_commit::publish_existing(
                self.store.logs(),
                self.scope,
                PublicationInput {
                    operation: &change.operation,
                    current: change.current,
                    next: &change.next,
                    logs: &change.logs,
                    capacity: change.capacity,
                    result_digest: change.result_digest,
                },
                AggregateUpdate {
                    filter: change.filter,
                    fields: change.fields,
                },
            )
            .await
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => StoreError::Domain(error),
                TransactionLogError::Driver(error) => StoreError::Driver(error),
            })
        })
    }
}

pub(super) type LifecycleReceipt = CoreReceipt<Recorded>;

impl LifecycleReadback for MongoSandboxStore {
    type Segment = Recorded;

    fn checkpoint_children(&self) -> CheckpointChildRecords {
        CHECKPOINT_CHILDREN
    }

    fn read_sandbox(&self, row: &mongodb::bson::Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn segment_agent<'a>(&self, segment: &'a Recorded) -> &'a Agent {
        &segment.next
    }

    fn segment_matches<'a>(
        &'a self,
        segment: &'a Recorded,
        session: &'a mut mongodb::ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(segment.matches(self.logs(), session))
    }

    fn event_matches<'a>(
        &'a self,
        event: &'a SandboxEvent,
        session: &'a mut mongodb::ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(async move {
            Ok(reconcile_event_with_snapshot_session(self, event, session)
                .await?
                .is_some())
        })
    }
}

/// Read an unknown commit back under the shared reconciliation deadline.
async fn reconcile_unknown(
    store: &MongoSandboxStore,
    receipt: LifecycleReceipt,
    operation_time: Option<Timestamp>,
    error: mongodb::error::Error,
) -> Result<(), SandboxStoreError> {
    let commit_error = error.to_string();
    let reader = store.core().lifecycle_commit_reader(
        store.clone(),
        receipt,
        operation_time,
        &commit_error,
    )?;
    wait_for_reconciliation("sandbox lifecycle commit", reader)
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {commit_error}"))
        })?
}

#[derive(Debug)]
pub(super) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
    NeedMembers(Vec<String>),
}

impl From<StoreError> for ApplyError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Domain(error) => Self::Domain(error),
            StoreError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<CapturedFenceError> for ApplyError {
    fn from(error: CapturedFenceError) -> Self {
        match error {
            CapturedFenceError::NeedMembers(members) => Self::NeedMembers(members),
            CapturedFenceError::Fence(FenceError::Domain(error)) => Self::Domain(error),
            CapturedFenceError::Fence(FenceError::Driver(error)) => Self::Driver(error),
        }
    }
}

impl From<RefusalFenceError> for ApplyError {
    fn from(error: RefusalFenceError) -> Self {
        match error {
            RefusalFenceError::Apply(error) => error.into(),
            RefusalFenceError::NeedMember(member) => Self::NeedMembers(vec![member]),
        }
    }
}

impl ReopenRefusalRecords for MongoSandboxStore {
    fn records_owners(&self) -> bool {
        self.agent_ownership.is_some()
    }

    fn admits_member(&self, instance: &str) -> bool {
        self.agent_ownership
            .as_deref()
            .is_some_and(|ownership| ownership.uses_member_admission(instance))
    }

    fn fence_owner<'a>(
        &'a self,
        owner: &'a layer2_core::agent_ownership::OwnershipToken,
        session: &'a mut mongodb::ClientSession,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            let Some(ownership) = self.agent_ownership.as_deref() else {
                return Err(StoreError::Domain(SandboxStoreError::Conflict));
            };
            ownership
                .fence_transaction_typed(owner, session)
                .await
                .map_err(|error| match error {
                    FenceError::Domain(error) => StoreError::Domain(error),
                    FenceError::Driver(error) => StoreError::Driver(error),
                })
        })
    }

    fn records_lanes(&self) -> bool {
        self.released_lanes.is_some()
    }

    fn fence_lane<'a>(
        &'a self,
        released: &'a layer3_adapter::ReleasedRuntime,
        lane: layer2_core::released_runtime::ReleasedLane,
        session: &'a mut mongodb::ClientSession,
    ) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            let Some(lanes) = &self.released_lanes else {
                return Err(StoreError::Domain(SandboxStoreError::Conflict));
            };
            lanes
                .fence_snapshot(released, lane, session)
                .await
                .and_then(|fence| fence.held())
                .map_err(StoreError::Domain)
        })
    }

    fn read_agent(&self, row: &mongodb::bson::Document) -> Result<Agent, SandboxStoreError> {
        read_agent(row)
    }
}

impl From<LifecycleLoadError> for ApplyError {
    fn from(error: LifecycleLoadError) -> Self {
        match error {
            LifecycleLoadError::Domain(error) => Self::Domain(error),
            LifecycleLoadError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionEventError> for ApplyError {
    fn from(error: TransactionEventError) -> Self {
        match error {
            TransactionEventError::Domain(error) => Self::Domain(error),
            TransactionEventError::Driver(error) => Self::Driver(error),
        }
    }
}

impl From<TransactionLogError> for ApplyError {
    fn from(error: TransactionLogError) -> Self {
        match error {
            TransactionLogError::Domain(error) => Self::Domain(error),
            TransactionLogError::Driver(error) => Self::Driver(error),
        }
    }
}

pub(super) async fn commit_lifecycle(
    store: &MongoSandboxStore,
    mutation: SandboxLifecycleMutation,
    refusal: Option<ReopenRefusalFence>,
) -> Result<(), SandboxStoreError> {
    commit_lifecycle_with_recovery(store, mutation, refusal, None).await
}

impl MongoSandboxStore {
    /// The receipt is bound to the context captured before provider I/O.
    pub(crate) async fn commit_runtime_recovery_quiescence(
        &self,
        ctx: &OperationContext,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        commit_lifecycle_with_recovery(self, mutation, None, Some(ctx)).await
    }
}

async fn commit_lifecycle_with_recovery(
    store: &MongoSandboxStore,
    mutation: SandboxLifecycleMutation,
    refusal: Option<ReopenRefusalFence>,
    recovery: Option<&OperationContext>,
) -> Result<(), SandboxStoreError> {
    enum Step {
        Committed,
        Retry,
        NeedMembers(Vec<String>),
        Unknown(LifecycleReceipt, Option<Timestamp>, mongodb::error::Error),
    }
    let mut target_members: BTreeSet<String> = store
        .reopened_fence_members(&mutation)
        .into_iter()
        .collect();
    target_members.extend(
        refusal
            .as_ref()
            .and_then(|refusal| admitted_refusal_member(store, refusal)),
    );
    let deadline = store_deadline();
    let mut last_transient = None;
    let mut attempt = 0usize;
    let mut member_refreshes = 0usize;
    let mut backoff = false;
    while attempt < TRANSACTION_ATTEMPTS {
        if backoff {
            // A competing writer needs time to settle; a yield alone can burn attempts.
            tokio::time::sleep(std::time::Duration::from_millis(10 << (attempt - 1).min(3))).await;
            backoff = false;
        }
        let (mut session, admission) = {
            let members: Vec<&str> = target_members.iter().map(String::as_str).collect();
            match store
                .open_admitted_session_for_members(&members, deadline, "sandbox_lifecycle")
                .await
            {
                Ok(opened) => opened,
                Err(AdmittedOpenError::Timeout) => {
                    return Err(AdmittedOpenError::Timeout.into_store())
                }
                Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    attempt += 1;
                    backoff = true;
                    continue;
                }
                Err(AdmittedOpenError::Driver(error)) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        };
        let step = run_admitted(admission, || async {
            let scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    return Ok(Step::Retry);
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string())),
            };
            let receipt =
                match apply_fenced_lifecycle(store, &mutation, scope, refusal.as_ref(), recovery)
                    .await
                {
                    Ok(receipt) => receipt,
                    Err(ApplyError::NeedMembers(missing)) => {
                        let _ = session.abort_guarded().await;
                        return Ok(Step::NeedMembers(missing));
                    }
                    Err(ApplyError::Domain(error)) => {
                        let _ = session.abort_guarded().await;
                        return Err(error);
                    }
                    Err(ApplyError::Driver(error)) if is_transient(&error) => {
                        let _ = session.abort_guarded().await;
                        last_transient = Some(error.to_string());
                        return Ok(Step::Retry);
                    }
                    Err(ApplyError::Driver(error)) => {
                        let _ = session.abort_guarded().await;
                        return Err(SandboxStoreError::Unavailable(error.to_string()));
                    }
                };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Step::Committed),
                CommitOutcome::Retry(error) => {
                    last_transient = Some(error.to_string());
                    Ok(Step::Retry)
                }
                CommitOutcome::Unknown(error) => {
                    Ok(Step::Unknown(receipt, session.operation_time(), error))
                }
                CommitOutcome::Failed(error) => {
                    Err(SandboxStoreError::Unavailable(error.to_string()))
                }
            }
        })
        .await?;
        match step {
            Step::Committed => return Ok(()),
            Step::Retry => {
                attempt += 1;
                backoff = true;
            }
            Step::NeedMembers(missing) => {
                member_refreshes += 1;
                if member_refreshes > TRANSACTION_ATTEMPTS {
                    return Err(SandboxStoreError::Conflict);
                }
                target_members.extend(missing);
            }
            Step::Unknown(receipt, op_time, error) => {
                return reconcile_unknown(store, receipt, op_time, error).await;
            }
        }
    }
    // Every path reaching here either failed before commit or was explicitly
    // aborted by Mongo. Unknown commits return through reconciliation above.
    // Expose definite contention so the worker can release only its unchanged
    // lifecycle lease and re-observe; do not strand the long capture lease.
    tracing::warn!(
        reason = last_transient.as_deref().unwrap_or("no driver result"),
        "Sandbox lifecycle contention exhausted the bounded retry budget"
    );
    Err(SandboxStoreError::Conflict)
}

#[cfg(test)]
pub(super) async fn apply_lifecycle(
    store: &MongoSandboxStore,
    mutation: &SandboxLifecycleMutation,
    scope: TransactionScope<'_>,
    refusal: Option<&ReopenRefusalFence>,
) -> Result<LifecycleReceipt, ApplyError> {
    apply_fenced_lifecycle(store, mutation, scope, refusal, None).await
}

async fn apply_fenced_lifecycle(
    store: &MongoSandboxStore,
    mutation: &SandboxLifecycleMutation,
    mut scope: TransactionScope<'_>,
    refusal: Option<&ReopenRefusalFence>,
    recovery: Option<&OperationContext>,
) -> Result<LifecycleReceipt, ApplyError> {
    scope
        .fence_ordinary_work(store)
        .await
        .map_err(|error| match error {
            super::work_publication::FenceError::Domain(error) => ApplyError::Domain(error),
            super::work_publication::FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    let current = load_sandbox(store, &mutation.guard.sandbox_id, &mut scope).await?;
    let agents = super::agent_capacity_recovery::lineage::agents(
        store.core(),
        &current.id,
        &mut scope,
        read_agent,
    )
    .await?;
    let segmented = scope
        .find_one(
            &store.agents,
            doc! {
                "sandbox_id": current.id.as_str(),
                "$or": [{"document_schema_version": {"$ne": DOCUMENT_SCHEMA_VERSION}},
                    {"agent_log_format": {"$exists": true}}],
            },
        )
        .await
        .map_err(ApplyError::Driver)?
        .is_some();
    if segmented {
        super::checkpoint_capture::validate_and_fence_begin_scoped(
            store,
            &current,
            &mutation.sandbox,
            &agents,
            &mut scope,
        )
        .await?;
    }
    let checkpoint_children = if segmented {
        store
            .core()
            .capture_checkpoint_children(
                CHECKPOINT_CHILDREN,
                &mut BeginReads {
                    store,
                    scope: &mut scope,
                },
                &current,
                &mutation.sandbox,
                &agents,
            )
            .await?
    } else {
        None
    };
    // Checkpoint proofs remain inside the exclusive scope. The completed
    // checkpoint fence and all later domain writes still share this transaction;
    // any later validation/write error is aborted by the root above.
    let segment_receipts = store
        .core()
        .publish_segmented_changes(
            &mut BeginReads {
                store,
                scope: &mut scope,
            },
            &agents,
            mutation,
        )
        .await?;
    let session = scope.release();
    if let Some(refusal) = refusal {
        store
            .core()
            .fence_reopen_refusal(store, &current, refusal, session)
            .await?;
    }
    if !segmented {
        super::checkpoint_capture::validate_and_fence_begin(
            store,
            &current,
            &mutation.sandbox,
            &agents,
            session,
        )
        .await?;
    }
    let by_id = agents
        .iter()
        .map(|agent| (agent.id.clone(), agent))
        .collect::<BTreeMap<_, _>>();
    let mut rows = agents
        .iter()
        .cloned()
        .map(|agent| {
            let last_seq = agent.conversation.last_seq;
            (agent, last_seq)
        })
        .collect::<Vec<_>>();
    let mut logs = Vec::new();
    let mut encoded_logs = Vec::new();
    let mut integrity_by_id = BTreeMap::new();
    for change in &mutation.agents {
        let stored = by_id
            .get(&change.agent.id)
            .copied()
            .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
        if let Some(recorded) = segment_receipts.get(&stored.id) {
            logs.extend(recorded.logs.iter().cloned());
            continue;
        }
        let mut prior_entries = Vec::new();
        let complete = scan_complete_log_with_session(
            ScanCaller::CommandAdmission,
            store,
            &stored.id,
            stored.conversation.last_seq,
            session,
            |entry| {
                prior_entries.push(entry);
                Ok(())
            },
        )
        .await?;
        let complete = complete.with_semantic(
            crate::store::agent_log_integrity::audit_checkpoint(
                store.logs(),
                stored,
                &prior_entries,
                session,
            )
            .await?,
        );
        let mut batch = materialize_logs(
            &stored.id,
            stored.conversation.last_seq,
            &change.logs,
            &mutation.appended_at,
        )
        .map_err(ApplyError::Domain)?;
        let mut next = change.agent.clone();
        if stored.conversation.active_turn != next.conversation.active_turn {
            store
                .core()
                .finish_lifecycle_text(stored, &mut next, &mut batch, session)
                .await?;
        }

        let row = rows
            .iter_mut()
            .find(|(agent, _)| agent.id == stored.id)
            .expect("loaded lifecycle agent has a validation row");
        row.1 = complete.entry_count();
        let semantic =
            complete
                .semantic()
                .cloned()
                .ok_or(ApplyError::Domain(SandboxStoreError::Corrupt(
                    "lifecycle scan did not produce semantic checkpoint".into(),
                )))?;
        let next_semantic = semantic
            .after_append(&batch, &next)
            .map_err(ApplyError::Domain)?;
        integrity_by_id.insert(
            stored.id.clone(),
            (
                prepare_append(
                    stored,
                    &complete,
                    &batch,
                    next.revision,
                    next_semantic,
                    AppendCapacity::StopOrFailure,
                )
                .map_err(ApplyError::Domain)?,
                next,
            ),
        );
        logs.extend(batch);
    }
    validate_lifecycle_mutation(&current, &rows, mutation).map_err(ApplyError::Domain)?;
    store.fence_reopened_owners(mutation, session).await?;

    advance_sandbox(store, &current, mutation, recovery, session).await?;
    for change in &mutation.agents {
        let stored = by_id
            .get(&change.agent.id)
            .copied()
            .expect("validated lifecycle agent exists");
        if segment_receipts.contains_key(&stored.id) {
            continue;
        }
        let (integrity, next) = integrity_by_id
            .remove(&stored.id)
            .ok_or(ApplyError::Domain(SandboxStoreError::Corrupt(
                "lifecycle integrity receipt missing".into(),
            )))?;
        encoded_logs.extend(integrity.documents);
        let fields = agent_replacement_fields(&next).map_err(ApplyError::Domain)?;
        store
            .core()
            .advance_lifecycle_agent(stored, &next, fields, integrity.integrity, session)
            .await?;
    }
    for entry in &encoded_logs {
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_one(entry)
            .session(&mut *session)
            .await
            .map_err(classify_log_write)?;
    }
    let mut events = Vec::with_capacity(mutation.events.len());
    for kind in &mutation.events {
        events.push(
            append_in_transaction(
                store,
                session,
                &current.id,
                mutation.appended_at.clone(),
                kind.clone(),
            )
            .await?,
        );
    }
    Ok(LifecycleReceipt {
        segmented: segment_receipts.into_values().collect(),
        sandbox: mutation.sandbox.clone(),
        agents: mutation
            .agents
            .iter()
            .map(|change| change.agent.clone())
            .collect(),
        logs,
        events,
        checkpoint_children,
    })
}

async fn load_sandbox(
    store: &MongoSandboxStore,
    id: &layer2_core::SandboxId,
    scope: &mut TransactionScope<'_>,
) -> Result<Sandbox, ApplyError> {
    scope
        .find_one(&store.sandboxes, doc! { "_id": id.as_str() })
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(read_sandbox)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))
}

async fn advance_sandbox(
    store: &MongoSandboxStore,
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
    recovery: Option<&OperationContext>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let next = &mutation.sandbox;
    let mut filter = doc! {
        "_id": current.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "revision": signed(current.revision, "sandbox lifecycle revision")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
    };
    let has_recovery_receipt = mutation
        .events
        .iter()
        .any(|event| matches!(event, SandboxEventKind::RuntimeRecoveryQuiesced { .. }));
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    if has_recovery_receipt != recovery.is_some() {
        return Err(conflict());
    }
    if let Some(ctx) = recovery {
        filter = recovery_quiescence_filter(ctx, current, filter).map_err(ApplyError::Domain)?;
    } else if current.admitted_retained_runtime_transition().is_some() {
        // A retained transition must hold its original, unexpired claim even
        // when renewable work is disabled on this worker.
        let claim = crate::store::work_claim_authority::sandbox_claim(current)
            .map_err(ApplyError::Domain)?;
        filter = doc! {"$and":[filter, claim]};
    }
    let advanced = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(
                crate::store::work_publication::sandbox(filter, current.id.as_str())
                    .map_err(ApplyError::Domain)?,
            ),
            crate::store::work_lease_update::replacement(
                sandbox_replacement_fields(next).map_err(ApplyError::Domain)?,
            ),
        )
        .session(&mut *session)
        .await
        .map_err(classify_aggregate_write)?;
    if advanced.matched_count == 1 {
        crate::store::sandbox_usage::save::record_saved(store, session, next, current.revision)
            .await?;
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}
