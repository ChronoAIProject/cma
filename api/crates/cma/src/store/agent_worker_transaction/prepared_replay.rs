//! Numbered startup Ready publication.
use super::*;
use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use cma_core_store::operation_rules::startup_readback_rules::{
    startup_ready_reconcile_step, ReadyReadFence, ReadyReconcileStep,
};
use cma_core_store::operation_rules::startup_ready_record_rules::{
    startup_ready_open_record, startup_ready_timestamp_source, ReadyOpenCheck, ReadyOpenIdentity,
    ReadyTimestamp,
};
use cma_core_store::operation_rules::startup_ready_rules::{
    startup_ready_finish_step, startup_ready_log_positions, startup_ready_publication_step,
    FinishStartup, FinishStartupStep, ReadyAnswer, ReadyPublication, ReadyPublicationStep,
    ReadyWriteResult,
};
use layer2_core::ids::AgentId;
use layer2_core::sandbox::agent_capacity_recovery::state::OriginalOpenReceipt;
use layer2_core::sandbox::store::{
    AgentStartupClaim, AgentStartupPublication as StartupOutcome, AgentStartupReady,
};

use super::persistence::read_startup_witness;
use super::prepared_open_ready::{StartupSnapshot, StartupSource};
use crate::store::agent_log_segments::admission::{self, first_message};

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
    use super::startup_transaction::{self, Outcome};
    let deadline = startup_transaction::cutoff(Some(claim.lease.deadline_at_ms));
    let result = startup_transaction::run(
        store,
        &claim.lease.owner_member,
        "startup_ready",
        deadline,
        &(store, claim, proof, appended_at),
        |&(store, claim, proof, appended_at), mut scope| {
            Box::pin(async move {
                let outcome = crate::store::transaction_terminal::box_future(|| {
                    apply_startup(store, claim, proof, appended_at, &mut scope)
                })
                .await?;
                let commit = outcome == StartupOutcome::Committed;
                Ok((outcome, commit))
            })
        },
    )
    .await?;
    match result.outcome {
        Outcome::Settled(outcome) => Ok(outcome),
        Outcome::Deadline => Err(startup_transaction::deadline_error()),
        Outcome::Exhausted(error) => Err(startup_transaction::driver_error(error)),
        Outcome::Unknown(_, error) => {
            tracing::warn!(agent_id = %claim.agent.id, fence = claim.lease.op_fence,
                error = %error, "Reconciling Agent startup publication");
            Ok(reconcile_startup(store, claim, proof, result.operation_time).await)
        }
    }
}

fn valid_ready_proof(claim: &AgentStartupClaim, proof: &AgentStartupReady) -> bool {
    use cma_operation_runner::fenced_timeout::start_agent_rules::{
        startup_ready_receipt_matches, StartupReadyClaim, StartupReadyStore,
    };

    let key = claim
        .lease
        .effect_keys(claim.agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let branch = format!("cma/{}-{key}", claim.worktree.name);
    startup_ready_receipt_matches(
        &StartupReadyClaim {
            agent_id: claim.agent.id.as_str(),
            open_key: key.as_str(),
            write_fence: claim.lease.op_fence,
            prior_generation: claim.agent.conversation.runtime_generation,
            worktree_path: &claim.worktree.path,
            worktree_branch: &branch,
            workspace_commit: claim.workspace.resolved_commit.as_deref(),
        },
        StartupReadyStore::Mongo {
            kind: claim.lease.op_kind,
            phase: claim.lease.phase,
            worktree_base: &claim.worktree.base_commit,
        },
        proof,
    )
}

// formal: blocked — Execute the Ready publication steps in one session. | MongoDB session and BSON | startup_ready_publication_step carries the exact source and state between the guarded write, sign-in completion and terminal effects. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
async fn apply_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<StartupOutcome, GuardedWriteError> {
    use std::sync::OnceLock;

    let source = OnceLock::<StartupSource>::new();
    let built = OnceLock::<Option<StartupReadyState<'_>>>::new();
    let mut written = None;
    let mut signed_in = false;
    let mut finished = None;
    loop {
        let step = startup_ready_publication_step(&ReadyPublication {
            source: source.get().map(|source| match source {
                StartupSource::Fresh(source) => Ok(source.as_ref()),
                StartupSource::Refused(answer) => Err(ready_answer(*answer)),
            }),
            built: built.get().map(Option::as_ref),
            written,
            signed_in,
            finished,
        });
        match step {
            ReadyPublicationStep::ReadSource => {
                let snapshot = crate::store::transaction_terminal::box_future(|| {
                    admission::startup_source(store, claim, proof, scope)
                })
                .await?;
                let _ = source.set(snapshot);
            }
            ReadyPublicationStep::BuildState(snapshot) => {
                let _ = built.set(build_startup_ready(snapshot, claim, proof, at)?);
            }
            ReadyPublicationStep::WriteReady(ready) => {
                let status = super::segmented::write_startup_ready(
                    store,
                    super::segmented::StartupReadyWrite {
                        row: &ready.source.row,
                        current: &ready.source.current,
                        next: &ready.next,
                        logs: &ready.logs,
                        witness: ready.witness.clone(),
                        attachment: ready.attachment.clone(),
                        claim,
                    },
                    scope,
                )
                .await?;
                written = Some(ready_write_result(status));
            }
            ReadyPublicationStep::EndSignIn(ready) => {
                crate::store::agent_log_segments::startup_failure::record_startup_sign_in_complete(
                    store,
                    scope,
                    &ready.source.hierarchy.sandbox,
                    &ready.source.current,
                    &ready.next,
                    &claim.lease,
                )
                .await?;
                signed_in = true;
            }
            ReadyPublicationStep::Finish(ready) => {
                let answer = admission::finish_startup(
                    store,
                    claim,
                    &ready.source.hierarchy.worktree,
                    &ready.tree,
                    &ready.next,
                    ready.at,
                    scope,
                )
                .await?;
                finished = Some(ready_answer(answer));
            }
            ReadyPublicationStep::ReturnSource(answer) | ReadyPublicationStep::End(answer, _) => {
                return Ok(ready_outcome(answer))
            }
        }
    }
}

fn ready_answer(answer: StartupOutcome) -> ReadyAnswer {
    match answer {
        StartupOutcome::Committed => ReadyAnswer::Committed,
        StartupOutcome::Replayed => ReadyAnswer::Replayed,
        StartupOutcome::KnownAborted => ReadyAnswer::KnownAborted,
        StartupOutcome::Unresolved => ReadyAnswer::Unresolved,
        StartupOutcome::StaleFence => ReadyAnswer::StaleFence,
        StartupOutcome::Superseded => ReadyAnswer::Superseded,
    }
}

fn ready_outcome(answer: ReadyAnswer) -> StartupOutcome {
    match answer {
        ReadyAnswer::Committed => StartupOutcome::Committed,
        ReadyAnswer::Replayed => StartupOutcome::Replayed,
        ReadyAnswer::KnownAborted => StartupOutcome::KnownAborted,
        ReadyAnswer::Unresolved => StartupOutcome::Unresolved,
        ReadyAnswer::StaleFence => StartupOutcome::StaleFence,
        ReadyAnswer::Superseded => StartupOutcome::Superseded,
    }
}

struct StartupReadyState<'a> {
    source: &'a StartupSnapshot,
    next: Agent,
    tree: Worktree,
    logs: [AgentLogEntry; 2],
    witness: Document,
    attachment: Document,
    at: &'a str,
}

// formal: blocked — Use the exact pinned Open and selected timestamp to build the Ready postimages and receipt. | BSON, payload digest and legacy aggregate transitions | Decode the existing pinned payload, compare its identity before the digest, and encode the exact postimages in their prior order. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
fn build_startup_ready<'a>(
    source: &'a StartupSnapshot,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    at: &'a str,
) -> Result<Option<StartupReadyState<'a>>, GuardedWriteError> {
    let StartupSnapshot {
        row,
        current,
        hierarchy,
    } = source;
    let Some(provenance) = super::startup_open::startup_open_provenance(claim) else {
        return Ok(None);
    };
    let provenance_bson = record_bson(&provenance).map_err(invalid)?;
    let Some(payload) = row.get("startup_open_payload").cloned().and_then(|value| {
        mongodb::bson::deserialize_from_bson::<layer3_adapter::wire::v4::OpenAgentCompletePayload>(
            value,
        )
        .ok()
    }) else {
        return Ok(None);
    };
    let expected = ReadyOpenIdentity {
        key: &proof.effect_key,
        agent: claim.agent.id.as_str(),
        workspace: &claim.workspace.name,
        worktree: &claim.worktree.name,
        base: &proof.worktree_base_commit,
    };
    let observed = ReadyOpenIdentity {
        key: &payload.rt_op_id,
        agent: payload.resources.agent_id.as_str(),
        workspace: &payload.resources.worktree.workspace,
        worktree: &payload.resources.worktree.name,
        base: &payload.resources.base,
    };
    let provenance_pair = (&provenance_bson, row.get("startup_open_provenance"));
    if startup_ready_open_record(
        expected,
        observed,
        provenance_pair,
        PartialEq::eq,
        &proof.open_request_sha256,
        None,
    ) != ReadyOpenCheck::ReadDigest
    {
        return Ok(None);
    }
    let digest = layer2_core::profiles::content_digest(&payload).map_err(invalid)?;
    if startup_ready_open_record(
        expected,
        observed,
        provenance_pair,
        PartialEq::eq,
        &proof.open_request_sha256,
        Some(&digest),
    ) != ReadyOpenCheck::Exact
    {
        return Ok(None);
    }
    let attachment = super::startup_open::startup_attachment(claim, proof, &provenance)?;
    let at = match startup_ready_timestamp_source(
        layer2_core::seconds_from_rfc3339(&current.updated_at),
        layer2_core::seconds_from_rfc3339(at),
    ) {
        ReadyTimestamp::Current => current.updated_at.as_str(),
        ReadyTimestamp::Proposed => at,
    };
    let worktree = &hierarchy.worktree;
    let mut tree = worktree.clone();
    tree.branch.clone_from(&proof.worktree_branch);
    tree.base_commit.clone_from(&proof.worktree_base_commit);
    tree.transition(layer2_core::sandbox::WorktreeStatus::Ready)
        .map_err(invalid)?;
    let mut next = current.clone();
    next.work.resolved_skills =
        Some(super::startup_open::resolved_skills(row, current, &payload, None).map_err(invalid)?);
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
    Ok(Some(StartupReadyState {
        source,
        next,
        tree,
        logs,
        witness,
        attachment,
        at,
    }))
}

// formal: blocked — Finish the Ready publication in the existing transaction. | MongoDB session | startup_ready_finish_step orders the Worktree write, event, held-command release and fenced receipt settlement. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
pub(in crate::store) async fn finish_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    worktree: &Worktree,
    tree: &Worktree,
    next: &Agent,
    at: &str,
    session: &mut mongodb::ClientSession,
) -> Result<StartupOutcome, GuardedWriteError> {
    let first_command = claim
        .first_command
        .as_ref()
        .map(|first| &first.envelope.command_id);
    let mut worktree_advanced = false;
    let mut event = None;
    let mut command_released = false;
    let mut lease_ended = None;
    loop {
        let step = startup_ready_finish_step(&FinishStartup {
            worktree_advanced,
            event: event.as_ref(),
            first_command,
            command_released,
            lease_ended,
        });
        match step {
            FinishStartupStep::AdvanceWorktree => {
                advance_worktree(store, worktree, tree, session)
                    .await
                    .map_err(apply_error)?;
                worktree_advanced = true;
            }
            FinishStartupStep::AppendEvent => {
                event =
                    Some(super::persistence::append_startup_event(store, next, at, session).await?);
            }
            FinishStartupStep::ReleaseFirstCommand(command) => {
                store
                    .release_startup(session, &next.id, command, claim.lease.op_fence)
                    .await
                    .map_err(first_message::command_guard_error)?;
                command_released = true;
            }
            FinishStartupStep::EndLease(event) => {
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
                    doc! {"$set": {"startup_ready_receipt.sandbox_event": record_bson(event).map_err(invalid)?,
                        (SETTLED_OPERATION): operation},
                        "$unset": {"op_lease.op_id": "", "op_lease.op_kind": "",
                    "op_lease.owner_member": "", "op_lease.lease_until_ms": "",
                    "op_lease.deadline_at_ms": "", "op_lease.phase": "", "op_lease.admitted_fence": "",
                    "startup_receiver_epoch": "", "startup_open_payload": "", "startup_open_provenance": "",
                    (super::startup_open::RESOLVED_SKILLS): ""}},
                )
                .await?;
                lease_ended = Some(ready_write_result(finished));
            }
            FinishStartupStep::Committed => return Ok(StartupOutcome::Committed),
            FinishStartupStep::Superseded => return Ok(StartupOutcome::Superseded),
        }
    }
}

// formal: no decision — Carry the exact guarded-write result tag.
fn ready_write_result(written: TransitionOutcome) -> ReadyWriteResult {
    match written {
        TransitionOutcome::Applied => ReadyWriteResult::Applied,
        TransitionOutcome::StaleFence => ReadyWriteResult::StaleFence,
        TransitionOutcome::Superseded => ReadyWriteResult::Superseded,
    }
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

// formal: blocked — Read the exact startup commit snapshot and its Ready evidence. | MongoDB snapshot and BSON | cma_kit_mongo::guarded::start_unknown_commit_snapshot requires the original time. startup_ready_reconcile_step orders the fence, Agent row and witness reads. | store::agent_worker_transaction::prepared_open_ready_tests::c3b_shard_claim_and_ready_replay_preserve_lineage
async fn reconcile_startup(
    store: &MongoSandboxStore,
    claim: &AgentStartupClaim,
    proof: &AgentStartupReady,
    operation_time: Option<mongodb::bson::Timestamp>,
) -> StartupOutcome {
    let result = async {
        let session = cma_kit_mongo::guarded::start_unknown_commit_snapshot(
            &store.client,
            operation_time,
        )
        .await?;
        let Some(mut session) = session else {
            return Ok(StartupOutcome::Unresolved);
        };
        let mut fence = None;
        let mut row: Option<Option<Document>> = None;
        loop {
            match startup_ready_reconcile_step(fence, row.as_ref().map(Option::as_ref)) {
                ReadyReconcileStep::CheckFence => {
                    let observed = check_fence(
                        &store.agents,
                        &mut session,
                        claim.agent.id.as_str(),
                        claim.lease.op_fence,
                    )
                    .await?;
                    fence = Some(match observed {
                        FenceCheck::Current => ReadyReadFence::Current,
                        FenceCheck::StaleFence => ReadyReadFence::Stale,
                        FenceCheck::Superseded => ReadyReadFence::Superseded,
                    });
                }
                ReadyReconcileStep::ReadRow => {
                    row = Some(
                        store
                            .agents
                            .find_one(doc! {"_id": claim.agent.id.as_str()})
                            .session(&mut session)
                            .await?,
                    );
                }
                ReadyReconcileStep::ReadReceipt(row) => {
                    let current = read_agent(row).map_err(invalid)?;
                    return read_startup_witness(
                        store,
                        claim,
                        proof,
                        &current,
                        row,
                        &mut session,
                    )
                    .await;
                }
                ReadyReconcileStep::StaleFence => return Ok(StartupOutcome::StaleFence),
                ReadyReconcileStep::Superseded => return Ok(StartupOutcome::Superseded),
                ReadyReconcileStep::Unresolved => return Ok(StartupOutcome::Unresolved),
            }
        }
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

// formal: core — Number the two Ready entries through the checked log positions. | operation_rules::startup_ready_rules::startup_ready_log_positions
pub(super) fn ready_logs(
    agent_id: &AgentId,
    source_log_head: u64,
    proof: &AgentStartupReady,
    at: &str,
) -> Result<[AgentLogEntry; 2], GuardedWriteError> {
    use layer2_core::sandbox::AgentLogKind;
    let positions = startup_ready_log_positions(source_log_head)
        .ok_or_else(|| invalid("Agent log sequence overflow"))?;
    let entry = |seq, kind| AgentLogEntry {
        agent_id: agent_id.clone(),
        seq,
        appended_at: at.to_owned(),
        kind,
    };
    Ok([
        entry(
            positions.conversation_opened,
            AgentLogKind::ConversationOpened {
                conversation_id: proof.conversation_id.clone(),
                runtime_generation: proof.runtime_generation,
            },
        ),
        entry(
            positions.status_changed,
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            },
        ),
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
