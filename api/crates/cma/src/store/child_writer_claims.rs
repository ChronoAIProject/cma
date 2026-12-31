//! Runtime-writer claims serialized with the owning Sandbox capture marker.
use super::agent_capacity_recovery::source::envelope_filter;
use super::agent_log_integrity::carry_integrity_for_revision;
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_title_state::record_title_value;
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::read_sandbox;
use cma_core_store::initial_worktree_claim;
use super::agents::{agent_replacement_fields, read_agent};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use layer2_core::sandbox::store::{
    AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError, SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document, Timestamp};
use mongodb::{options::ReadConcern, ClientSession};

use cma_core_store::agent_worker_transaction::pending_adoption::lineage::fence_replacement;
use cma_core_store::child_writer_claim_diagnostics as diagnostics;

enum ClaimError {
    Domain(AgentWorkClaimError),
    Driver(mongodb::error::Error, ClaimDetail),
}

impl ClaimError {
    fn domain(error: SandboxStoreError) -> Self {
        Self::Domain(error.into())
    }

    fn driver(error: mongodb::error::Error) -> Self {
        Self::Driver(error, ClaimDetail::Driver)
    }

    fn read(error: mongodb::error::Error) -> Self {
        Self::Driver(error, ClaimDetail::Read)
    }
}

fn unavailable(error: impl std::fmt::Display, detail: ClaimDetail) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(SandboxStoreError::Unavailable(error.to_string()), detail)
}

#[cfg(test)]
pub(super) async fn persist(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: Box<Agent>,
) -> Result<bool, SandboxStoreError> {
    persist_observed(store, expected_revision, agent)
        .await
        .map_err(|error| error.store_error)
}

pub(super) async fn persist_observed(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: Box<Agent>,
) -> Result<bool, AgentWorkClaimError> {
    if expected_revision.checked_add(1) != Some(agent.revision) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let mut last_transient = None;
    let mut diagnostics = diagnostics::ClaimDiagnostics::start();
    let member = store.admitted_owner_member(&agent.id);
    for attempt in 0..TRANSACTION_ATTEMPTS {
        // The previous session has been aborted/dropped before this delay.
        // Keep exhaustion Unavailable: outer claim loops retry domain conflicts
        // and must not multiply this known-abort transaction budget.
        super::contention::backoff(attempt).await;
        diagnostics.attempt(attempt + 1);
        let (mut session, admission) = match store
            .open_admitted_session(member.as_deref(), store_deadline(), "child_writer_claim")
            .await
        {
            Ok(opened) => opened,
            Err(AdmittedOpenError::Timeout) => {
                return Err(unavailable(
                    "member write admission deadline exceeded",
                    ClaimDetail::Driver,
                ));
            }
            Err(AdmittedOpenError::Driver(error)) => {
                return Err(unavailable(error, ClaimDetail::Driver));
            }
        };
        let outcome = with_member_permit(admission, async {
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(diagnostics.transient(&error));
                    return Ok(None);
                }
                return Err(unavailable(error, ClaimDetail::Driver));
            }
            match apply(
                store,
                expected_revision,
                &agent,
                &mut session,
                &mut diagnostics,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => {
                    let _ = session.abort_guarded().await;
                    return Ok(Some(Ok(false)));
                }
                Err(ClaimError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ClaimError::Driver(error, _)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(diagnostics.transient(&error));
                    return Ok(None);
                }
                Err(ClaimError::Driver(error, detail)) => {
                    let _ = session.abort_guarded().await;
                    return Err(unavailable(error, detail));
                }
            }
            diagnostics.phase = "commit";
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Some(Ok(true))),
                CommitOutcome::Retry(error) => {
                    last_transient = Some(diagnostics.transient(&error));
                    Ok(None)
                }
                CommitOutcome::Unknown(error) => Ok(Some(Err((error, session.operation_time())))),
                CommitOutcome::Failed(error) => Err(unavailable(error, ClaimDetail::Driver)),
            }
        })
        .await?;
        match outcome {
            None => continue,
            Some(Ok(applied)) => return Ok(applied),
            Some(Err((error, operation_time))) => {
                let snapshot_time = operation_time.ok_or_else(|| {
                    unavailable(
                        format!("writer claim commit has no operation time: {error}"),
                        ClaimDetail::Driver,
                    )
                })?;
                let store = store.clone();
                return wait_for_reconciliation("writer claim commit", async move {
                    if reconcile(&store, &agent, snapshot_time).await? {
                        Ok(true)
                    } else {
                        Err(unavailable(
                            format!("writer claim commit remained unknown: {error}"),
                            ClaimDetail::Driver,
                        ))
                    }
                })
                .await
                .map_err(|error| unavailable(error, ClaimDetail::Driver))?;
            }
        }
    }
    let detail = if store.workspace_authority_retry
        && diagnostics.exhausted_on_parent_write_conflicts()
        && agent.status == layer2_core::sandbox::AgentStatus::Starting
        && agent.has_no_runtime_effects()
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::StartAgent
                && lease.phase == layer2_core::sandbox::lifecycle::OpExecPhase::Executing
        }) {
        ClaimDetail::WorkspaceWaitParentFenceExhausted {
            revision: expected_revision,
        }
    } else {
        ClaimDetail::RetryExhausted
    };
    Err(unavailable(
        format!(
            "writer claim exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        ),
        detail,
    ))
}

async fn apply(
    store: &MongoSandboxStore,
    expected_revision: u64,
    agent: &Agent,
    session: &mut ClientSession,
    diagnostics: &mut diagnostics::ClaimDiagnostics,
) -> Result<bool, ClaimError> {
    use super::agent_ownership::{FenceError, ObservedFenceError};
    store
        .fence_agent_effect_observed(&agent.id, session)
        .await
        .map_err(|error| match error {
            ObservedFenceError::Read(error) => ClaimError::read(error),
            ObservedFenceError::Fence(FenceError::Domain(error)) => ClaimError::domain(error),
            ObservedFenceError::Fence(FenceError::Driver(error)) => ClaimError::driver(error),
        })?;
    let sandbox_id = &agent.sandbox_id;
    crate::store::work_publication::fence_transaction(store, session)
        .await
        .map_err(|error| match error {
            super::work_publication::FenceError::Domain(error) => ClaimError::domain(error),
            super::work_publication::FenceError::Driver(error) => ClaimError::driver(error),
        })?;
    diagnostics.phase = "parent_read";
    let parent = store
        .sandboxes
        .find_one(doc! { "_id": sandbox_id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ClaimError::read)?
        .as_ref()
        .map(read_sandbox)
        .transpose()
        .map_err(ClaimError::domain)?
        .ok_or(ClaimError::domain(SandboxStoreError::NotFound))?;
    if parent.owner != agent.owner {
        return Err(ClaimError::domain(SandboxStoreError::NotFound));
    }
    if parent.retirement_archive_pending()
        || parent.lifecycle.checkpoint_capture.is_some()
        || (parent.status == layer2_core::sandbox::SandboxStatus::Rotating
            && !parent.restored_connection_is_ready(agent))
    {
        return Ok(false);
    }
    let parent_revision = signed(parent.revision, "writer claim parent revision")
        .map_err(|_| ClaimError::domain(SandboxStoreError::Conflict))?;
    diagnostics.phase = "parent_fence";
    let locked = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(
                crate::store::work_publication::sandbox(
                    doc! {
                        "_id": sandbox_id.as_str(),
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "revision": parent_revision,
                    },
                    sandbox_id.as_str(),
                )
                .map_err(ClaimError::domain)?,
            ),
            doc! { "$inc": { "runtime_writer_claim_fence": 1_i64 } },
        )
        .session(&mut *session)
        .await
        .map_err(ClaimError::driver)?;
    if locked.matched_count != 1 {
        return Err(ClaimError::domain(SandboxStoreError::Conflict));
    }
    signed(expected_revision, "writer claim revision")
        .map_err(|_| ClaimError::domain(SandboxStoreError::Conflict))?;
    diagnostics.phase = "child_read";
    let current_row = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await
        .map_err(ClaimError::read)?
        .ok_or(ClaimError::domain(SandboxStoreError::NotFound))?;
    let current = read_agent(&current_row).map_err(ClaimError::domain)?;
    if !fence_replacement(
        store.core(),
        &current_row,
        &current,
        &parent,
        store.segment_adoption_enabled,
        session,
    )
    .await
    .map_err(|error| match error {
        super::agent_log_integrity::TransactionLogError::Domain(error) => ClaimError::Domain(
            AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody),
        ),
        super::agent_log_integrity::TransactionLogError::Driver(error) => {
            ClaimError::Driver(error, ClaimDetail::PublicationCustody)
        }
    })? {
        return Ok(false);
    }
    if store.ownership_retry_hints_active() {
        use super::agent_failure_pacing::ownership;
        if let Some((row, now)) = ownership::server_row(store, &current.id, session)
            .await
            .map_err(|error| {
                ClaimError::Domain(AgentWorkClaimError::with_detail(error, ClaimDetail::Read))
            })?
        {
            if ownership::holds(&row, &current, &parent, now) {
                return Ok(false);
            }
        }
    }
    if current.revision != expected_revision
        || current.conversation.last_seq != agent.conversation.last_seq
    {
        return Err(ClaimError::domain(SandboxStoreError::Conflict));
    }
    // The numbered claim advances the lease and consumes the inspection
    // marker together. This writer cannot establish that successor.
    if store.agent_inspection_parking && has_numbered_inspection_hold(&current_row) {
        return Ok(false);
    }
    diagnostics.phase = "child_validation";
    let source =
        super::agent_log_segments::ordinary::source(store, &current, &current_row, session)
            .await
            .map_err(|error| match error {
                super::agent_log_integrity::TransactionLogError::Domain(error) => {
                    ClaimError::domain(error)
                }
                super::agent_log_integrity::TransactionLogError::Driver(error) => {
                    ClaimError::read(error)
                }
            })?;
    if let Some((head, _)) = source {
        diagnostics.phase = "active_proof_carry";
        super::agent_log_segments::active_proof::carry_claim(
            store, &head, &current, agent, session,
        )
        .await
        .map_err(|error| match error {
            super::agent_log_integrity::TransactionLogError::Domain(error) => {
                ClaimError::domain(error)
            }
            super::agent_log_integrity::TransactionLogError::Driver(error) => {
                ClaimError::driver(error)
            }
        })?;
    }
    let mut filter = envelope_filter(&current, &current_row).map_err(ClaimError::domain)?;
    filter.insert("channel_reuse_cleanup_execution", doc! { "$exists": false });
    filter.insert(
        "owned_workspace_cleanup_admission_v1",
        doc! { "$exists": false },
    );
    let pending = &super::agent_worker_transaction::pending_adoption::witness::FIELD;
    if super::agent_worker_transaction::pending_adoption::witness::pending_step(agent) {
        if let Some(marker) = current_row.get(*pending) {
            filter.insert(*pending, marker.clone());
        } else {
            filter.insert(*pending, doc! {"$exists": false});
        }
    }
    filter.insert(
        "last_seq",
        signed(agent.conversation.last_seq, "writer claim Agent log head")
            .map_err(|error| ClaimError::domain(SandboxStoreError::Corrupt(error)))?,
    );
    filter.insert("record.title", record_title_value(agent));
    let replacement = agent_replacement_fields(agent).map_err(ClaimError::domain)?;
    let mut fields = initial_worktree_claim::fields(agent, Some(&current_row), replacement)
        .map_err(ClaimError::domain)?;
    store
        .agent_work_owner_fields(&agent.id, &mut fields)
        .map_err(ClaimError::domain)?;
    carry_integrity_for_revision(&current_row, &current, agent, &mut fields)
        .map_err(ClaimError::domain)?;
    diagnostics.phase = "child_write";
    let advanced = store
        .agents
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await
        .map_err(ClaimError::driver)?;
    match advanced.matched_count {
        1 => Ok(true),
        _ => Err(ClaimError::domain(SandboxStoreError::Conflict)),
    }
}

fn has_numbered_inspection_hold(row: &Document) -> bool {
    let (Ok(lease), Ok(marker)) = (
        row.get_document("op_lease"),
        row.get_document(super::agent_inspection_park::FIELD),
    ) else {
        return false;
    };
    lease
        .get_str("op_id")
        .is_ok_and(|operation| marker.get_str("operation").ok() == Some(operation))
        && lease
            .get_i64("op_fence")
            .is_ok_and(|fence| marker.get_i64("fence").ok() == Some(fence))
        && !marker.get_bool("inspection_confirmed").unwrap_or(false)
}

async fn reconcile(
    store: &MongoSandboxStore,
    agent: &Agent,
    snapshot_time: Timestamp,
) -> Result<bool, AgentWorkClaimError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(|error| unavailable(error, ClaimDetail::Driver))?;
    let document = store
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| unavailable(error, ClaimDetail::Read))?;
    document
        .as_ref()
        .map_or(Ok(false), |document| {
            read_agent(document).map(|row| row == *agent)
        })
        .map_err(Into::into)
}
