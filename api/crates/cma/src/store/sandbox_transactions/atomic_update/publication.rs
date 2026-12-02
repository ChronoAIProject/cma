use super::dispatch::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::terminal::{image_update_replay, require_dispatch, ImageUpdateTerminal};
use super::{
    conflict, corrupt, guarded, read_sandbox, read_target, ApplyError, ImageUpdateBatchDispatch,
};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::store::agent_log_segments::{read_format, transaction_scope::TransactionScope};
use crate::store::agents::read_agent;
use crate::store::sandbox_controls::atomic_pause_revive::RetainedAgentPublication;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    SandboxLifecycleAgentMutation, SandboxStoreError, MAX_SANDBOX_LIFECYCLE_AGENTS,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxHomeRecovery,
    SandboxStatus,
};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::{doc, Document};
use std::collections::BTreeMap;

pub(crate) struct ImageUpdatePublication<'a> {
    pub(crate) dispatch: &'a ImageUpdateBatchDispatch,
    pub(crate) receipt_sha256: &'a str,
    pub(crate) custody: &'a MongoSandboxCredentialStore,
    pub(crate) credential: &'a SandboxCredentialAuthority,
    pub(crate) rollback: Option<(QuiescenceProof, RollbackCause)>,
}

pub(crate) struct ImageUpdateReopenSnapshot {
    pub(crate) sandbox: Sandbox,
    pub(crate) agents: Vec<Agent>,
    pub(crate) output_streams: BTreeMap<AgentId, uuid::Uuid>,
}

pub(crate) struct ImageUpdateReopenChanges {
    pub(crate) next: Sandbox,
    pub(crate) agents: Vec<SandboxLifecycleAgentMutation>,
    pub(crate) attachments: BTreeMap<AgentId, HostedAttachmentIdentity>,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
}

impl MongoSandboxStore {
    pub(crate) async fn publish_image_update_paused(
        &self,
        ctx: &OperationContext,
        suspended: RuntimeBinding,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || ctx.lease.phase != OpExecPhase::FencingRollback
            || !proof.matches(ctx)
        {
            return Ok(Confirmed::Superseded);
        }
        let phases = self.sandbox_phases("rotating");
        let now_ms = phases.server_time_ms().await?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        crate::store::sandbox_mongo::start_transaction(&mut session)
            .await
            .map_err(unavailable)?;
        let operation = async {
            match check_fence(&self.sandboxes, &mut session, ctx.resource_id(), ctx.lease.op_fence)
                .await
                .map_err(guarded)?
            {
                FenceCheck::Current => (),
                FenceCheck::StaleFence => return Ok((Confirmed::StaleFence, None)),
                FenceCheck::Superseded => return Ok((Confirmed::Superseded, None)),
            }
            let receipt_sha256 = layer2_core::profiles::content_digest(&(
                &suspended, proof.observation(), cause,
            )).map_err(|error| corrupt(error.to_string()))?;
            let rollback_generation = ctx.runtime_generation.checked_add(1).ok_or_else(conflict)?;
            let filter = sandbox_phase_filter("rotating", ctx, OpExecPhase::FencingRollback, true)
                .map_err(ApplyError::Domain)?;
            let Some(row) = self.sandboxes.find_one(filter).session(&mut session).await
                .map_err(ApplyError::Driver)?
            else {
                let replay = image_update_replay(
                    ctx, SandboxStatus::Paused, &receipt_sha256, rollback_generation, true,
                ).map_err(ApplyError::Domain)?;
                let matched = self.sandboxes.find_one(replay).projection(doc! {"_id": 1})
                    .session(&mut session).await.map_err(ApplyError::Driver)?.is_some();
                return Ok((if matched { Confirmed::Replayed(()) } else { Confirmed::Superseded }, None));
            };
            let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
            let leg = super::permits::read_rollback(&row, &target)?.ok_or_else(conflict)?;
            let generation = suspended.provision_generation.ok_or_else(conflict)?;
            if suspended.runtime_id != target.original.runtime_id
                || suspended.runtime_version != target.original.runtime_version
                || (generation != leg.generation && suspended != target.original)
            {
                return Err(conflict());
            }
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let mut next = current.clone();
            let home = next.lifecycle.home.as_ref().and_then(|home| home.attachment())
                .ok_or_else(conflict)?;
            next.runtime = None;
            next.lifecycle.suspended_runtime = Some(Box::new(suspended));
            next.lifecycle.runtime_generation_high_water = leg.generation;
            next.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
                home_identity: home.identity().map_err(|error| corrupt(error.to_string()))?,
                source_generation: generation,
                resume_pause: None,
            }));
            next.transition(SandboxStatus::Paused, super::rfc3339_from_millis(now_ms)?, None)
                .map_err(|error| corrupt(error.to_string()))?;
            next.validate().map_err(|error| corrupt(error.to_string()))?;
            let (write, _) = self.prepare_image_update_terminal(ctx, &row, &current, ImageUpdateTerminal {
                next: &next,
                dispatch: None,
                receipt_sha256: &receipt_sha256,
                companions: doc! {"suspended_generation": super::signed(generation, "suspended generation").map_err(corrupt)?},
                rollback: Some((proof, cause)),
            })?;
            let outcome = phases.publish_terminal_in_session(&write, &mut session).await?;
            if outcome == Confirmed::Applied(()) {
                self.append_image_update_status(&mut session, &current, &next).await?;
            }
            Ok((outcome, Some(write)))
        }.await;
        match operation {
            Ok((Confirmed::Applied(()), Some(write))) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(Confirmed::Applied(())),
                    CommitOutcome::Unknown(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        Err(unavailable(error))
                    }
                }
            }
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map(|(outcome, _)| outcome).map_err(domain)
            }
        }
    }

    /// Verify the receipt against the current participant snapshot and commit
    /// the parent, per-slot publications, and exact tombstones together.
    pub(crate) async fn publish_image_update_reopen(
        &self,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_>,
        verify: impl FnOnce(
            ImageUpdateReopenSnapshot,
        ) -> Result<ImageUpdateReopenChanges, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let phases = self.sandbox_phases("rotating");
        let outcome = match self
            .stage_image_update_reopen(scope, ctx, publication, verify)
            .await
        {
            Ok((Confirmed::Applied(()), Some(write))) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Confirmed::Applied(()),
                    CommitOutcome::Unknown(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await?
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(unavailable(error))
                    }
                }
            }
            other => {
                session.abort_guarded().await.map_err(unavailable)?;
                return other.map(|(outcome, _)| outcome).map_err(domain);
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        Ok(outcome)
    }

    async fn stage_image_update_reopen(
        &self,
        mut scope: TransactionScope<'_>,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_>,
        verify: impl FnOnce(
            ImageUpdateReopenSnapshot,
        ) -> Result<ImageUpdateReopenChanges, SandboxStoreError>,
    ) -> Result<(Confirmed<()>, Option<SandboxTerminalWrite>), ApplyError> {
        let phase = if publication.rollback.is_some() {
            OpExecPhase::FencingRollback
        } else {
            OpExecPhase::Executing
        };
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage || ctx.lease.phase != phase {
            return Ok((Confirmed::Superseded, None));
        }
        let id = ctx.resource_id();
        match scope
            .check_lifecycle_fence(&self.sandboxes, id, ctx.lease.op_fence)
            .await
            .map_err(guarded)?
        {
            FenceCheck::Current => (),
            FenceCheck::StaleFence => return Ok((Confirmed::StaleFence, None)),
            FenceCheck::Superseded => return Ok((Confirmed::Superseded, None)),
        }
        let predicate =
            sandbox_phase_filter("rotating", ctx, phase, true).map_err(ApplyError::Domain)?;
        let Some(row) = scope
            .find_one(&self.sandboxes, predicate.clone())
            .await
            .map_err(ApplyError::Driver)?
        else {
            let replay = image_update_replay(
                ctx,
                SandboxStatus::Active,
                publication.receipt_sha256,
                publication.dispatch.receiver.generation,
                publication.rollback.is_some(),
            )
            .map_err(ApplyError::Domain)?;
            return Ok((
                if scope
                    .find_projected(&self.sandboxes, replay, doc! {"_id": 1})
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    Confirmed::Replayed(())
                } else {
                    Confirmed::Superseded
                },
                None,
            ));
        };
        let field = if publication.rollback.is_some() {
            ANCHOR_DISPATCH
        } else {
            TARGET_DISPATCH
        };
        require_dispatch(&row, field, Some(publication.dispatch))?;
        let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let paused_agents = doc! {"sandbox_id": id, "status": "paused"};
        let rows = scope
            .find_page(
                &self.agents,
                paused_agents.clone(),
                doc! {"_id": 1},
                MAX_SANDBOX_LIFECYCLE_AGENTS as u32,
            )
            .await
            .map_err(ApplyError::Driver)?;
        if rows.len() == MAX_SANDBOX_LIFECYCLE_AGENTS {
            let last_id = rows[MAX_SANDBOX_LIFECYCLE_AGENTS - 1]
                .get_str("_id")
                .map_err(|error| corrupt(error.to_string()))?;
            if scope
                .find_projected(
                    &self.agents,
                    doc! {"$and": [paused_agents, {"_id": {"$gt": last_id}}]},
                    doc! {"_id": 1},
                )
                .await
                .map_err(ApplyError::Driver)?
                .is_some()
            {
                return Err(conflict());
            }
        }
        let agents = rows
            .iter()
            .map(read_agent)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        let mut output_streams = BTreeMap::new();
        for (row, agent) in rows.iter().zip(&agents) {
            if agent.sandbox_id != sandbox.id
                || agent.owner != sandbox.owner
                || agent.status != AgentStatus::Paused
            {
                return Err(conflict());
            }
            if let Some(output) = crate::store::agent_conversation_store::checkpoint::read(row)
                .map_err(ApplyError::Domain)?
                .filter(|position| position.matches(agent))
                .and_then(|position| position.output)
            {
                let stream = uuid::Uuid::parse_str(&output.stream_id)
                    .map_err(|error| corrupt(error.to_string()))?;
                output_streams.insert(agent.id.clone(), stream);
            }
        }
        let changes = verify(ImageUpdateReopenSnapshot {
            sandbox: sandbox.clone(),
            agents: agents.clone(),
            output_streams,
        })
        .map_err(ApplyError::Domain)?;
        if changes.agents.len() != agents.len()
            || changes.tombstones != publication.dispatch.tombstones
        {
            return Err(conflict());
        }
        let attachments = attachment_fields(ctx, &changes)?;
        let outcomes = changes
            .agents
            .iter()
            .map(|change| (&change.agent, change.expected_revision, &change.logs))
            .collect::<Vec<_>>();
        let attachment_rows = attachments
            .iter()
            .map(|(id, attachment)| {
                doc! {"agent_id": id.as_str(), "runtime_attachment": attachment}
            })
            .collect::<Vec<_>>();
        let encode = |error: mongodb::bson::error::Error| corrupt(error.to_string());
        let companions = doc! {
            "dispatch_sha256": &publication.dispatch.payload_sha256,
            "agents": mongodb::bson::serialize_to_bson(&outcomes).map_err(encode)?,
            "attachments": attachment_rows,
            "tombstones": mongodb::bson::serialize_to_bson(&changes.tombstones).map_err(encode)?,
        };
        let rollback = publication.rollback.is_some();
        let (write, anchor_deadline) = self.prepare_image_update_terminal(
            ctx,
            &row,
            &sandbox,
            ImageUpdateTerminal {
                next: &changes.next,
                dispatch: Some(publication.dispatch),
                receipt_sha256: publication.receipt_sha256,
                companions,
                rollback: publication.rollback,
            },
        )?;
        if let Some(deadline) = anchor_deadline {
            let filter =
                doc! {"$and": [predicate, {"$expr": {"$lt": [{"$toLong": "$$NOW"}, deadline]}}]};
            let outcome = scope
                .update_one(
                    &self.sandboxes,
                    filter,
                    doc! {"$set": {"op_image_update_anchor_receipt": publication.receipt_sha256}},
                )
                .await
                .map_err(ApplyError::Driver)?;
            if outcome.matched_count != 1 {
                return Ok((Confirmed::Superseded, None));
            }
        }
        let phases = self.sandbox_phases("rotating");
        let published = scope.publish_sandbox_terminal(&phases, &write).await?;
        if published != Confirmed::Applied(()) {
            return Ok((published, None));
        }

        let kind = |attachment| {
            if rollback {
                RetainedAgentPublication::UpdateRollback(attachment)
            } else {
                RetainedAgentPublication::UpdateTarget(attachment)
            }
        };
        let mut legacy = Vec::new();
        for change in &changes.agents {
            let (row, agent) = rows
                .iter()
                .zip(&agents)
                .find(|(_, agent)| agent.id == change.agent.id)
                .ok_or_else(conflict)?;
            let attachment = attachments.get(&agent.id);
            if attachment.is_some() != (change.agent.status == AgentStatus::Ready) {
                return Err(conflict());
            }
            if read_format(row).map_err(ApplyError::Domain)?.is_some() {
                self.publish_retained_agent_in_scope(
                    &mut scope,
                    &ctx.lease,
                    agent,
                    change,
                    &changes.next.updated_at,
                    kind(attachment),
                )
                .await?;
            } else {
                legacy.push((row, agent, change, attachment));
            }
        }
        let session = scope.release();
        let material = publication
            .custody
            .get_in_session(&sandbox.id, publication.credential.generation, session)
            .await
            .map_err(|error| ApplyError::Domain(SandboxStoreError::Unavailable(error.to_string())))?
            .ok_or_else(conflict)?;
        if material.sandbox_id != sandbox.id
            || material.owner != sandbox.owner
            || material.source != sandbox.credential.source
            || material.authority != *publication.credential
            || !material.matches_source()
            || !material.matches_connection(&sandbox)
            || changes.next.credential != sandbox.credential
            || sandbox.credential.current.as_ref() != Some(publication.credential)
            || sandbox.credential.pending.is_some()
        {
            return Err(conflict());
        }
        for (row, agent, change, attachment) in legacy {
            self.publish_legacy_retained_agent(
                session,
                row,
                agent,
                change,
                &changes.next.updated_at,
                kind(attachment),
            )
            .await?;
        }
        self.clear_retained_reopen_tombstones(
            session,
            &changes.next,
            ctx.lease.op_fence,
            &changes.tombstones,
        )
        .await?;
        self.append_image_update_status(session, &sandbox, &changes.next)
            .await?;
        Ok((published, Some(write)))
    }
}

fn attachment_fields(
    ctx: &OperationContext,
    changes: &ImageUpdateReopenChanges,
) -> Result<BTreeMap<AgentId, Document>, ApplyError> {
    let binding = changes.next.runtime.as_ref().ok_or_else(conflict)?;
    let generation = binding.provision_generation.ok_or_else(conflict)?;
    let generation_bson = super::signed(generation, "attachment generation").map_err(corrupt)?;
    changes.attachments.iter().map(|(id, proof)| {
        let agent = changes.agents.iter().find(|change| &change.agent.id == id)
            .map(|change| &change.agent).ok_or_else(conflict)?;
        if agent.status != AgentStatus::Ready
            || agent.owner != changes.next.owner || agent.sandbox_id != changes.next.id
            || proof.slot.as_str() != id.as_str() || proof.runtime.0 != binding.runtime_id
            || binding.boot_id.as_ref() != Some(&proof.boot_id)
            || proof.authority_fence != ctx.lease.op_fence
            || proof.rt_op_id.is_empty()
            || agent.conversation.conversation_id.as_deref() != Some(proof.conversation_id.0.as_ref())
            || agent.conversation.runtime_generation != Some(generation)
        {
            return Err(conflict());
        }
        Ok((id.clone(), doc! {
            "version": 1_i64,
            "runtime_id": &proof.runtime.0,
            "provision_generation": generation_bson,
            "boot_id": &proof.boot_id,
            "rt_op_id": &proof.rt_op_id,
            "authority_fence": super::signed(proof.authority_fence, "attachment fence").map_err(corrupt)?,
            "conversation_id": proof.conversation_id.0.as_ref(),
            "conversation_generation": generation_bson,
            "stream_id": proof.stream_id.map(|stream| stream.to_string()),
        }))
    }).collect()
}

fn domain(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
