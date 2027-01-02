use crate::store::mongo_read_telemetry::Read;
use crate::store::agents::read_agent;
use cma_core_store::sandbox_custody_validation::{
    allows_retained_revive_credential, ReviveCredentialCheck,
};
use crate::store::agent_commands::binding::REVIVE_TRIGGER_COMMAND;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::agent_stop_runtime::{ReviveClosureEvidence, PAUSE_PROOF};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_am_mongo_primitives::guarded::FenceCheck;
use cma_core_store::retained_provider_readback::revive_forward_companions::{
    forward_revive_agent_writer, forward_revive_owner_closure, forward_revive_post_write, forward_revive_read,
    ForwardReviveAgentWriter, ForwardReviveCompanion as Companion, ForwardReviveFence,
    ForwardReviveOwnerClosure, ForwardReviveRead as Seen, ForwardReviveReadNext as ReadNext,
};
use cma_core_store::retained_provider_readback::revive_forward_replay::revive_forward_replay_row_matches;
use cma_core_store::retained_provider_readback::revive_readback_rules::{
    retained_read_guard, RetainedReadGuard,
};
use cma_core_store::retained_provider_readback::settlement_rules::{
    settled_commit, staged_terminal, SettledCommit, StagedTerminal,
};
use cma_operation_runner::fenced_timeout::revive_rules::{
    revive_attachment_generation, revive_attachment_matches,
    revive_ready_notification_indices, revive_restore_pin, revive_roster_index, ReviveAttachment,
    ReviveAttachmentTarget,
};
use layer2_core::sandbox::lifecycle::{
    ActiveOpLease, AdmissionRequest, MajorOpKind, OpExecPhase, SandboxStatus,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;
use std::collections::{BTreeMap, BTreeSet};

use super::super::transaction::retained_operation_fields;
use super::readback::read_revive_authority;
use super::{
    capture_revive_credential_renewal, conflict, corrupt, db_unavailable, domain_error,
    guarded_error, retained_publication_filter, CurrentRevivePublication, RetainedAgentPublication,
    ReviveCredentialRenewal,
};
#[path = "revive/command_settlement.rs"]
mod command_settlement;

impl MongoSandboxStore {
    /// Stage the same-image first leg of a scoped retained runtime grant.
    /// The caller fences the grant and idle cohort and commits the transaction.
    pub(in crate::store) async fn stage_retained_runtime_transition(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        next: &Sandbox,
        lease: &ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), ApplyError> {
        let row = self
            .read_retained_admission(session, current, AdmissionRequest::Revive)
            .await?;
        let transition = next
            .admitted_retained_runtime_transition()
            .ok_or_else(conflict)?;
        let agents = self
            .core()
            .load_sandbox_agents(&current.id, session, Read::find, read_agent)
            .await?;
        let mut planned = current.clone();
        planned
            .begin_retained_runtime_transition(
                transition.request.clone(),
                &agents,
                next.updated_at.clone(),
                lease.clone(),
            )
            .map_err(|_| conflict())?;
        if planned != *next {
            return Err(conflict());
        }
        self.stage_revive_candidate(session, current, &row, next, lease, owner_epoch)
            .await
    }

    pub(super) async fn stage_revive_candidate(
        &self,
        session: &mut ClientSession,
        current: &Sandbox,
        row: &Document,
        next: &Sandbox,
        lease: &ActiveOpLease,
        owner_epoch: u64,
    ) -> Result<(), ApplyError> {
        let fields = retained_revive_fields(row, current, next, lease, owner_epoch)?;
        self.stage_retained_operation(session, current, row, next, lease, fields)
            .await?;
        self.fence_retained_agents_without_a_lease(session, next, lease)
            .await
    }

    // formal: open — The credential custody and majority receipt checks have separate rules. The complete staged publication, companion writes and in-session replay still need joined coverage.
    pub(crate) async fn publish_retained_revive(
        &self,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        dispatch_sha256: &str,
        receipt_sha256: &str,
        credential: Option<(
            &crate::store::MongoSandboxCredentialStore,
            &layer2_core::sandbox::SandboxCredentialAuthority,
        )>,
        verify: impl FnOnce(
            CurrentRevivePublication,
        ) -> Result<
            (
                layer2_core::sandbox::store::SandboxLifecycleMutation,
                Vec<RetainedDirectoryTombstone>,
                Vec<(
                    layer2_core::AgentId,
                    layer3_adapter::hosted::HostedAttachmentIdentity,
                )>,
                Option<BTreeSet<layer2_core::AgentId>>,
            ),
            SandboxStoreError,
        >,
    ) -> Result<crate::sandbox::worker::fenced_timeout::Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::Confirmed;
        use crate::store::agent_log_segments::read_format;
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::agents::read_agent;
        use crate::store::sandbox_mongo::commit_transaction;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if !matches!(
            retained_read_guard(
                &ctx.resource,
                ctx.lease.op_kind,
                MajorOpKind::ReviveSandbox,
                ctx.lease.phase,
            ),
            RetainedReadGuard::BeforeDeadline
        ) {
            return Ok(Confirmed::Superseded);
        }
        let replay = retained_publication_filter(
            ctx,
            SandboxStatus::Active,
            doc! {
                "op_revive_dispatch.payload_sha256": dispatch_sha256,
                "op_revive_receipt_sha256": receipt_sha256,
            },
        )?;
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(db_unavailable)?;
        let phases = self.sandbox_phases(SandboxStatus::Reviving.as_str());
        let mut terminal = None;
        let staged = async {
            let id = ctx.resource_id();
            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert("$and", [super::executing_before_deadline()]);
            let current_row = scope
                .find_one(&self.sandboxes, predicate)
                .await
                .map_err(ApplyError::Driver)?;
            let row = match forward_revive_read(Seen::Phase(current_row)) {
                ReadNext::Current(row) => row,
                ReadNext::CheckFence => {
                    let fence = match scope.check_lifecycle_fence(&self.sandboxes, id, ctx.lease.op_fence)
                        .await.map_err(guarded_error)? {
                        FenceCheck::Current => ForwardReviveFence::Current,
                        FenceCheck::StaleFence => ForwardReviveFence::Stale,
                        FenceCheck::Superseded => ForwardReviveFence::Superseded,
                    };
                    match forward_revive_read::<Document>(Seen::MissFence(fence)) {
                        ReadNext::ReadReplay => {}
                        ReadNext::Return(outcome) => return Ok(outcome),
                        _ => unreachable!("a missing row only reads replay or returns"),
                    }
                    let replayed = scope
                        .find_projected(
                            &self.sandboxes,
                            replay,
                            doc! {"op_revive_dispatch": 1, "op_revive_receipt_sha256": 1},
                        )
                        .await
                        .map_err(ApplyError::Driver)?
                        .is_some_and(|row| {
                            revive_forward_replay_row_matches(&row, dispatch_sha256, receipt_sha256)
                        });
                    let ReadNext::Return(outcome) = forward_revive_read::<Document>(Seen::Replay(replayed)) else {
                        unreachable!("a replay observation always returns");
                    };
                    return Ok(outcome);
                }
                _ => unreachable!("a phase observation only supplies the row or checks the fence"),
            };
            let (current, dispatch) =
                read_revive_authority(&row, ctx.runtime_generation, dispatch_sha256)?;
            if revive_restore_pin(
                current
                    .lifecycle
                    .home_restore
                    .as_deref()
                    .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
                &ctx.lease.op_id,
            ) {
                return Ok(Confirmed::Superseded);
            }
            let rows = self
                .retained_agents_in_scope(&mut scope, doc! {"sandbox_id": id, "status": "paused"})
                .await?;
            let agents = rows
                .iter()
                .map(read_agent)
                .collect::<Result<Vec<_>, _>>()
                .map_err(ApplyError::Domain)?;
            let roster = agents
                .iter()
                .map(|agent| (agent.sandbox_id.as_str(), agent.owner.as_str()))
                .collect::<Vec<_>>();
            if !cma_operation_runner::fenced_timeout::revive_rules::revive_roster_parent_matches(
                (current.id.as_str(), current.owner.as_str()),
                &roster,
            ) {
                return Err(corrupt("retained reopen Agent lineage changed".into()));
            }
            let (mutation, tombstones, attachments, reopen_slots) = verify(CurrentRevivePublication {
                lease: bson::deserialize_from_document(
                    row.get_document("op_lease")
                        .map_err(|error| corrupt(error.to_string()))?
                        .clone(),
                )
                .map_err(|error| corrupt(error.to_string()))?,
                sandbox: current.clone(),
                agents: agents.clone(),
                credential_renewal: ReviveCredentialRenewal::admitted(&row, &current)
                    .map_err(ApplyError::Domain)?,
                runtime: layer3_adapter::RuntimeHandle::new(dispatch.runtime_id),
                receiver: layer3_adapter::wire::v4::RuntimeIdentity {
                    sandbox_id: id.to_owned(),
                    generation: ctx.runtime_generation,
                    home_identity: dispatch.home_identity.clone(),
                    boot_id: dispatch.boot_id.clone(),
                },
            })
            .map_err(ApplyError::Domain)?;
            let current_ids = rows.iter().zip(&agents)
                .map(|(_, agent)| agent.id.as_str())
                .collect::<Vec<_>>();
            let attachments =
                revive_attachment_fields(&rows, &agents, &current_ids, &mutation, attachments)?;
            let predecessor: Option<ActiveOpLease> = bson::deserialize_from_bson(
                row.get("op_revive_predecessor_operation").cloned().ok_or_else(conflict)?,
            ).map_err(|error| corrupt(error.to_string()))?;
            let next = &mutation.sandbox;
            let mut fields = sandbox_replacement_fields(next).map_err(ApplyError::Domain)?;
            fields.insert("op_revive_receipt_sha256", receipt_sha256);
            crate::store::agent_receiver_pause::retain_revive_predecessor(&mut fields, &current, &ctx.lease)?;
            let outcomes = mutation
                .agents
                .iter()
                .map(|change| (&change.agent, change.expected_revision, &change.logs))
                .collect::<Vec<_>>();
            let attachment_evidence = attachments.iter().map(|(agent, identity)| {
                doc! {
                    "agent_id": agent.as_str(),
                    "runtime_attachment": identity,
                }
            }).collect::<Vec<_>>();
            let encode = |error: bson::error::Error| corrupt(error.to_string());
            let write = phases.prepare_phase_c(
                ctx,
                doc! {"$set": fields, "$unset": {REVIVE_TRIGGER_COMMAND: ""}},
                doc! {
                    "dispatch_sha256": dispatch_sha256,
                    "receipt_sha256": receipt_sha256,
                    "agents": bson::serialize_to_bson(&outcomes).map_err(encode)?,
                    "attachments": attachment_evidence,
                    "tombstones": bson::serialize_to_bson(&tombstones).map_err(encode)?,
                    "events": bson::serialize_to_bson(&mutation.events).map_err(encode)?,
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let published = scope.publish_sandbox_terminal(&phases, &write).await?;
            match forward_revive_owner_closure(
                published,
                reopen_slots,
                predecessor.as_ref(),
                row.get(PAUSE_PROOF).filter(|value| **value != bson::Bson::Null),
            ) {
                ForwardReviveOwnerClosure::Return(outcome) => return Ok(outcome),
                ForwardReviveOwnerClosure::WithClosure { slots, predecessor, pause_proof } => {
                    let pause = bson::deserialize_from_bson(pause_proof.clone())
                        .map_err(|error| corrupt(error.to_string()))?;
                    Box::pin(self.carry_owner_stop_closure(
                        &mut scope,
                        &current,
                        next,
                        &slots,
                        ReviveClosureEvidence {
                            pause,
                            predecessor,
                            revive: &ctx.lease,
                            dispatch: dispatch_sha256,
                            receipt: receipt_sha256,
                            home: &dispatch.home_identity,
                            boot: &dispatch.boot_id,
                            generation: ctx.runtime_generation,
                        },
                    )).await?;
                }
                ForwardReviveOwnerClosure::WithoutClosure => {}
            }
            let mut legacy = Vec::new();
            for change in &mutation.agents {
                let index = revive_roster_index(&current_ids, change.agent.id.as_str())
                    .ok_or_else(conflict)?;
                let (row, agent) = (&rows[index], &agents[index]);
                let attachment = attachments.get(&agent.id);
                match forward_revive_agent_writer(
                    change.agent.status,
                    attachment.is_some(),
                    || read_format(row).map_err(ApplyError::Domain),
                    conflict(),
                )? {
                    ForwardReviveAgentWriter::Segmented => {
                        self.publish_retained_agent_in_scope(
                            &mut scope,
                            &ctx.lease,
                            agent,
                            change,
                            &mutation.appended_at,
                            RetainedAgentPublication::Revive(attachment, &ctx.lease.op_id, predecessor.as_ref()),
                        )
                        .await?;
                    }
                    ForwardReviveAgentWriter::Legacy => {
                        legacy.push((row, agent, change, attachment));
                    }
                }
            }
            let session = scope.release();
            let companions = forward_revive_post_write(
                credential, legacy, &tombstones, mutation.events,
            );
            for companion in companions {
                match companion {
                    Companion::VerifyCredential((custody, authority)) => {
                        let material = custody.get_in_session(&current.id, authority.generation, session)
                            .await
                            .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
                            .ok_or_else(conflict)?;
                        if !allows_retained_revive_credential(
                            (material.sandbox_id.as_str(), material.owner.as_str()),
                            (current.id.as_str(), current.owner.as_str()),
                            |check| match check {
                                ReviveCredentialCheck::SourceIdentity => material.source == current.credential.source,
                                ReviveCredentialCheck::AuthorityIdentity => material.authority == *authority,
                                ReviveCredentialCheck::SourceMaterial => material.matches_source(),
                                ReviveCredentialCheck::Connection => material.matches_connection(&current),
                                ReviveCredentialCheck::NextAuthority => next.credential.current.as_ref() == Some(authority),
                            },
                        ) {
                            return Err(conflict());
                        }
                    }
                    Companion::PublishLegacy(legacy) => {
                        for (row, agent, change, attachment) in legacy {
                            self.publish_legacy_retained_agent(
                                session, row, agent, change, &mutation.appended_at,
                                RetainedAgentPublication::Revive(attachment, &ctx.lease.op_id, predecessor.as_ref()),
                            )
                            .await?;
                        }
                    }
                    Companion::ClearTombstones(tombstones) => {
                        self.clear_retained_reopen_tombstones(session, next, ctx.lease.op_fence, tombstones)
                            .await?;
                    }
                    Companion::SettleCommands => {
                        self.settle_published_revive_commands(
                            session, ctx, &mutation.agents, &mutation.appended_at, &row,
                        )
                        .await?;
                    }
                    Companion::RecordUsage => {
                        crate::store::sandbox_usage::save::record_saved(self, session, next, current.revision)
                            .await?;
                    }
                    Companion::AppendEvents(events) => {
                        for event in events {
                            crate::store::sandbox_events::append_in_transaction(
                                self,
                                session,
                                &next.id,
                                mutation.appended_at.clone(),
                                event,
                            )
                            .await?;
                        }
                    }
                }
            }
            let agent_statuses: Vec<_> = mutation
                .agents
                .iter()
                .map(|change| change.agent.status)
                .collect();
            let ready_agents = revive_ready_notification_indices(&agent_statuses)
                .into_iter()
                .map(|index| mutation.agents[index].agent.id.clone())
                .collect();
            terminal = Some((write, ready_agents, mutation.agents.len(), tombstones.len()));
            Ok(Confirmed::Applied(()))
        }.await;
        let (write, ready_agents, requested_count, tombstone_count) =
            match staged_terminal(staged, terminal) {
                StagedTerminal::Commit(result) => result,
                StagedTerminal::Abort(outcome) => {
                    session.abort_guarded().await.map_err(db_unavailable)?;
                    return outcome.map_err(domain_error);
                }
            };
        let result = match settled_commit(commit_transaction(&mut session).await) {
            SettledCommit::Applied => Confirmed::Applied(()),
            SettledCommit::ReadBack(error) => {
                phases
                    .confirm_revive_terminal_commit(&session, &write, error)
                    .await?
            }
            SettledCommit::Unavailable(error) => {
                return Err(db_unavailable(error));
            }
        };
        let ready_count = ready_agents.len();
        self.notify_revived_agents(&ctx.sandbox_id, ready_agents);
        self.agent_parent_ready.notify_waiters();
        self.sandbox_admitted.notify_one();
        self.notify_workspace_admitted(&ctx.sandbox_id);
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            generation = ctx.runtime_generation,
            ready_count,
            failed_count = requested_count - ready_count,
            tombstone_count,
            receipt_sha256 = %receipt_sha256,
            "Revive publication confirmed"
        );
        Ok(result)
    }
}

/// The complete retained Revive admission projection, shared with runtime loss.
pub(in crate::store) fn retained_revive_fields(
    row: &Document,
    source: &Sandbox,
    next: &Sandbox,
    lease: &ActiveOpLease,
    owner_epoch: u64,
) -> Result<Document, ApplyError> {
    let image = source
        .retained_runtime_binding()
        .map(|binding| binding.runtime_version.as_str())
        .filter(|image| crate::agent_lifecycle::valid_immutable_image(image))
        .ok_or_else(conflict)?;
    let mut fields = retained_operation_fields(row, next, owner_epoch)?;
    let predecessor = super::revive_predecessor(row, source)?;
    let pause_proof = crate::store::agent_stop_runtime::capture_pause_proof_for_revive(
        row,
        source,
        predecessor.as_ref(),
    )?;
    fields.insert(
        "op_revive_predecessor_operation",
        bson::serialize_to_bson(&predecessor).map_err(|error| corrupt(error.to_string()))?,
    );
    fields.insert(
        PAUSE_PROOF,
        bson::serialize_to_bson(&pause_proof).map_err(|error| corrupt(error.to_string()))?,
    );
    fields.insert(
        "runtime_generation",
        signed(
            next.lifecycle.runtime_generation_high_water,
            "runtime generation",
        )
        .map_err(corrupt)?,
    );
    fields.insert("runtime_image", image);
    if let Some(target) = next.pending_followup_update() {
        fields.insert("pending_followup_update", target);
    }
    let renewal = capture_revive_credential_renewal(next, lease.deadline_at_ms)?;
    fields.insert(
        "op_revive_credential_renewal",
        bson::serialize_to_bson(&renewal).map_err(|error| corrupt(error.to_string()))?,
    );
    Ok(fields)
}

fn revive_attachment_fields(
    rows: &[Document],
    current: &[layer2_core::sandbox::Agent],
    current_ids: &[&str],
    mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
    attachments: Vec<(
        layer2_core::AgentId,
        layer3_adapter::hosted::HostedAttachmentIdentity,
    )>,
) -> Result<BTreeMap<layer2_core::AgentId, Document>, ApplyError> {
    let sandbox = &mutation.sandbox;
    let runtime = sandbox.runtime.as_ref().ok_or_else(conflict)?;
    let generation = runtime
        .provision_generation
        .filter(|generation| *generation > 0)
        .ok_or_else(conflict)?;
    let generation_bson = signed(generation, "attachment generation").map_err(corrupt)?;
    let mutation_ids = mutation.agents.iter()
        .map(|change| change.agent.id.as_str())
        .collect::<Vec<_>>();
    let mut fields = BTreeMap::new();
    for (id, proof) in attachments {
        let agent_index = revive_roster_index(&mutation_ids, id.as_str()).ok_or_else(conflict)?;
        let agent = &mutation.agents[agent_index].agent;
        let current_index = revive_roster_index(current_ids, id.as_str()).ok_or_else(conflict)?;
        let (row, previous) = (&rows[current_index], &current[current_index]);
        let conversation_generation =
            revive_attachment_generation(previous.conversation.runtime_generation, generation)
                .ok_or_else(conflict)?;
        if !revive_attachment_matches(
            ReviveAttachmentTarget {
                status: agent.status,
                agent_parent: (agent.sandbox_id.as_str(), agent.owner.as_str()),
                sandbox_parent: (sandbox.id.as_str(), sandbox.owner.as_str()),
                agent: id.as_str(),
                runtime: &runtime.runtime_id,
                boot: runtime.boot_id.as_deref(),
                conversation: agent.conversation.conversation_id.as_deref(),
                generation: agent.conversation.runtime_generation,
                expected_generation: conversation_generation,
            },
            ReviveAttachment {
                slot: proof.slot.as_str(),
                runtime: &proof.runtime.0,
                boot: &proof.boot_id,
                fence: proof.authority_fence,
                operation: &proof.rt_op_id,
                conversation: proof.conversation_id.0.as_ref(),
            },
        ) {
            return Err(conflict());
        }
        let conversation_generation_bson = signed(
            conversation_generation,
            "attachment conversation generation",
        )
        .map_err(corrupt)?;
        let stream_id = crate::store::agent_conversation_store::checkpoint::reopened_stream(
            row,
            previous,
            agent,
            conversation_generation,
        )
        .map_err(ApplyError::Domain)?;
        let attachment = doc! {
            "version": 1_i64, "runtime_id": proof.runtime.0,
            "provision_generation": generation_bson, "boot_id": proof.boot_id,
            "rt_op_id": proof.rt_op_id,
            "authority_fence": signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": conversation_generation_bson, "stream_id": stream_id,
        };
        if fields.insert(id, attachment).is_some() {
            return Err(conflict());
        }
    }
    Ok(fields)
}
