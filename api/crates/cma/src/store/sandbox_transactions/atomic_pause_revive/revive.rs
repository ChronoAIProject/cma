use crate::store::agent_stop_runtime::{ReviveClosureEvidence, PAUSE_PROOF};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::sandbox_replacement_fields;
use cma_am_mongo_primitives::guarded::FenceCheck;
use layer2_core::sandbox::lifecycle::{
    ActiveOpLease, AdmissionRequest, MajorOpKind, OpExecPhase, SandboxStatus,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{self, doc, Document};
use mongodb::ClientSession;
use std::collections::{BTreeMap, BTreeSet};

use super::super::transaction::retained_operation_fields;
use super::readback::read_revive_authority;
use super::{
    conflict, corrupt, db_unavailable, domain_error, guarded_error, retained_publication_filter,
    CurrentRevivePublication, RetainedAgentPublication, ReviveCredentialRenewal,
};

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
        use crate::store::lifecycle_execution::{load_sandbox_agents, LifecycleLoadError};

        let row = self
            .read_retained_admission(session, current, AdmissionRequest::Revive)
            .await?;
        let transition = next
            .admitted_retained_runtime_transition()
            .ok_or_else(conflict)?;
        let agents = load_sandbox_agents(self, &current.id, session)
            .await
            .map_err(|error| match error {
                LifecycleLoadError::Domain(error) => ApplyError::Domain(error),
                LifecycleLoadError::Driver(error) => ApplyError::Driver(error),
            })?;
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
        use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationResource};
        use crate::store::agent_log_segments::read_format;
        use crate::store::agent_log_segments::transaction_scope::TransactionScope;
        use crate::store::agents::read_agent;
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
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
            match scope.check_lifecycle_fence(&self.sandboxes, id, ctx.lease.op_fence)
                .await.map_err(guarded_error)? {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }

            let mut predicate = sandbox_phase_filter(
                SandboxStatus::Reviving.as_str(),
                ctx,
                OpExecPhase::Executing,
                true,
            )
            .map_err(ApplyError::Domain)?;
            predicate.insert(
                "$and",
                [doc! {
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] }
                }],
            );
            let current_row = scope
                .find_one(&self.sandboxes, predicate.clone())
                .await
                .map_err(ApplyError::Driver)?;
            let Some(row) = current_row else {
                return if scope
                    .find_projected(&self.sandboxes, replay.clone(), doc! {"_id": 1})
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let (current, dispatch) =
                read_revive_authority(&row, ctx.runtime_generation, dispatch_sha256)?;
            let rows = self
                .retained_agents_in_scope(&mut scope, doc! {"sandbox_id": id, "status": "paused"})
                .await?;
            let agents = rows
                .iter()
                .map(read_agent)
                .collect::<Result<Vec<_>, _>>()
                .map_err(ApplyError::Domain)?;
            if agents
                .iter()
                .any(|agent| agent.sandbox_id != current.id || agent.owner != current.owner)
            {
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
                credential_renewal: ReviveCredentialRenewal::admitted(&row, &current)?,
                runtime: layer3_adapter::RuntimeHandle::new(dispatch.runtime_id),
                receiver: layer3_adapter::wire::v4::RuntimeIdentity {
                    sandbox_id: id.to_owned(),
                    generation: ctx.runtime_generation,
                    home_identity: dispatch.home_identity.clone(),
                    boot_id: dispatch.boot_id.clone(),
                },
            })
            .map_err(ApplyError::Domain)?;
            let attachments = revive_attachment_fields(&rows, &agents, &mutation, attachments)?;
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
                doc! {"$set": fields},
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
            if published != Confirmed::Applied(()) {
                return Ok(published);
            }
            if let (Some(slots), Some(predecessor), Some(raw)) =
                (reopen_slots, predecessor.as_ref(), row.get(PAUSE_PROOF).filter(|value| **value != bson::Bson::Null))
            {
                let pause = bson::deserialize_from_bson(raw.clone())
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
            let mut legacy = Vec::new();
            for change in &mutation.agents {
                let (row, agent) = rows
                    .iter()
                    .zip(&agents)
                    .find(|(_, agent)| agent.id == change.agent.id)
                    .ok_or_else(conflict)?;
                let attachment = attachments.get(&agent.id);
                if attachment.is_some() != (change.agent.status == layer2_core::sandbox::AgentStatus::Ready) {
                    return Err(conflict());
                }
                if read_format(row).map_err(ApplyError::Domain)?.is_some() {
                    self.publish_retained_agent_in_scope(
                        &mut scope,
                        &ctx.lease,
                        agent,
                        change,
                        &mutation.appended_at,
                        RetainedAgentPublication::Revive(attachment, &ctx.lease.op_id, predecessor.as_ref()),
                    )
                    .await?;
                } else {
                    legacy.push((row, agent, change, attachment));
                }
            }
            let session = scope.release();
            if let Some((custody, authority)) = credential {
                let material = custody.get_in_session(&current.id, authority.generation, session)
                    .await
                    .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
                    .ok_or_else(conflict)?;
                if material.sandbox_id != current.id
                    || material.owner != current.owner
                    || material.source != current.credential.source
                    || material.authority != *authority
                    || !material.matches_source()
                    || !material.matches_connection(&current)
                    || next.credential.current.as_ref() != Some(authority)
                {
                    return Err(conflict());
                }
            }
            for (row, agent, change, attachment) in legacy {
                self.publish_legacy_retained_agent(
                    session, row, agent, change, &mutation.appended_at,
                    RetainedAgentPublication::Revive(attachment, &ctx.lease.op_id, predecessor.as_ref()),
                )
                    .await?;
            }
            self.clear_retained_reopen_tombstones(session, next, ctx.lease.op_fence, &tombstones)
                .await?;
            self.settle_published_revive_commands(session, ctx, &mutation)
                .await?;
            crate::store::sandbox_usage::save::record_saved(self, session, next, current.revision)
                .await?;
            for event in mutation.events {
                crate::store::sandbox_events::append_in_transaction(
                    self,
                    session,
                    &next.id,
                    mutation.appended_at.clone(),
                    event,
                )
                .await?;
            }
            let ready_count = mutation.agents.iter().filter(|change| {
                change.agent.status == layer2_core::sandbox::AgentStatus::Ready
            }).count();
            terminal = Some((write, ready_count, mutation.agents.len(), tombstones.len()));
            Ok(Confirmed::Applied(()))
        }.await;
        let (write, ready_count, requested_count, tombstone_count) = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(result)) => result,
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        let result = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Confirmed::Applied(()),
            CommitOutcome::Unknown(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await?
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                return Err(db_unavailable(error));
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        self.sandbox_admitted.notify_one();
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

    async fn settle_published_revive_commands(
        &self,
        session: &mut ClientSession,
        ctx: &crate::sandbox::worker::fenced_timeout::OperationContext,
        mutation: &layer2_core::sandbox::store::SandboxLifecycleMutation,
    ) -> Result<(), ApplyError> {
        use crate::store::agent_commands::binding::{CommandReviveOperation, ReviveSettlement};
        use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
        use layer2_core::sandbox::AgentStatus;

        for change in &mutation.agents {
            let child = &change.agent;
            let outcome = match child.status {
                AgentStatus::Ready => ReviveSettlement::Runnable,
                AgentStatus::Failed => ReviveSettlement::Failed(CommandFailure {
                    code: CommandFailureCode::AgentUnavailable,
                    at: mutation.appended_at.clone(),
                }),
                _ => return Err(conflict()),
            };
            self.settle_revive(
                session,
                CommandReviveOperation {
                    sandbox_id: &ctx.sandbox_id,
                    op_id: &ctx.lease.op_id,
                    op_fence: ctx.lease.op_fence,
                },
                &child.id,
                SandboxStatus::Active,
                outcome,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Domain(error) => {
                    ApplyError::Domain(crate::store::agent_commands::binding::domain_error(error))
                }
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
            })?;
        }
        Ok(())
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
    let renewal = ReviveCredentialRenewal::capture(next, lease.deadline_at_ms)?;
    fields.insert(
        "op_revive_credential_renewal",
        bson::serialize_to_bson(&renewal).map_err(|error| corrupt(error.to_string()))?,
    );
    Ok(fields)
}

fn revive_attachment_fields(
    rows: &[Document],
    current: &[layer2_core::sandbox::Agent],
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
    let mut fields = BTreeMap::new();
    for (id, proof) in attachments {
        let agent = mutation
            .agents
            .iter()
            .find(|change| change.agent.id == id)
            .map(|change| &change.agent)
            .ok_or_else(conflict)?;
        let (row, previous) = rows
            .iter()
            .zip(current)
            .find(|(_, previous)| previous.id == id)
            .ok_or_else(conflict)?;
        let conversation_generation = previous
            .conversation
            .runtime_generation
            .filter(|value| *value > 0)
            .and_then(|value| value.checked_add(1))
            .map(|value| value.max(generation))
            .ok_or_else(conflict)?;
        if agent.status != layer2_core::sandbox::AgentStatus::Ready
            || agent.sandbox_id != sandbox.id
            || agent.owner != sandbox.owner
            || proof.slot.as_str() != id.as_str()
            || proof.runtime.0 != runtime.runtime_id
            || runtime.boot_id.as_ref() != Some(&proof.boot_id)
            || proof.authority_fence == 0
            || proof.rt_op_id.is_empty()
            || agent.conversation.conversation_id.as_deref()
                != Some(proof.conversation_id.0.as_ref())
            || agent.conversation.runtime_generation != Some(conversation_generation)
        {
            return Err(conflict());
        }
        let conversation_generation_bson =
            signed(conversation_generation, "attachment conversation generation")
                .map_err(corrupt)?;
        let stream_id = crate::store::agent_conversation_store::checkpoint::reopened_stream(
            row,
            previous,
            agent,
            conversation_generation,
        )
        .map_err(ApplyError::Domain)?;
        let attachment = doc! {
            "version": 1_i64,
            "runtime_id": proof.runtime.0,
            "provision_generation": generation_bson,
            "boot_id": proof.boot_id,
            "rt_op_id": proof.rt_op_id,
            "authority_fence": signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": conversation_generation_bson,
            "stream_id": stream_id,
        };
        if fields.insert(id, attachment).is_some() {
            return Err(conflict());
        }
    }
    Ok(fields)
}
