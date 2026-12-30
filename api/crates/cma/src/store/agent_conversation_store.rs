//! Atomic Mongo persistence for runtime conversation updates.

use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::transaction_terminal::{run_admitted, GuardedTerminal as _};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_io::{CommandClaim, InterruptBindReject};
use layer2_core::sandbox::agent_live_skills::AgentSkillInstallStatus;
use layer2_core::sandbox::store::{
    AgentConversationMutation, AgentConversationStore, SandboxStoreError,
};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
    FirstMessagePurpose, PendingAgentApprovals,
};
use layer2_core::seconds_from_rfc3339;
use mongodb::bson::doc;
use sha2::{Digest, Sha256};

use super::agent_log_integrity::{
    ensure_append_batch_size, prepare_append, AppendCapacity, TransactionLogError,
};
use super::agents::{agent_replacement_fields, read_agent};
use super::contention;
use super::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, signed, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};

#[cfg(test)]
use super::sandbox_mongo::start_transaction;

mod admission;
#[cfg(test)]
mod admission_tests;
pub(in crate::store) mod capacity_prefix;
pub(in crate::store) mod checkpoint;
#[cfg(test)]
mod checkpoint_authority_tests;
#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
pub(super) use checkpoint_tests::partial as partial_checkpoint;
use cma_core_store::cleanup_admission;
mod implementation;
mod interrupt_timing;
pub(super) use implementation::validate_mutation;
use interrupt_timing::{Stage, Timing};
#[cfg(test)]
mod mongo_contracts {
    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
    async fn c6_log_duplicate_after_unknown_commit_one_row() {
        super::implementation::mongo_cases::unknown_commit().await;
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn c6_replay_five_reconnects_handoff_exact_bytes() {
        for segmented in [false, true] {
            super::implementation::mongo_cases::reconnect(segmented).await;
        }
    }
}
pub(in crate::store) mod publication;
mod reconciliation;
use super::agent_log_segments::{conversation as scoped, transaction_scope::TransactionScope};
#[cfg(test)]
use publication::apply_mutation;
pub(in crate::store) mod reopen;
#[cfg(test)]
mod reopen_tests;

pub(super) use checkpoint::carry_fields as carry_checkpoint_fields;
#[cfg(test)]
pub(super) use reconciliation::reconcile_conversation;
use reconciliation::reconcile_conversation_after_commit;
pub(super) use reconciliation::reconcile_conversation_snapshot;

fn publish_work(store: &MongoSandboxStore, logs: &[AgentLogEntry], confirmation: &'static str) {
    crate::telemetry::work::published(logs, confirmation);
    if let Some(terminal) = logs.iter().find(|entry| {
        matches!(
            entry.kind,
            layer2_core::sandbox::AgentLogKind::TurnCompleted { .. }
                | layer2_core::sandbox::AgentLogKind::TurnFailed { .. }
                | layer2_core::sandbox::AgentLogKind::TurnInterrupted { .. }
        )
    }) {
        let _ = store.agent_turn_terminal.send(terminal.agent_id.clone());
    }
}

#[cfg_attr(test, derive(Clone))]
pub(super) struct ConversationReceipt {
    pub(super) segmented: Option<super::agent_log_segments::writer_commit::Recorded>,
    pub(super) command_dispatch: Option<layer2_core::sandbox::agent_io::CommandDispatch>,
    pub(super) agent: Agent,
    pub(super) logs: Vec<AgentLogEntry>,
}

#[derive(Debug)]
pub(super) enum ApplyError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<super::agent_ownership::FenceError> for ApplyError {
    fn from(error: super::agent_ownership::FenceError) -> Self {
        match error {
            super::agent_ownership::FenceError::Domain(error) => Self::Domain(error),
            super::agent_ownership::FenceError::Driver(error) => Self::Driver(error),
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

fn classify_write_admission<'a>(
    claim: Option<&'a CommandClaim>,
    first: Option<&AgentLogKind>,
) -> (&'static str, Timing<'a>) {
    match (claim, first) {
        (
            Some(claim),
            Some(AgentLogKind::OperationDeliveryChanged {
                operation: AgentOperationKind::Interrupt,
                state: AgentOperationDelivery::DispatchFenced,
                ..
            }),
        ) => ("agent_interrupt", Timing::new(Some(claim))),
        _ => ("agent_conversation", Timing::new(None)),
    }
}

fn commit_conversation(
    store: &MongoSandboxStore,
    mutation: AgentConversationMutation,
) -> impl std::future::Future<Output = Result<Vec<AgentLogEntry>, SandboxStoreError>> + '_ {
    Box::pin(async move {
        let (operation, mut timing) =
            classify_write_admission(mutation.command_claim.as_ref(), mutation.agent_logs.first());
        let result = commit_conversation_inner(store, &mutation, operation, &mut timing).await;
        timing.finish(&result);
        result
    })
}

async fn commit_conversation_inner(
    store: &MongoSandboxStore,
    mutation: &AgentConversationMutation,
    operation: &'static str,
    timing: &mut Timing<'_>,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let conversation = &mutation.agent.conversation;
    let writer = if mutation
        .trigger_execution_fence
        .as_ref()
        .is_some_and(|fence| fence.binding().is_onboarding())
        && conversation.first_message.as_ref().is_some_and(|first| {
            first.purpose == Some(FirstMessagePurpose::Setup)
                && first.turn_sequence == conversation.active_turn
        })
        && mutation.agent_logs.iter().any(|kind| {
            matches!(kind, AgentLogKind::TurnStarted { turn_sequence, .. }
                if Some(*turn_sequence) == conversation.active_turn)
        }) {
        "onboarding_setup"
    } else {
        "conversation"
    };
    ensure_append_batch_size(mutation.agent_logs.len())?;
    let bind_deadline = mutation
        .command_claim
        .as_ref()
        .and_then(|claim| InterruptBindReject::bind_deadline(claim.command_id.as_str()));
    let expired = || {
        InterruptBindReject::QueueExpired
            .when(bind_deadline.is_some_and(|end| tokio::time::Instant::now() >= end))
    };
    if expired() {
        return Err(SandboxStoreError::Conflict);
    }
    store.prepare_fleet_log(&mutation.agent.id).await;
    timing.enter(Stage::AgentWrites);
    let _writer = store.agent_writes.lock(&mutation.agent.id).await;
    timing.enter(Stage::PlatformGuard);
    let _platform = store.conversation_platform_guard(mutation).await;
    timing.enter(Stage::Adoption);
    let adoption = scoped::adoption::prepare_boxed(store, mutation, None).await?;
    timing.enter(Stage::MemberAdmission);
    let member = store.admitted_owner_member(&mutation.agent.id);
    let mut last_transient = None;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        timing.enter(Stage::Backoff);
        contention::backoff(attempt).await;
        timing.enter(Stage::MemberAdmission);
        if expired() {
            return Err(SandboxStoreError::Conflict);
        }
        let deadline = store_deadline();
        let deadline = bind_deadline.map_or(deadline, |bind| bind.min(deadline));
        let (mut session, admission) = match store
            .open_admitted_session(member.as_deref(), deadline, operation)
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) if expired() => {
                return Err(SandboxStoreError::Conflict)
            }
            Err(AdmittedOpenError::Timeout) => {
                InterruptBindReject::MemberAdmission.record();
                return Err(SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ));
            }
            Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => {
                timing.driver_error(&error);
                last_transient = Some(error.to_string());
                continue;
            }
            Err(AdmittedOpenError::Driver(error)) => {
                timing.driver_error(&error);
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
        };
        timing.enter(Stage::Transaction);
        let step = run_admitted(admission, || async {
            if expired() {
                return Err(SandboxStoreError::Conflict);
            }
            let mut scope = match TransactionScope::start(&mut session).await {
                Ok(scope) => scope,
                Err(error) if is_transient(&error) => {
                    timing.driver_error(&error);
                    last_transient = Some(error.to_string());
                    return Ok(None);
                }
                Err(error) => {
                    timing.driver_error(&error);
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            let applied = scoped::adoption::apply_boxed(
                scoped::PublicationSource::Conversation,
                store,
                mutation,
                None,
                None,
                adoption.as_ref(),
                &mut scope,
            )
            .await;
            scope.release();
            let receipt = match applied {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    InterruptBindReject::Publication.record();
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    timing.driver_error(&error);
                    let _ = session.abort_guarded().await;
                    if crate::store::driver_code(&error) == Some(112) {
                        let operation = match mutation.agent_logs.as_slice() {
                            [AgentLogKind::TitleSet { source, .. }]
                                if source == "owner_override" =>
                            {
                                Some("rename")
                            }
                            [AgentLogKind::SkillInstallationChanged {
                                status: AgentSkillInstallStatus::Pending,
                                ..
                            }] => Some("skill_install"),
                            [AgentLogKind::OperationDeliveryChanged {
                                operation: AgentOperationKind::UpdateSettings,
                                state: AgentOperationDelivery::DispatchFenced,
                                ..
                            }] => Some("settings"),
                            _ => None,
                        };
                        if let Some(operation) = operation {
                            tracing::debug!(
                                target: "cma::agent_manager::writer_publication",
                                parent: None,
                                agent_sha256 = %format_args!("{:x}", Sha256::digest(mutation.agent.id.as_str().as_bytes())),
                                operation,
                                failure = "known_aborted_cas",
                                "Agent writer publication transaction aborted before retry"
                            );
                        }
                    }
                    last_transient = Some(error.to_string());
                    return Ok(None);
                }
                Err(ApplyError::Driver(error)) => {
                    timing.driver_error(&error);
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            };
            admission::require_current(mutation, &mut session).await?;
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(Ok(receipt))),
                CommitOutcome::Retry(error) => {
                    timing.driver_error(&error);
                    last_transient = Some(error.to_string());
                    Ok(None)
                }
                CommitOutcome::Unknown(error) => {
                    timing.driver_error(&error);
                    Ok(Some(Err((receipt, session.operation_time(), error))))
                }
                CommitOutcome::Failed(error) => {
                    timing.driver_error(&error);
                    Err(SandboxStoreError::Unavailable(error.to_string()))
                }
            }
        })
        .await?;
        match step {
            None => continue,
            Some(Ok(receipt)) => {
                crate::telemetry::work::admission_writer_committed(
                    &receipt.agent,
                    receipt.agent.revision - 1,
                    &receipt.logs,
                    writer,
                    "committed",
                );
                publish_work(store, &receipt.logs, "committed");
                return Ok(receipt.logs);
            }
            Some(Err((receipt, op_time, error))) => {
                timing.enter(Stage::Reconciliation);
                let snapshot_time = op_time.ok_or_else(|| {
                    SandboxStoreError::Unavailable(format!(
                        "agent conversation commit remained unknown without an operation time: {error}"
                    ))
                })?;
                return publication::reconcile_unknown_commit_boxed(
                    store.clone(),
                    receipt,
                    writer,
                    snapshot_time,
                    error,
                )
                .await;
            }
        }
    }
    Err(contention::exhausted(last_transient))
}

pub(super) fn conversation_logs(
    mutation: &AgentConversationMutation,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut seq = mutation.expected_last_seq;
    let mut entries = Vec::with_capacity(mutation.agent_logs.len());
    for kind in &mutation.agent_logs {
        seq = seq
            .checked_add(1)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        entries.push(AgentLogEntry {
            agent_id: mutation.agent.id.clone(),
            seq,
            appended_at: mutation.appended_at.clone(),
            kind: kind.clone(),
        });
    }
    Ok(entries)
}

async fn replace_agent(
    store: &MongoSandboxStore,
    source: (&Agent, &mongodb::bson::Document),
    mutation: &AgentConversationMutation,
    integrity: mongodb::bson::Document,
    exact_checkpoint: Option<checkpoint::Publication<'_>>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    let (current, row) = source;
    let mut fields = agent_replacement_fields(&mutation.agent).map_err(ApplyError::Domain)?;
    crate::store::retained_choice_warning::record_confirmation(
        &mutation.agent_logs,
        row,
        &mutation.agent,
        &mut fields,
    );
    super::cancel_output_revisions::record(
        row,
        current,
        &mutation.agent,
        &mutation.agent_logs,
        &mut fields,
    );
    if let Some(value) = exact_checkpoint {
        value
            .install(row, &mut fields)
            .map_err(ApplyError::Domain)?;
    }
    fields.insert("agent_log_integrity_v1", integrity);
    fields.insert(
        "last_seq",
        signed(mutation.agent.conversation.last_seq, "agent log sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let expected_revision = signed(mutation.expected_agent_revision, "agent revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let expected_last_seq = signed(mutation.expected_last_seq, "agent log sequence")
        .map_err(SandboxStoreError::Corrupt)
        .map_err(ApplyError::Domain)?;
    let operation_lease = row
        .get("op_lease")
        .cloned()
        .unwrap_or_else(|| doc! {"$exists":false}.into());
    let generation = signed(mutation.runtime_generation, "Agent output generation")
        .map_err(SandboxStoreError::Corrupt)
        .map_err(ApplyError::Domain)?;
    let advanced = store
        .agents
        .update_one(
            doc! {
                "_id": current.id.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                "revision": expected_revision,
                "last_seq": expected_last_seq,
                "record.conversation.last_seq": expected_last_seq,
                "record.conversation.runtime_generation": generation,
                "record.conversation.conversation_id": &current.conversation.conversation_id,
                "op_lease": operation_lease,
                "status": current.status.name(),
                "channel_history_seal": { "$exists": false },
            },
            doc! { "$set": fields },
        )
        .session(session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count == 1 {
        Ok(())
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

async fn insert_logs(
    store: &MongoSandboxStore,
    logs: &[mongodb::bson::RawDocumentBuf],
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    for entry in logs {
        store
            .agent_log
            .clone_with_type::<mongodb::bson::RawDocumentBuf>()
            .insert_one(entry)
            .session(&mut *session)
            .await
            .map_err(|error| {
                if is_duplicate_key(&error) {
                    ApplyError::Domain(SandboxStoreError::SequenceConflict)
                } else {
                    ApplyError::Driver(error)
                }
            })?;
    }
    Ok(())
}

fn classify_write(error: mongodb::error::Error) -> ApplyError {
    if is_duplicate_key(&error) {
        ApplyError::Domain(SandboxStoreError::Duplicate)
    } else {
        ApplyError::Driver(error)
    }
}

async fn pending_approvals(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut session = snapshot_session(store, None).await?;
    pending_approvals_snapshot(store, id, &mut session).await
}

pub(super) mod reads;
use reads::{pending_approvals_snapshot, snapshot_session};
