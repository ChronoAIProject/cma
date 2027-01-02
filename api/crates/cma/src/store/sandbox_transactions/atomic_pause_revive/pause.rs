use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind};
use mongodb::bson::{self, doc};

use super::{
    command_apply_error, conflict, corrupt, db_unavailable, domain_error, guarded_error,
    retained_publication_filter, RetainedAgentPublication,
};

impl MongoSandboxStore {
    pub(crate) async fn publish_retained_pause_cancellation(
        &self,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::agent_commands::binding::PauseAdmission;
        use crate::store::agent_log_segments::{read_format, transaction_scope::TransactionScope};
        use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer2_core::sandbox::AgentStatus;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || !proof.matches(ctx)
        {
            return Ok(Confirmed::Superseded);
        }
        let id = ctx.resource_id();
        let encode = |err: bson::error::Error| SandboxStoreError::Corrupt(err.to_string());
        let encoded_proof = bson::serialize_to_bson(proof.observation()).map_err(encode)?;
        let encoded_cause = bson::serialize_to_bson(&cause).map_err(encode)?;
        let phase = OpExecPhase::FencingRollback;
        let mut in_flight =
            sandbox_phase_filter(SandboxStatus::Pausing.as_str(), ctx, phase, true)?;
        in_flight.insert("op_rollback_cause", encoded_cause.clone());
        let mut replay = sandbox_phase_filter(SandboxStatus::Active.as_str(), ctx, phase, false)?;
        replay.insert("op_rollback_cause", encoded_cause);
        replay.insert("op_rollback_proof", encoded_proof);

        let phases = self.sandbox_phases(SandboxStatus::Pausing.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            match scope.check_lifecycle_fence(&self.sandboxes, id, ctx.lease.op_fence)
                .await.map_err(guarded_error)? {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let Some(row) = scope.find_one(&self.sandboxes, in_flight)
                .await.map_err(ApplyError::Driver)? else {
                let recorded = scope.find_projected(&self.sandboxes, replay, doc! {"_id": 1})
                    .await.map_err(ApplyError::Driver)?.is_some();
                return Ok(if recorded { Confirmed::Replayed(()) } else { Confirmed::Superseded });
            };
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let next = prepare(&current).map_err(ApplyError::Domain)?;
            let children = self.retained_agents_in_scope(
                &mut scope,
                doc! {
                    "sandbox_id": id,
                    "status": "paused",
                    "op_lease.op_kind": "pause_sandbox",
                    "op_lease.op_id": &ctx.lease.op_id,
                },
            ).await?;
            let mut legacy = Vec::new();
            let mut segmented = Vec::new();
            let mut parked = Vec::new();
            let mut events = vec![SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            }];
            for row in &children {
                let agent = read_agent(row).map_err(ApplyError::Domain)?;
                if agent.sandbox_id != current.id || agent.owner != current.owner {
                    return Err(conflict());
                }
                let change = cancel_paused_agent(&agent, ctx.runtime_generation, at)?;
                events.push(SandboxEventKind::AgentStatusChanged {
                    agent_id: agent.id.clone(),
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                });
                parked.push(agent.id.to_string());
                if read_format(row).map_err(ApplyError::Domain)?.is_some() {
                    segmented.push((agent, change));
                } else {
                    legacy.push((row, agent, change));
                }
            }
            let mutation = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            let write = phases.prepare_phase_r(
                ctx,
                proof,
                cause,
                doc! {"$set": mutation, "$unset": {"op_retry_at_ms": ""}},
                doc! {
                    "parked_agents": parked,
                    "events": bson::serialize_to_bson(&events).map_err(encode)
                        .map_err(ApplyError::Domain)?,
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let applied = scope.publish_sandbox_terminal(&phases, &write).await?;
            if applied != Confirmed::Applied(()) {
                return Ok(applied);
            }
            for (agent, change) in segmented {
                self.publish_retained_agent_in_scope(
                    &mut scope, &ctx.lease, &agent, &change, at,
                    RetainedAgentPublication::PauseCancellation,
                ).await?;
            }
            let session = scope.release();
            for (row, agent, change) in legacy {
                self.publish_legacy_retained_agent(
                    session, row, &agent, &change, at, RetainedAgentPublication::PauseCancellation,
                ).await?;
            }
            let released_commands = self.release_cancelled_pause(
                session,
                PauseAdmission { sandbox_id: &next.id, lease: &ctx.lease },
            ).await.map_err(command_apply_error)?;
            crate::store::sandbox_usage::save::record_saved(
                self, session, &next, current.revision,
            ).await?;
            for event in events {
                crate::store::sandbox_events::append_in_transaction(
                    self, session, &next.id, at.to_owned(), event,
                ).await?;
            }
            terminal = Some((write, released_commands));
            Ok(Confirmed::Applied(()))
        }.await;
        let (write, released_commands) = match (staged, terminal) {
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
        if let Some(wake) = self
            .agent_command_admitted
            .as_ref()
            .filter(|_| released_commands > 0)
        {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        Ok(result)
    }

    /// Finish a suspended Op 6 after the provider has conclusively observed
    /// compute absence. Keep the receipt and retained-home state on the same
    /// parent write as the lifecycle event and metering.
    // formal: blocked — Retain the committed Pause evidence with its pinned Workspace attempts in the terminal transaction. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
    pub(crate) async fn publish_retained_pause(
        &self,
        ctx: &OperationContext,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use cma_core_store::sandbox_transactions::pause_publication::{
            can_publish_pause, PauseAgentObservation,
        };

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::PauseSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Ok(Confirmed::Superseded);
        }
        let replay = retained_publication_filter(
            ctx,
            SandboxStatus::Paused,
            doc! { "op_pause_receipt_sha256": proof_sha256 },
        )?;
        let phases = self.sandbox_phases(SandboxStatus::Pausing.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            match check_fence(&self.sandboxes, &mut session, ctx.resource_id(), ctx.lease.op_fence)
                .await.map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let predicate = sandbox_phase_filter(
                SandboxStatus::Pausing.as_str(), ctx, OpExecPhase::Executing, true,
            ).map_err(ApplyError::Domain)?;
            let Some(row) = self.sandboxes.find_one(predicate).session(&mut session)
                .await.map_err(ApplyError::Driver)? else {
                return if self.sandboxes.find_one(replay).projection(doc! {"_id": 1})
                    .session(&mut session).await.map_err(ApplyError::Driver)?.is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let current = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let agents = self
                .core()
                .load_sandbox_agents(&current.id, &mut session, Read::find, read_agent)
                .await?;
            let cohort = agents.iter().map(|agent| PauseAgentObservation {
                sandbox: agent.sandbox_id.as_str(),
                owner: agent.owner.as_str(),
                status: agent.status,
                has_active_turn: agent.conversation.active_turn.is_some(),
                has_turn_timeout: agent.conversation.turn_timeout.is_some(),
            }).collect::<Vec<_>>();
            if !can_publish_pause(current.id.as_str(), current.owner.as_str(), &cohort) {
                return Err(conflict());
            }
            let next = prepare(&current).map_err(ApplyError::Domain)?;
            let event = SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            };
            let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            fields.insert("op_pause_receipt_sha256", proof_sha256);
            let write = phases.prepare_phase_c(
                ctx,
                doc! {"$set": fields},
                doc! {
                    "previous_revision": signed(current.revision, "Sandbox revision").map_err(corrupt)?,
                    "event": bson::serialize_to_bson(&event).map_err(|error| corrupt(error.to_string()))?,
                },
            ).map_err(ApplyError::Domain)?;
            let applied = phases.publish_terminal_in_session(&write, &mut session).await?;
            if !matches!(applied, Confirmed::Applied(())) {
                return Ok(applied);
            }
            let stopped = self.sandboxes.find_one(doc! {"_id": ctx.resource_id()})
                .session(&mut session).await.map_err(ApplyError::Driver)?.ok_or_else(conflict)?;
            let published = read_sandbox(&stopped).map_err(ApplyError::Domain)?;
            if let Some(proof) = crate::store::agent_receiver_pause::RevivePauseProof::capture(&stopped, &published) {
                crate::store::work_publication::workspace::displacement::retain_pause(
                    self, &mut session, &published, proof,
                ).await?;
            }
            crate::store::sandbox_events::append_after_revision_in_transaction(
                self, &mut session, &next.id, next.updated_at.clone(), event, current.revision,
            ).await?;
            if let Some(sink) = &self.notice_publication {
                sink.stage(
                    &mut session,
                    cma_core_store::notice_publication::NoticePublication::SandboxPause {
                        before: &current,
                        after: &next,
                        operation: &ctx.lease.op_id,
                        retained_origin: row.get_str("op_pause_cause").ok(),
                    },
                )
                .await
                .map_err(ApplyError::Driver)?;
            }
            terminal = Some(write);
            Ok(Confirmed::Applied(()))
        }.await;
        let write = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(write)) => write,
            (outcome, _) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(Confirmed::Applied(())),
            CommitOutcome::Unknown(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(db_unavailable(error))
            }
        }
    }
}

fn cancel_paused_agent(
    current: &Agent,
    generation: u64,
    at: &str,
) -> Result<layer2_core::sandbox::store::SandboxLifecycleAgentMutation, ApplyError> {
    use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
    use layer2_core::sandbox::{AgentLogKind, AgentStatus};

    if current.status != AgentStatus::Paused
        || current.conversation.runtime_generation != Some(generation)
        || current.conversation.active_turn.is_some()
        || current.conversation.turn_timeout.is_some()
    {
        return Err(conflict());
    }
    let mut agent = current.clone();
    agent
        .transition(AgentStatus::Ready, at.to_owned(), None)
        .map_err(|error| corrupt(error.to_string()))?;
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: current.revision,
        agent,
        logs: vec![AgentLogKind::StatusChanged {
            from: AgentStatus::Paused,
            to: AgentStatus::Ready,
        }],
    })
}
