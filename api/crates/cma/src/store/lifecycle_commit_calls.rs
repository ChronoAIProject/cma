//! The steps of a lifecycle commit that belong to other owners of this store.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::AdmittedOpenError;
use crate::store::agent_ownership::{CapturedFenceError, FenceError};
use cma_core_store::lifecycle_transaction::{
    checkpoint_receipt::CheckpointChildRecords,
    commit::{LifecycleCalls, LifecycleChange, LifecycleError},
    reconciliation::LifecycleReadback,
};
use cma_core_store::sandbox_transactions::retained_agents::LogAppend;
use cma_core_store::sandbox_transactions::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox, SandboxEvent};
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::agent_capacity_recovery::lineage;
use super::agent_log::scan_complete_log_with_session;
use super::agent_log_integrity::{
    audit_checkpoint, prepare_append, LogSummary, SemanticCheckpoint, TransactionLogError,
};
use super::agent_log_segments::writer_commit::{
    publish_existing, AggregateUpdate, PublicationInput, Recorded,
};
use super::agents::{agent_replacement_fields, read_agent};
use super::checkpoint_capture::{validate_and_fence_begin, validate_and_fence_begin_scoped};
use super::sandbox_events::{append_in_transaction, reconcile_event_with_snapshot_session};
use super::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use super::sandboxes::{read_sandbox, sandbox_replacement_fields};

type AuditedLog = (LogSummary, SemanticCheckpoint);

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Domain(error) => ApplyError::Domain(error),
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
    }
}

fn fence_error(error: FenceError) -> ApplyError {
    match error {
        FenceError::Domain(error) => ApplyError::Domain(error),
        FenceError::Driver(error) => ApplyError::Driver(error),
    }
}

impl LifecycleReadback for MongoSandboxStore {
    type Segment = Recorded;

    fn checkpoint_children(&self) -> CheckpointChildRecords {
        CheckpointChildRecords {
            agent: read_agent,
            workspace: super::workspaces::read_workspace,
        }
    }

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError> {
        read_sandbox(row)
    }

    fn segment_agent<'a>(&self, segment: &'a Recorded) -> &'a Agent {
        &segment.next
    }

    fn segment_matches<'a>(
        &'a self,
        segment: &'a Recorded,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(segment.matches(self.logs(), session))
    }

    fn event_matches<'a>(
        &'a self,
        event: &'a SandboxEvent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<bool, SandboxStoreError>> {
        Box::pin(async move {
            Ok(reconcile_event_with_snapshot_session(self, event, session)
                .await?
                .is_some())
        })
    }
}

fn lifecycle_calls() -> LifecycleCalls<MongoSandboxStore, AuditedLog> {
    LifecycleCalls {
        reopened_members: MongoSandboxStore::reopened_fence_members,
        open: |store, members, deadline| {
            Box::pin(async move {
                store
                    .open_admitted_session_for_members(members, deadline, "sandbox_lifecycle")
                    .await
                    .map_err(|error| match error {
                        AdmittedOpenError::Driver(error) => ApplyError::Driver(error),
                        AdmittedOpenError::Timeout => {
                            ApplyError::Domain(AdmittedOpenError::Timeout.into_store())
                        }
                    })
            })
        },
        read_agents: |store, sandbox, scope| {
            Box::pin(async move {
                lineage::agents(store, sandbox, scope)
                    .await
                    .map_err(log_error)
            })
        },
        read_workspaces: |store, sandbox, scope| {
            Box::pin(async move {
                lineage::workspaces(store, sandbox, scope)
                    .await
                    .map_err(log_error)
            })
        },
        fence_checkpoint_in_scope: |store, (current, next), agents, scope| {
            Box::pin(async move {
                validate_and_fence_begin_scoped(store, current, next, agents, scope)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        fence_checkpoint: |store, (current, next), agents, session| {
            Box::pin(async move {
                validate_and_fence_begin(store, current, next, agents, session)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        sandbox_fields: sandbox_replacement_fields,
        agent_fields: agent_replacement_fields,
        publish_segments: |store, scope, change| {
            Box::pin(async move {
                publish_existing(
                    store.logs(),
                    scope,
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
                .map_err(log_error)
            })
        },
        segment_logs: |recorded| &recorded.logs,
        read_log: |store, session, agent| {
            Box::pin(async move {
                let mut entries = Vec::new();
                let summary = scan_complete_log_with_session(
                    ScanCaller::CommandAdmission,
                    store,
                    &agent.id,
                    agent.conversation.last_seq,
                    session,
                    |entry| {
                        entries.push(entry);
                        Ok(())
                    },
                )
                .await
                .map_err(log_error)?;
                let checkpoint = audit_checkpoint(store.logs(), agent, &entries, session)
                    .await
                    .map_err(log_error)?;
                Ok((summary, checkpoint))
            })
        },
        entry_count: |(summary, _)| summary.entry_count(),
        append: |(current, next), logs, capacity, (summary, checkpoint)| {
            let semantic = checkpoint.after_append(logs, next)?;
            let prepared =
                prepare_append(current, &summary, logs, next.revision, semantic, capacity)?;
            Ok(LogAppend {
                integrity: prepared.integrity,
                documents: prepared.documents,
            })
        },
        fence_reopened_owners: |store, mutation, session| {
            Box::pin(async move {
                store
                    .fence_reopened_owners(mutation, session)
                    .await
                    .map_err(|error| match error {
                        CapturedFenceError::NeedMembers(members) => {
                            LifecycleError::NeedMembers(members)
                        }
                        CapturedFenceError::Fence(error) => fence_error(error).into(),
                    })
            })
        },
        record_saved: |store, session, sandbox, previous| {
            Box::pin(async move {
                super::sandbox_usage::save::record_saved(store, session, sandbox, previous)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        append_event: |store, session, sandbox, at, event| {
            Box::pin(async move {
                append_in_transaction(store, session, sandbox, at, event)
                    .await
                    .map_err(ApplyError::from)
            })
        },
        wait: |reader| Box::pin(wait_for_reconciliation("sandbox lifecycle commit", reader)),
    }
}

pub(super) async fn commit_lifecycle(
    store: &MongoSandboxStore,
    mutation: SandboxLifecycleMutation,
) -> Result<(), SandboxStoreError> {
    let change = LifecycleChange {
        mutation: &mutation,
        recovery: None,
    };
    store
        .core()
        .commit_lifecycle(store, change, &lifecycle_calls())
        .await
}

impl MongoSandboxStore {
    /// The receipt is bound to the context captured before provider I/O.
    pub(crate) async fn commit_runtime_recovery_quiescence(
        &self,
        ctx: &OperationContext,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        let change = LifecycleChange {
            mutation: &mutation,
            recovery: Some(ctx),
        };
        self.core()
            .commit_lifecycle(self, change, &lifecycle_calls())
            .await
    }
}

#[cfg(test)]
pub(super) async fn apply_lifecycle(
    store: &MongoSandboxStore,
    mutation: &SandboxLifecycleMutation,
    scope: super::agent_log_segments::transaction_scope::TransactionScope<'_>,
) -> Result<
    cma_core_store::lifecycle_transaction::reconciliation::LifecycleReceipt<Recorded>,
    LifecycleError,
> {
    let change = LifecycleChange {
        mutation,
        recovery: None,
    };
    store
        .core()
        .stage_lifecycle(store, change, scope, &lifecycle_calls())
        .await
}
