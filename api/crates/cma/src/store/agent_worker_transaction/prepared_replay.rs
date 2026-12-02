//! Serialize paired resource replay with its consumed preparation and live parents.
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_capacity_recovery::state::OriginalOpenReceipt;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use super::persistence::read_startup_witness;
use super::prepared_open_ready::StartupSource;
use crate::store::agent_log_segments::admission::{self, first_message};

pub(super) async fn fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    tree: &Worktree,
    mutation: &AgentWorkMutation,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if !layer2_core::sandbox::store::is_prepared_agent_replay_pair(agent, mutation) {
        return Ok(());
    }
    let sandbox = store
        .sandboxes
        .find_one(doc! {"_id": agent.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(crate::store::sandboxes::read_sandbox)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let workspace = store
        .workspaces
        .find_one(doc! {"_id": agent.workspace_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(crate::store::workspaces::read_workspace)
        .transpose()
        .map_err(ApplyError::Domain)?
        .ok_or(ApplyError::Domain(SandboxStoreError::NotFound))?;
    let revision = crate::store::native_prepared::replay_proof_revision(
        store, agent, &sandbox, &workspace, tree, session,
    )
    .await
    .map_err(ApplyError::Domain)?
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    for (collection, id, revision) in [
        (&store.sandboxes, sandbox.id.as_str(), sandbox.revision),
        (&store.workspaces, workspace.id.as_str(), workspace.revision),
        (&store.worktrees, tree.id.as_str(), tree.revision),
        (&store.native_prepared, sandbox.id.as_str(), revision),
    ] {
        let written = collection
            .update_one(
                crate::store::work_schema::for_collection(
                    collection,
                    doc! {
                        "_id": id,
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "revision": signed(revision, "prepared parent revision")
                            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                        "owned_workspace_cleanup_admission_v1": {"$exists": false},
                        "channel_reuse_cleanup_execution": {"$exists": false},
                    },
                ),
                doc! {"$inc": {"agent_prepared_replay_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        if written.matched_count != 1 {
            #[cfg(test)]
            eprintln!(
                "prepared_replay_fence_rejected collection={} matched={}",
                collection.name(),
                written.matched_count
            );
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
    }
    Ok(())
}
pub(in crate::store) async fn publish_startup_ready(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    appended_at: &str,
) -> Result<StartupOutcome, SandboxStoreError> {
    if !valid_ready_proof(claim, proof) || layer2_core::seconds_from_rfc3339(appended_at).is_none()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "invalid Agent startup proof",
        ));
    }
    for attempt in 0..TRANSACTION_ATTEMPTS {
        crate::store::contention::backoff(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let result = apply_startup(store, claim, proof, appended_at, &mut scope).await;
        let session = scope.release();
        match result {
            Ok(StartupOutcome::Committed) => (),
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                match result {
                    Err(GuardedWriteError::Mongo(error))
                        if is_transient(&error)
                            && !error.contains_label(
                                mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT,
                            ) =>
                    {
                        continue
                    }
                    Err(GuardedWriteError::Mongo(error)) => return Err(unavailable(error)),
                    Err(GuardedWriteError::Invalid(error)) => {
                        return Err(SandboxStoreError::Corrupt(error))
                    }
                    Ok(outcome) => return Ok(outcome),
                }
            }
        }
        match commit_transaction(session).await {
            CommitOutcome::Committed => return Ok(StartupOutcome::Committed),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) => {
                tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                    error = %error, "Reconciling Agent startup publication");
                return Ok(reconcile_startup(store, claim, proof).await);
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Ok(StartupOutcome::KnownAborted)
}

fn valid_ready_proof(claim: &AgentStartupClaim, proof: &AgentStartupReady) -> bool {
    let expected_effect = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    claim.lease.op_kind == MajorOpKind::StartAgent
        && claim.lease.phase == OpExecPhase::Executing
        && proof.agent_id == claim.agent.id
        && proof.authority_fence == claim.lease.op_fence
        && proof.effect_key == expected_effect.as_str()
        && proof.open_request_sha256.len() == 64
        && proof
            .open_request_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && claim
            .agent
            .conversation
            .runtime_generation
            .unwrap_or_default()
            .checked_add(1)
            == Some(proof.runtime_generation)
        && !proof.conversation_id.is_empty()
        && proof.conversation_id.len() <= 512
        && proof.conversation_id.trim() == proof.conversation_id
        && !proof.conversation_id.chars().any(char::is_control)
        && proof.worktree_path == claim.worktree.path
        && proof.worktree_branch == format!("cma/{}-{expected_effect}", claim.worktree.name)
        && claim.workspace.resolved_commit.as_ref() == Some(&proof.worktree_base_commit)
        && (claim.worktree.base_commit.is_empty()
            || claim.worktree.base_commit == proof.worktree_base_commit)
}

async fn apply_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<StartupOutcome, GuardedWriteError> {
    let (row, current, hierarchy) =
        match admission::startup_source(store, claim, proof, scope).await? {
            StartupSource::Fresh(snapshot) => (snapshot.row, snapshot.current, snapshot.hierarchy),
            StartupSource::Refused(outcome) => return Ok(outcome),
        };
    let Some(provenance) = super::startup_open::startup_open_provenance(claim) else {
        return Ok(StartupOutcome::Superseded);
    };
    let provenance_bson = record_bson(&provenance).map_err(invalid)?;
    let Some(payload) = row.get("startup_open_payload").cloned().and_then(|value| {
        mongodb::bson::deserialize_from_bson::<layer3_adapter::wire::v4::OpenAgentCompletePayload>(
            value,
        )
        .ok()
    }) else {
        return Ok(StartupOutcome::Superseded);
    };
    if row.get("startup_open_provenance") != Some(&provenance_bson)
        || payload.rt_op_id != proof.effect_key
        || payload.resources.agent_id.as_str() != claim.agent.id.as_str()
        || payload.resources.worktree.workspace != claim.workspace.name
        || payload.resources.worktree.name != claim.worktree.name
        || payload.resources.base != proof.worktree_base_commit
        || layer2_core::profiles::content_digest(&payload).map_err(invalid)?
            != proof.open_request_sha256
    {
        return Ok(StartupOutcome::Superseded);
    }
    let attachment = super::startup_open::startup_attachment(claim, proof, &provenance)?;
    let at = if layer2_core::seconds_from_rfc3339(&current.updated_at)
        > layer2_core::seconds_from_rfc3339(at)
    {
        current.updated_at.as_str()
    } else {
        at
    };
    let worktree = &hierarchy.worktree;
    let mut tree = worktree.clone();
    tree.branch.clone_from(&proof.worktree_branch);
    tree.base_commit.clone_from(&proof.worktree_base_commit);
    tree.transition(layer2_core::sandbox::WorktreeStatus::Ready)
        .map_err(invalid)?;
    let mut next = current.clone();
    next.work.resolved_skills = Some(
        super::startup_open::resolved_skills(&row, &current, &payload, None).map_err(invalid)?,
    );
    next.conversation.conversation_id = Some(proof.conversation_id.clone());
    next.conversation.runtime_generation = Some(proof.runtime_generation);
    next.transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(invalid)?;
    next.work.settle(at.to_owned());
    next.hydrate_operation_fence(claim.lease.op_fence);
    next.work.original_open = Some(
        OriginalOpenReceipt::from_startup(
            claim.lease.op_id.clone(),
            claim.lease.originating_fence(),
            proof,
            at.to_owned(),
        )
        .ok_or_else(|| invalid("invalid original Agent Open receipt"))?,
    );
    let source_log_head = current.conversation.last_seq;
    let logs = ready_logs(&current.id, source_log_head, proof, at)?;
    next.conversation.last_seq = logs[1].seq;
    next.validate_conversation().map_err(invalid)?;
    let witness = doc! {
        "operation_id": &claim.lease.op_id,
        "originating_fence": i64::try_from(claim.lease.originating_fence()).map_err(invalid)?,
        "open_request_sha256": &proof.open_request_sha256,
        "open_provenance": provenance_bson,
        "resolved_skills": record_bson(&next.work.resolved_skills).map_err(invalid)?,
        "worktree_source": record_bson(&claim.worktree).map_err(invalid)?,
        "owner_member": &claim.lease.owner_member,
        "receiver_epoch": record_bson(&claim.receiver_epoch).map_err(invalid)?,
        "agent_created_at": &current.created_at,
        "proof": record_bson(proof).map_err(invalid)?,
        "worktree": record_bson(&tree).map_err(invalid)?,
        "first_command": record_bson(&claim.first_command).map_err(invalid)?,
        "first_command_hold": record_bson(&claim.first_command_hold).map_err(invalid)?,
        "claim_log_head": signed(claim.agent.conversation.last_seq, "claimed log head").map_err(invalid)?,
        "source_log_head": signed(source_log_head, "Ready source log head").map_err(invalid)?,
        "logs": record_bson(&logs).map_err(invalid)?,
    };
    let status = super::segmented::write_startup_ready(
        store,
        super::segmented::StartupReadyWrite {
            row: &row,
            current: &current,
            next: &next,
            logs: &logs,
            witness,
            attachment,
            claim,
        },
        scope,
    )
    .await?;
    if status != TransitionOutcome::Applied {
        return Ok(match status {
            TransitionOutcome::StaleFence => StartupOutcome::StaleFence,
            _ => StartupOutcome::Superseded,
        });
    }
    crate::store::agent_log_segments::startup_failure::record_startup_sign_in_complete(
        store,
        scope,
        &hierarchy.sandbox,
        &current,
        &next,
        &claim.lease,
    )
    .await?;
    admission::finish_startup(store, claim, worktree, &tree, &next, at, scope).await
}

pub(in crate::store) async fn finish_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    worktree: &Worktree,
    tree: &Worktree,
    next: &Agent,
    at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<StartupOutcome, GuardedWriteError> {
    advance_worktree(store, worktree, tree, session)
        .await
        .map_err(apply_error)?;
    let event = super::persistence::append_startup_event(store, next, at, session).await?;
    if let Some(first) = &claim.first_command {
        store
            .release_startup(
                session,
                &next.id,
                &first.envelope.command_id,
                claim.lease.op_fence,
            )
            .await
            .map_err(first_message::command_guard_error)?;
    }
    // The active custody ends here. Keep the fence recognized by U3 for
    // replay and preemption of the completed operation.
    use crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION;
    let operation = doc! {
        "operation_id": &claim.lease.op_id,
        "op_fence": i64::try_from(claim.lease.op_fence).map_err(invalid)?,
        "observation_generation": i64::try_from(next.revision).map_err(invalid)?,
    };
    let finished = guarded_update!(
        &store.agents,
        session,
        next.id.as_str(),
        claim.lease.op_fence,
        "ready",
        doc! {"$set": {"startup_ready_receipt.sandbox_event": record_bson(&event).map_err(invalid)?,
            (SETTLED_OPERATION): operation},
            "$unset": {"op_lease.op_id": "", "op_lease.op_kind": "",
        "op_lease.owner_member": "", "op_lease.lease_until_ms": "",
        "op_lease.deadline_at_ms": "", "op_lease.phase": "", "op_lease.admitted_fence": "",
        "startup_receiver_epoch": "", "startup_open_payload": "", "startup_open_provenance": "",
        (super::startup_open::RESOLVED_SKILLS): ""}},
    )
    .await?;
    if finished != TransitionOutcome::Applied {
        return Ok(StartupOutcome::Superseded);
    }
    Ok(StartupOutcome::Committed)
}
pub(super) const READY_WITNESS: &str = "startup_ready_receipt";

pub(super) async fn fenced_out(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    session: &mut mongodb::ClientSession,
) -> Result<Option<StartupOutcome>, GuardedWriteError> {
    Ok(
        match check_fence(
            &store.agents,
            session,
            claim.agent.id.as_str(),
            claim.lease.op_fence,
        )
        .await?
        {
            FenceCheck::Current => None,
            FenceCheck::StaleFence => Some(StartupOutcome::StaleFence),
            FenceCheck::Superseded => Some(StartupOutcome::Superseded),
        },
    )
}

async fn reconcile_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
) -> StartupOutcome {
    let result = async {
        let mut session = store.client.start_session().await?;
        session
            .start_transaction()
            .read_concern(mongodb::options::ReadConcern::snapshot())
            .await?;
        let proof = async {
            if let Some(outcome) = fenced_out(store, claim, &mut session).await? {
                return Ok(outcome);
            }
            let Some(row) = store
                .agents
                .find_one(doc! {"_id": claim.agent.id.as_str()})
                .session(&mut session)
                .await?
            else {
                return Ok(StartupOutcome::Unresolved);
            };
            let current = read_agent(&row).map_err(invalid)?;
            read_startup_witness(store, claim, proof, &current, &row, &mut session).await
        }
        .await;
        session.abort_guarded().await?;
        proof
    }
    .await;
    match result {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                error = %error, "Agent startup publication readback was unresolved");
            StartupOutcome::Unresolved
        }
    }
}

pub(super) fn ready_logs(
    agent_id: &AgentId,
    source_log_head: u64,
    proof: &AgentStartupReady,
    at: &str,
) -> Result<[AgentLogEntry; 2], GuardedWriteError> {
    use layer2_core::sandbox::AgentLogKind;
    let entry = |offset: u64, kind| -> Result<AgentLogEntry, GuardedWriteError> {
        let seq = source_log_head
            .checked_add(offset)
            .ok_or_else(|| invalid("Agent log sequence overflow"))?;
        Ok(AgentLogEntry {
            agent_id: agent_id.clone(),
            seq,
            appended_at: at.to_owned(),
            kind,
        })
    };
    Ok([
        entry(
            1,
            AgentLogKind::ConversationOpened {
                conversation_id: proof.conversation_id.clone(),
                runtime_generation: proof.runtime_generation,
            },
        )?,
        entry(
            2,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        )?,
    ])
}

fn apply_error(error: ApplyError) -> GuardedWriteError {
    match error {
        ApplyError::Driver(error) => error.into(),
        _ => invalid("Agent startup publication lost Worktree authority"),
    }
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
