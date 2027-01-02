use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::agents::read_agent;
use crate::store::mongo_read_telemetry::Read;
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use cma_core_store::retained_provider_readback::settlement_rules::{settled_commit, SettledCommit};
use cma_operation_runner::fenced_timeout::pause_store_rules::{
    pause_applied_write, pause_cancel_write_context, pause_child_cancel, pause_child_partition,
    pause_child_restore, pause_forward_write, pause_release_wake, pause_terminal_replay,
    pause_transaction, PauseChildRestoreError, PauseTransaction,
};
use layer2_core::sandbox::lifecycle::{OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind};
use mongodb::bson::{self, doc};

use super::{
    command_apply_error, conflict, corrupt, db_unavailable, domain_error, guarded_error,
    retained_publication_filter, RetainedAgentPublication,
};

impl MongoSandboxStore {
    // formal: blocked — Execute the checked rollback qualification, terminal replay, exact child restoration and applied-only transaction plan. | MongoDB session and majority readback | Session stages consume the exact guarded row, child partition, terminal receipt and persisted cause. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::cancel_pause_reuses_live_runtime_after_restart_on_two_mib_workers
    pub(crate) async fn publish_retained_pause_cancellation(
        &self,
        ctx: &OperationContext,
        proof: crate::sandbox::worker::fenced_timeout::QuiescenceProof,
        cause: crate::sandbox::worker::fenced_timeout::RollbackCause,
        at: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::store::agent_commands::binding::PauseAdmission;
        use crate::store::agent_log_segments::{read_format, transaction_scope::TransactionScope};
        use crate::store::sandbox_mongo::commit_transaction;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use layer2_core::sandbox::AgentStatus;

        if !pause_cancel_write_context(ctx, &proof) {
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
                return Ok(pause_terminal_replay(recorded));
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
            let mut selected = Vec::new();
            let mut formats = Vec::new();
            let mut parked = Vec::new();
            let mut events = vec![SandboxEventKind::StatusChanged {
                from: current.status,
                to: next.status,
            }];
            for row in &children {
                let agent = read_agent(row).map_err(ApplyError::Domain)?;
                let change = cancel_paused_agent(&agent, current.id.as_str(), current.owner.as_str(), ctx.runtime_generation, at)?;
                events.push(SandboxEventKind::AgentStatusChanged {
                    agent_id: agent.id.clone(),
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                });
                parked.push(agent.id.to_string());
                formats.push(read_format(row).map_err(ApplyError::Domain)?.is_some());
                selected.push(Some((row, agent, change)));
            }
            let partition = pause_child_partition(&formats);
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
            if let Err(disposition) = pause_applied_write(applied) {
                return Ok(disposition);
            }
            for index in partition.segmented {
                let (_, agent, change) = selected[index].take().expect("the child partition contains each row once");
                self.publish_retained_agent_in_scope(
                    &mut scope, &ctx.lease, &agent, &change, at,
                    RetainedAgentPublication::PauseCancellation,
                ).await?;
            }
            let session = scope.release();
            for index in partition.legacy {
                let (row, agent, change) = selected[index].take().expect("the child partition contains each row once");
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
        let (write, released_commands) = match pause_transaction(staged, terminal) {
            PauseTransaction::Commit(result) => result,
            PauseTransaction::Abort(outcome) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        let result = match settled_commit(commit_transaction(&mut session).await) {
            SettledCommit::Applied => Confirmed::Applied(()),
            SettledCommit::ReadBack(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await?
            }
            SettledCommit::Unavailable(error) => return Err(db_unavailable(error)),
        };
        if let Some(wake) =
            pause_release_wake(released_commands, self.agent_command_admitted.as_ref())
        {
            wake.notify_one();
        }
        self.agent_parent_ready.notify_waiters();
        Ok(result)
    }

    /// Finish a suspended Op 6 after the provider has conclusively observed
    /// compute absence. Keep the receipt and retained-home state on the same
    /// parent write as the lifecycle event and metering.
    // formal: blocked — Execute guarded forward Pause publication and retain physical stopped evidence after Applied. | MongoDB session and majority readback | The same session reads the terminal Sandbox and pins retained Pause evidence before its event or notice. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::displacement_tests::replaced_runtime_settles_its_pinned_workspace_once
    pub(crate) async fn publish_retained_pause(
        &self,
        ctx: &OperationContext,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;
        use cma_core_store::sandbox_transactions::pause_publication::{
            can_publish_pause, PauseAgentObservation,
        };

        if !pause_forward_write(ctx) {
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
                let recorded = self.sandboxes.find_one(replay).projection(doc! {"_id": 1})
                    .session(&mut session).await.map_err(ApplyError::Driver)?.is_some();
                return Ok(pause_terminal_replay(recorded));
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
            if let Err(disposition) = pause_applied_write(applied) {
                return Ok(disposition);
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
        let write = match pause_transaction(staged, terminal) {
            PauseTransaction::Commit(write) => write,
            PauseTransaction::Abort(outcome) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        match settled_commit(commit_transaction(&mut session).await) {
            SettledCommit::Applied => Ok(Confirmed::Applied(())),
            SettledCommit::ReadBack(error) => {
                phases
                    .confirm_terminal_commit(&session, &write, error)
                    .await
            }
            SettledCommit::Unavailable(error) => Err(db_unavailable(error)),
        }
    }
}

// formal: blocked — Apply the checked child lineage, original conversation and ordered restore frame, then validate the conversation. | Aggregate validation | The exact retained child transition fields precede validation of the resulting conversation. | sandbox::worker_tests::lifecycle_queue_tests::pause_worker_stack_tests::cancel_pause_reuses_live_runtime_after_restart_on_two_mib_workers
fn cancel_paused_agent(
    current: &Agent,
    parent: &str,
    owner: &str,
    generation: u64,
    at: &str,
) -> Result<layer2_core::sandbox::store::SandboxLifecycleAgentMutation, ApplyError> {
    use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
    use layer2_core::sandbox::AgentLogKind;

    if !pause_child_cancel(
        parent,
        owner,
        current.sandbox_id.as_str(),
        current.owner.as_str(),
        current.status,
        current.conversation.runtime_generation,
        generation,
        current.conversation.active_turn.is_some(),
        current.conversation.turn_timeout.is_some(),
    ) {
        return Err(conflict());
    }
    let plan = pause_child_restore(
        current.conversation.conversation_id.is_some(),
        current.conversation.runtime_generation.is_some(),
        current.ready_at.is_some(),
        current.revision,
        current.conversation.last_seq,
    )
    .map_err(|refusal| match refusal {
        PauseChildRestoreError::Conversation => corrupt("invalid agent.conversation_id".into()),
        PauseChildRestoreError::Revision => corrupt("invalid agent.revision".into()),
        PauseChildRestoreError::Sequence => ApplyError::Domain(SandboxStoreError::SequenceConflict),
    })?;
    let mut agent = current.clone();
    agent.status = plan.to;
    agent.updated_at = at.to_owned();
    if plan.set_ready_at {
        agent.ready_at = Some(at.to_owned());
    }
    agent.revision = plan.revision;
    agent.conversation.last_seq = plan.sequence;
    agent
        .validate_conversation()
        .map_err(|error| corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: plan.expected_revision,
        agent,
        logs: vec![AgentLogKind::StatusChanged {
            from: plan.from,
            to: plan.to,
        }],
    })
}
