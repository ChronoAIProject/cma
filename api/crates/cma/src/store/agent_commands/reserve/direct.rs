//! Single-transaction personal-owner command reservation:
//! RTT 1: batched lineage/standing/claim/ledger read (overlapped with read-only
//!        linearizable standing and immutable custody confirmation)
//! RTT 2: ordered bulkWrite fencing the Agent, advancing order, inserting
//!        audit + command + outer claim (no owner-wide write lock)
//! RTT 3: `commitTransaction`

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use layer2_core::admission::AdmissionCause;
use layer2_core::resource_access::{ResourceLineage, ResourceTarget};
use layer2_core::sandbox::agent_io::{
    validate_command_reservation, validate_command_reservation_policy, AdmittedAgentCommand,
    AgentCommand, CommandAuthorizationAudit, CommandAuthorizationEffect, CommandLedgerError,
    CommandReservationResult, DirectAuthorityConfirmation, DirectPersonalCommandOutcome,
    DirectPersonalCommandRequest,
};
use layer2_core::sandbox::lifecycle::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};
use layer2_core::SandboxId;
use mongodb::error::{ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::ClientSession;
use tokio::time::Instant;

use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::transaction_terminal::{GuardedTerminal as _, KillOnDrop};

use super::super::super::agents::read_agent;
use super::super::super::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_duplicate_key, is_transient, require_version,
    start_read_first_transaction, transient_retry_delay, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use super::super::super::sandboxes::read_sandbox;
use super::super::super::workspaces::read_workspace;
use super::super::super::worktrees::read_worktree;
use super::super::retry::{completed_claim_document, confirm_claim_commit};
use super::super::ApplyError;
use super::bulk_write::{self, OrderWrite, ReservationWrites};
use super::direct_snapshot::{self, DirectSnapshot};
use super::fences::{self, ParentFenceContext};

const DIRECT_TXN_ATTEMPTS: usize = TRANSACTION_ATTEMPTS + 3;
const WRITE_CONFLICT: i32 = 112;

enum DirectError {
    AccountDeletionInProgress,
    Fallback,
    Driver(mongodb::error::Error),
}

pub(in crate::store::agent_commands) async fn run(
    store: &MongoSandboxStore,
    mut request: DirectPersonalCommandRequest,
) -> Result<DirectPersonalCommandOutcome, CommandLedgerError> {
    let mut observation = crate::telemetry::work::Admission::new("reserve_command");
    let outcome = async {
        let _platform = match request.command {
            AgentCommand::Message { .. } => store.platform_write_guard().await,
            _ => None,
        };
        let scope = request.scope();
        let mut confirm = request
            .confirm_authority
            .get_mut()
            .expect("confirm_authority lock")
            .take();
        let mut authority_confirmed = false;
        let ceiling = Instant::now() + Duration::from_secs(5);
        let deadline = request
            .authority_deadline
            .map_or(ceiling, |limit| limit.min(ceiling));
        for attempt in 0..DIRECT_TXN_ATTEMPTS {
            let now = Instant::now();
            if now >= deadline {
                return Ok((DirectPersonalCommandOutcome::Fallback, None));
            }
            if attempt > 0 {
                let delay = direct_retry_delay(attempt).min(deadline - now);
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                if Instant::now() >= deadline {
                    return Ok((DirectPersonalCommandOutcome::Fallback, None));
                }
            }
            if !request.authority_is_live() {
                return Ok((DirectPersonalCommandOutcome::Fallback, None));
            }
            let mut session = store
                .client
                .start_session()
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            start_read_first_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let cleanup = KillOnDrop::arm(&session);
            let step = apply_once(
                store,
                &request,
                &scope,
                &mut confirm,
                &mut authority_confirmed,
                &mut session,
            )
            .await;
            match step {
                Ok((record, sandbox_id)) => {
                    if !request.authority_is_live() {
                        let _ = session.abort_guarded().await;
                        cleanup.disarm();
                        return Ok((DirectPersonalCommandOutcome::Fallback, None));
                    }
                    cleanup.disarm();
                    match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => {
                            tracing::debug!(
                                command_id = %record.receipt.envelope.command_id,
                                response_id = ?record.receipt.response_id,
                                admitted_at = %record.receipt.admitted_at,
                                command_order = record.receipt.agent_order,
                                disposition = "admitted_direct",
                                status = ?record.status,
                                "Confirmed direct command receipt"
                            );
                            return Ok((
                                DirectPersonalCommandOutcome::Committed(Box::new(record)),
                                Some(sandbox_id),
                            ));
                        }
                        CommitOutcome::Retry(_) => continue,
                        CommitOutcome::Unknown(_) => {
                            if confirm_claim_commit(store, &request.claim, deadline).await {
                                return Ok((
                                    DirectPersonalCommandOutcome::Committed(Box::new(record)),
                                    Some(sandbox_id),
                                ));
                            }
                            return Err(CommandLedgerError::Unavailable);
                        }
                        CommitOutcome::Failed(_) => return Err(CommandLedgerError::Unavailable),
                    }
                }
                Err(DirectError::AccountDeletionInProgress) => {
                    let _ = session.abort_guarded().await;
                    cleanup.disarm();
                    return Ok((
                        DirectPersonalCommandOutcome::AccountDeletionInProgress,
                        None,
                    ));
                }
                Err(DirectError::Fallback) => {
                    let _ = session.abort_guarded().await;
                    cleanup.disarm();
                    return Ok((DirectPersonalCommandOutcome::Fallback, None));
                }
                Err(DirectError::Driver(error)) => {
                    let retryable = is_confirmed_body_retry(&error)
                        || (!error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
                            && is_duplicate_key(&error));
                    if is_confirmed_write_conflict(&error) {
                        cleanup.disarm();
                        drop(session);
                    } else {
                        let _ = session.abort_guarded().await;
                        cleanup.disarm();
                    }
                    if retryable {
                        continue;
                    }
                    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
                        return Err(CommandLedgerError::Unavailable);
                    }
                    return Ok((DirectPersonalCommandOutcome::Fallback, None));
                }
            }
        }
        Ok((DirectPersonalCommandOutcome::Fallback, None))
    }
    .await;
    match outcome {
        Ok((DirectPersonalCommandOutcome::Committed(record), sandbox_id)) => {
            let created = Ok(CommandReservationResult::Created(record));
            observation.reservation(&created);
            let Ok(CommandReservationResult::Created(record)) = created else {
                unreachable!()
            };
            if let Some(sandbox_id) = &sandbox_id {
                store.notify_agent_command_admitted_for_sandbox(sandbox_id);
            }
            Ok(DirectPersonalCommandOutcome::Committed(record))
        }
        Ok((other, _)) => {
            observation.result(&Ok(()));
            Ok(other)
        }
        Err(error) => {
            let result: Result<(), CommandLedgerError> = Err(error);
            observation.result(&result);
            Err(result.unwrap_err())
        }
    }
}

async fn apply_once(
    store: &MongoSandboxStore,
    request: &DirectPersonalCommandRequest,
    scope: &str,
    confirm: &mut Option<DirectAuthorityConfirmation>,
    authority_confirmed: &mut bool,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, SandboxId), DirectError> {
    let snapshot = if let Some(confirm_fut) = confirm.take() {
        let (snap_res, auth_res) = tokio::join!(
            direct_snapshot::load(store, request, scope, session),
            confirm_fut,
        );
        let auth_ok = matches!(auth_res, Ok(true));
        if auth_ok {
            *authority_confirmed = true;
        }
        let snap = snap_res.map_err(DirectError::Driver)?;
        if matches!(snap, DirectSnapshot::AccountDeletionInProgress) {
            return Err(DirectError::AccountDeletionInProgress);
        }
        if !auth_ok {
            return Err(DirectError::Fallback);
        }
        snap
    } else {
        if !*authority_confirmed {
            return Err(DirectError::Fallback);
        }
        direct_snapshot::load(store, request, scope, session)
            .await
            .map_err(DirectError::Driver)?
    };
    let loaded = match snapshot {
        DirectSnapshot::AccountDeletionInProgress => {
            return Err(DirectError::AccountDeletionInProgress);
        }
        DirectSnapshot::Fallback => return Err(DirectError::Fallback),
        DirectSnapshot::Loaded(loaded) => loaded,
    };
    if matches!(request.command, AgentCommand::Message { .. })
        && loaded
            .agent_row
            .contains_key("channel_reuse_cleanup_admission")
    {
        return Err(DirectError::Fallback);
    }
    let agent = read_agent(&loaded.agent_row).map_err(|_| DirectError::Fallback)?;
    let worktree = read_worktree(&loaded.worktree_row).map_err(|_| DirectError::Fallback)?;
    let workspace = read_workspace(&loaded.workspace_row).map_err(|_| DirectError::Fallback)?;
    let parent = read_sandbox(&loaded.parent_row).map_err(|_| DirectError::Fallback)?;
    let target = ResourceTarget::Agent {
        agent_id: request.agent_id.clone(),
    };
    let lineage = ResourceLineage {
        sandbox: parent.clone(),
        workspace: Some(workspace),
        worktree: Some(worktree),
        agent: Some(agent.clone()),
    };
    if lineage.validate(&target).is_err()
        || agent.owner != request.caller.subject
        || parent.owner != request.caller.subject
    {
        return Err(DirectError::Fallback);
    }
    let reservation = request
        .build_reservation(&agent, &parent)
        .map_err(|_| DirectError::Fallback)?;
    if reservation.require_non_channel().is_err()
        || reservation.validate().is_err()
        || validate_command_reservation(&reservation, &agent, &parent).is_err()
        || (matches!(reservation.envelope.command, AgentCommand::Message { .. })
            && admit(
                AdmissionState::new(parent.status),
                AdmissionRequest::Turn(agent.status),
            ) != AdmissionDecision::Admit)
        || agent.bootstrap_operation(&parent).is_some()
        || validate_command_reservation_policy(&reservation, &parent, None).is_err()
    {
        return Err(DirectError::Fallback);
    }
    match super::super::super::agent_log_segments::ordinary::source_with_prefetched(
        store,
        &agent,
        &loaded.agent_row,
        loaded.log_source,
        session,
    )
    .await
    {
        Ok(_) => {}
        Err(TransactionLogError::Driver(error)) => return Err(DirectError::Driver(error)),
        Err(TransactionLogError::Domain(_)) => return Err(DirectError::Fallback),
    }
    let agent_fence = super::super::super::agent_capacity_recovery::source::envelope_filter(
        &agent,
        &loaded.agent_row,
    )
    .map_err(|_| DirectError::Fallback)?;
    let parent_fence = fences::prepare_parent_fence(
        &reservation,
        ParentFenceContext {
            agent: &agent,
            parent: &parent,
            parent_row: &loaded.parent_row,
            policy_row: None,
            pending_startup: false,
            sandbox_fence: None,
            financial_admission: store.financial_admission_fence_attached(),
        },
    )
    .map_err(|_| DirectError::Fallback)?;
    if loaded.waiting >= u64::from(reservation.queue_capacity) || loaded.command_id_exists {
        return Err(DirectError::Fallback);
    }
    if matches!(reservation.envelope.command, AgentCommand::Message { .. }) {
        let Some(now) = layer2_core::seconds_from_rfc3339(&reservation.admitted_at) else {
            return Err(DirectError::Fallback);
        };
        match super::super::super::budget::reserve_command(
            store,
            &agent,
            reservation.envelope.command_id.as_str(),
            now,
            AdmissionCause::Fresh,
            false,
            loaded.budget_settings_row,
            session,
        )
        .await
        {
            Ok(()) => {}
            Err(ApplyError::Driver(error)) => return Err(DirectError::Driver(error)),
            Err(ApplyError::Domain(_)) => return Err(DirectError::Fallback),
        }
    }
    let (order, order_write) = match loaded.order_row {
        Some(previous) => {
            require_version(&previous).map_err(|_| DirectError::Fallback)?;
            let previous_order = previous
                .get_i64("last_order")
                .map_err(|_| DirectError::Fallback)?;
            if previous_order < 1 {
                return Err(DirectError::Fallback);
            }
            let order = previous_order.checked_add(1).ok_or(DirectError::Fallback)?;
            (
                order,
                OrderWrite::Update {
                    previous_order,
                    order,
                },
            )
        }
        None => (1, OrderWrite::Insert),
    };
    let target_turn = (!matches!(reservation.envelope.command, AgentCommand::Message { .. }))
        .then_some(agent.conversation.active_turn)
        .flatten();
    let record = reservation
        .record(order as u64, agent.conversation.last_seq, target_turn)
        .map_err(|_| DirectError::Fallback)?;
    let audit_doc = match &reservation.admission_audit {
        Some(evidence) => {
            let audit = CommandAuthorizationAudit::new(
                &record,
                CommandAuthorizationEffect::Admission,
                vec![evidence.clone()],
            )
            .map_err(|_| DirectError::Fallback)?;
            Some(super::super::audit::document(&audit).map_err(|_| DirectError::Fallback)?)
        }
        None => None,
    };
    let command_doc = match super::super::binding::admission_document(
        store,
        &loaded.agent_row,
        &loaded.parent_row,
        &record,
        false,
        session,
    )
    .await
    {
        Ok(document) => document,
        Err(ApplyError::Driver(error)) => return Err(DirectError::Driver(error)),
        Err(ApplyError::Domain(_)) => return Err(DirectError::Fallback),
    };
    let claim_doc = completed_claim_document(&request.claim, request.outcome.clone())
        .map_err(|_| DirectError::Fallback)?;
    match bulk_write::commit_writes(
        store,
        ReservationWrites {
            agent_id: agent.id.as_str(),
            agent_fence,
            parent_fence,
            order_write,
            audit_doc,
            command_doc,
            direct_claim_doc: Some(claim_doc),
            request: &reservation,
            agent_revision: agent.revision,
            parent_revision: parent.revision,
        },
        session,
    )
    .await
    {
        Ok(()) => Ok((record, parent.id)),
        Err(ApplyError::Driver(error)) => Err(DirectError::Driver(error)),
        Err(ApplyError::Domain(_)) => Err(DirectError::Fallback),
    }
}

fn is_confirmed_write_conflict(error: &mongodb::error::Error) -> bool {
    if !is_transient(error) {
        return false;
    }
    match error.kind.as_ref() {
        ErrorKind::Command(command) => command.code == WRITE_CONFLICT,
        ErrorKind::Write(WriteFailure::WriteError(write)) => write.code == WRITE_CONFLICT,
        ErrorKind::BulkWrite(bulk) => bulk
            .write_errors
            .values()
            .any(|write| write.code == WRITE_CONFLICT),
        _ => false,
    }
}

fn direct_retry_delay(attempt: usize) -> Duration {
    static JITTER: AtomicU64 = AtomicU64::new(0);
    match attempt {
        0 => Duration::ZERO,
        1 => {
            let jitter_us = JITTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(373) % 1_000;
            Duration::from_micros(500 + jitter_us)
        }
        2 => {
            let jitter_us = JITTER.fetch_add(1, Ordering::Relaxed).wrapping_mul(547) % 1_500;
            Duration::from_micros(1_000 + jitter_us)
        }
        _ => transient_retry_delay(attempt - 2),
    }
}
