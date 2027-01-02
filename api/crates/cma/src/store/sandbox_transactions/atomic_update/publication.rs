use super::dispatch::{directories_match, ANCHOR_DISPATCH, TARGET_DISPATCH};
use super::pause_handoff::{attachment_fields, recovery_pause_replay, ImageUpdateReopenCompanions};
use super::terminal::{image_update_replay, require_dispatch, ImageUpdateTerminal};
use super::{
    conflict, corrupt, guarded, read_sandbox, read_target, ApplyError, ImageUpdateBatchDispatch,
};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::agent_log_segments::{read_format, transaction_scope::TransactionScope};
use crate::store::agents::read_agent;
use crate::store::sandbox_controls::atomic_pause_revive::RetainedAgentPublication;
use crate::store::sandbox_mongo::commit_transaction;
use crate::store::sandbox_transactions::SandboxTerminalWrite;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_schema::sandbox_phase_filter;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::retained_provider_readback::settlement_rules::{settled_commit, SettledCommit};
use cma_core_store::retained_revive_agents::rules::{
    paused_agent_lineage_matches, PausedAgentLineage,
};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_child_write, image_publication_roster, image_publication_scope, image_terminal_replay,
    image_terminal_stage, paused_image_source, ImageChildWrite, ImageTerminalReplay,
    ImageTerminalStage,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::{SandboxLifecycleAgentMutation, SandboxStoreError};
use layer2_core::sandbox::{
    Agent, RuntimeBinding, Sandbox, SandboxCredentialAuthority, SandboxHomeRecovery, SandboxStatus,
};
use layer2_core::AgentId;
use layer3_adapter::hosted::HostedAttachmentIdentity;
use layer3_adapter::wire::v4::RetainedDirectoryTombstone;
use mongodb::bson::doc;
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
}

pub(crate) struct ImageUpdateReopenChanges {
    pub(crate) next: Sandbox,
    pub(crate) agents: Vec<SandboxLifecycleAgentMutation>,
    pub(crate) attachments: BTreeMap<AgentId, HostedAttachmentIdentity>,
    pub(crate) tombstones: Vec<RetainedDirectoryTombstone>,
}

type ReopenVerification = Result<ImageUpdateReopenChanges, SandboxStoreError>;
type ReopenPublication = Result<(Confirmed<()>, Option<SandboxTerminalWrite>), ApplyError>;

impl MongoSandboxStore {
    // formal: blocked — Publish the stopped original or anchor with its terminal receipt. | MongoDB transaction and cross-crate binding projection | Pass the stored original, stopped binding and reserved generation to paused_image_source, then settle the exact write with image_terminal_stage and settled_commit. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::expired_rollback_anchor_without_permit_parks_the_stopped_target
    pub(crate) async fn publish_image_update_paused(
        &self,
        ctx: &OperationContext,
        suspended: RuntimeBinding,
        proof: QuiescenceProof,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if !image_publication_scope(ctx.lease.op_kind, ctx.lease.phase, true) || !proof.matches(ctx)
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
                return Ok((image_terminal_replay(ImageTerminalReplay::NoStagedRow, matched), None));
            };
            let target = read_target(&row, ctx).map_err(ApplyError::Domain)?;
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let leg = super::permits::read_rollback(&row, &target, &current)?.ok_or_else(conflict)?;
            let generation = paused_image_source(
                super::image_binding(&target.original),
                super::image_binding(&suspended),
                leg.generation,
            ).ok_or_else(conflict)?;
            current.require_unpublished_runtime_quiescence().map_err(|_| conflict())?;
            let mut next = current.clone();
            if let Some(pause) = current.retained_home_recovery().and_then(|source| source.resume_pause.as_ref()) {
                next.lifecycle.paused_notice.clone_from(&pause.notice);
            }
            next.lifecycle.unpublished_recovery = None;
            next.lifecycle.unpublished_recovery_attempted = false;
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
                next: &mut next,
                dispatch: None,
                receipt_sha256: &receipt_sha256,
                companions: doc! {"suspended_generation": super::signed(generation, "suspended generation").map_err(corrupt)?},
                rollback: Some((proof, cause)),
            })?;
            let outcome = phases.publish_terminal_in_session(&write, &mut session).await?;
            if outcome == Confirmed::Applied(()) {
                self.append_image_update_status(
                    &mut session,
                    &current,
                    &next,
                    &ctx.lease.op_id,
                    true,
                )
                    .await?;
            }
            Ok((outcome, Some(write)))
        }.await;
        match image_terminal_stage(operation) {
            ImageTerminalStage::Commit(write) => {
                match settled_commit(commit_transaction(&mut session).await) {
                    SettledCommit::Applied => Ok(Confirmed::Applied(())),
                    SettledCommit::ReadBack(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await
                    }
                    SettledCommit::Unavailable(error) => Err(unavailable(error)),
                }
            }
            ImageTerminalStage::Abort(result) => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map_err(domain)
            }
        }
    }

    /// Verify the receipt against the current participant snapshot and commit
    /// the parent, per-slot publications, and exact tombstones together.
    /// The publication is allocated before the caller polls it: boxing inside
    /// an async caller would still reserve its construction temporary there.
    pub(crate) fn publish_image_update_reopen<'a>(
        &'a self,
        ctx: &'a OperationContext,
        publication: ImageUpdatePublication<'a>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> ReopenVerification + Send + 'a,
    ) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(self.publish_image_update_reopen_inner(ctx, publication, verify))
    }

    // formal: blocked — Settle the reopen transaction and confirm an unknown commit against its write. | MongoDB transaction and receipt readback | Apply image_terminal_stage to the complete staging result and settled_commit to the server reply before confirming the exact write. | store::sandbox_transactions::atomic_update::late_target_tests::settled_rollback::settled_rollback_commits_once_releases_for_pause_revive_update_and_recognizes_cand13_2_row
    async fn publish_image_update_reopen_inner(
        &self,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> ReopenVerification + Send,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let phases = self.sandbox_phases("rotating");
        let admitted_at_ms = phases.server_time_ms().await?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let staged = self
            .stage_image_update_reopen(scope, ctx, publication, verify, admitted_at_ms)
            .await;
        let outcome = match image_terminal_stage(staged) {
            ImageTerminalStage::Commit(write) => {
                match settled_commit(commit_transaction(&mut session).await) {
                    SettledCommit::Applied => Confirmed::Applied(()),
                    SettledCommit::ReadBack(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await?
                    }
                    SettledCommit::Unavailable(error) => return Err(unavailable(error)),
                }
            }
            ImageTerminalStage::Abort(other) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return other.map_err(domain);
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        self.sandbox_admitted.notify_one();
        Ok(outcome)
    }

    /// Allocate the staged transaction before the publication driver polls it.
    fn stage_image_update_reopen<'a, 's: 'a>(
        &'a self,
        scope: TransactionScope<'s>,
        ctx: &'a OperationContext,
        publication: ImageUpdatePublication<'a>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> ReopenVerification + Send + 'a,
        admitted_at_ms: i64,
    ) -> BoxFuture<'a, ReopenPublication> {
        Box::pin(self.stage_image_update_reopen_inner(
            scope,
            ctx,
            publication,
            verify,
            admitted_at_ms,
        ))
    }

    // formal: blocked — Read the retained Agent page and refuse foreign or non-Paused Agents before verifying the receipt. | MongoDB transaction and ordered Agent decoding | Pass each decoded Agent's Sandbox, owner and exact status tag to paused_agent_lineage_matches before invoking the receipt verification callback. | store::sandbox_transactions::atomic_update::late_target_tests::receiver_dispatch::image_update_reopen_refuses_a_foreign_paused_agent_before_verification
    async fn stage_image_update_reopen_inner(
        &self,
        mut scope: TransactionScope<'_>,
        ctx: &OperationContext,
        publication: ImageUpdatePublication<'_>,
        verify: impl FnOnce(ImageUpdateReopenSnapshot) -> ReopenVerification + Send,
        admitted_at_ms: i64,
    ) -> ReopenPublication {
        if !image_publication_scope(
            ctx.lease.op_kind,
            ctx.lease.phase,
            publication.rollback.is_some(),
        ) {
            return Ok((Confirmed::Superseded, None));
        }
        let phase = ctx.lease.phase;
        let id = ctx.resource_id();
        match scope
            .check_lifecycle_fence(&self.sandboxes, id, ctx.lease.op_fence)
            .await
            .map_err(guarded)?
        {
            FenceCheck::Current => (),
            FenceCheck::StaleFence => {
                let replay = recovery_pause_replay(ctx, &publication, None)?;
                let confirmed = scope
                    .find_projected(&self.sandboxes, replay, doc! {"_id": 1})
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some();
                return Ok((
                    image_terminal_replay(ImageTerminalReplay::Displaced, confirmed),
                    None,
                ));
            }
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
            let confirmed = scope
                .find_projected(&self.sandboxes, replay, doc! {"_id": 1})
                .await
                .map_err(ApplyError::Driver)?
                .is_some();
            return Ok((
                image_terminal_replay(ImageTerminalReplay::NoStagedRow, confirmed),
                None,
            ));
        };
        let field = match phase {
            OpExecPhase::Executing => TARGET_DISPATCH,
            OpExecPhase::FencingRollback => ANCHOR_DISPATCH,
        };
        require_dispatch(&row, field, Some(publication.dispatch))?;
        let sandbox = read_sandbox(&row).map_err(ApplyError::Domain)?;
        let rows = self
            .try_retained_agents_in_scope(&mut scope, doc! {"sandbox_id": id, "status": "paused"})
            .await?
            .ok_or_else(conflict)?;
        let agents = rows
            .iter()
            .map(read_agent)
            .collect::<Result<Vec<_>, _>>()
            .map_err(ApplyError::Domain)?;
        if agents.iter().any(|agent| {
            !paused_agent_lineage_matches(
                &PausedAgentLineage {
                    sandbox_id: agent.sandbox_id.as_str(),
                    owner: agent.owner.as_str(),
                    status: agent.status.as_str(),
                },
                sandbox.id.as_str(),
                sandbox.owner.as_str(),
            )
        }) {
            return Err(conflict());
        }
        let mut changes = verify(ImageUpdateReopenSnapshot {
            sandbox: sandbox.clone(),
            agents: agents.clone(),
        })
        .map_err(ApplyError::Domain)?;
        if !image_publication_roster(
            agents.len(),
            changes.agents.len(),
            directories_match(&changes.tombstones, &publication.dispatch.tombstones),
        ) {
            return Err(conflict());
        }
        let attachments = attachment_fields(ctx, &rows, &agents, &changes)?;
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
        let resumed_pause = sandbox
            .retained_home_recovery()
            .and_then(|source| source.resume_pause.clone());
        let pause_replay = resumed_pause
            .as_ref()
            .map(|pause| recovery_pause_replay(ctx, &publication, Some(pause)))
            .transpose()?;
        let (mut write, anchor_deadline) = self.prepare_image_update_terminal(
            ctx,
            &row,
            &sandbox,
            ImageUpdateTerminal {
                next: &mut changes.next,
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
                RetainedAgentPublication::UpdateRollback(attachment, &ctx.lease.op_id)
            } else {
                RetainedAgentPublication::UpdateTarget(attachment, &ctx.lease.op_id)
            }
        };
        let mut legacy = Vec::new();
        let roster = agents.iter().take(rows.len()).map(|agent| agent.id.as_str()).collect::<Vec<_>>();
        for change in &changes.agents {
            let index = cma_operation_runner::fenced_timeout::revive_rules::revive_roster_index(
                &roster, change.agent.id.as_str(),
            ).ok_or_else(conflict)?;
            let (row, agent) = (&rows[index], &agents[index]);
            let attachment = attachments.get(&agent.id);
            let plan =
                |format| image_child_write(change.agent.status, attachment.is_some(), format);
            if !matches!(plan(None), ImageChildWrite::ReadFormat) {
                return Err(conflict());
            }
            let scoped = read_format(row).map_err(ApplyError::Domain)?.is_some();
            match plan(Some(scoped)) {
                ImageChildWrite::Retained => {
                    self.publish_retained_agent_in_scope(
                        &mut scope,
                        &ctx.lease,
                        agent,
                        change,
                        &changes.next.updated_at,
                        kind(attachment),
                    )
                    .await?;
                }
                ImageChildWrite::Legacy => legacy.push((row, agent, change, attachment)),
                ImageChildWrite::Refuse | ImageChildWrite::ReadFormat => return Err(conflict()),
            }
        }
        scope
            .record_image_update_reopen_companions(
                self,
                ImageUpdateReopenCompanions {
                    ctx,
                    before: &sandbox,
                    after: &changes.next,
                    authority: publication.credential,
                    custody: publication.custody,
                    rollback,
                    legacy,
                    tombstones: &changes.tombstones,
                },
            )
            .await?;
        if let Some(pause) = resumed_pause {
            let key = super::pause_handoff::recovery_pause_key(ctx);
            self.stage_retained_pause_with_agents_at(
                scope,
                &changes.next,
                crate::store::sandbox_controls::atomic_pause_revive::RetainedPause {
                    operation_id: key.as_str(),
                    owner_member: &ctx.lease.owner_member,
                    owner_epoch: ctx.owner_epoch,
                    at: &changes.next.updated_at,
                    cause: crate::store::sandbox_controls::atomic_pause_revive::RetainedPauseCause::Manual,
                    notice: pause.notice,
                },
                Some(admitted_at_ms),
            ).await?;
            write.replace_replay(pause_replay.ok_or_else(conflict)?);
        }
        Ok((published, Some(write)))
    }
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
