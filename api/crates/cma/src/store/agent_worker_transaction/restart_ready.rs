use super::*;
use crate::store::agent_control_attempt::{Body, BodyError, Completion, Stage};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_control_lineage::{
        fence_claimed_restart_lineage, fence_restart_lineage, load_control_snapshot,
        matches_retained_runtime, LineageError,
    },
    agent_control_transaction::{
        restart::{
            plan::{
                PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
                PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
            },
            qualified_claimed_restart_source, ACTIVE_RESTART_FIELD,
        },
        restart_dispatch::{read_work, DISPATCH_FIELD},
        restart_live_lease_expression,
        restart_publication::{self, RecordedRestart},
        ApplyError as RestartWriteError,
    },
    agent_log_integrity::AppendCapacity,
    agent_log_segments::{
        publication::{self, PublicationIdentity},
        writer_commit::{AggregateUpdate, PublicationInput},
    },
};
use cma_core_store::{
    restart_ready_custody::{restart_ready_parent_guards, RestartParentRevisions, RestartParents},
    restart_ready_finish::restart_parents_hold,
};
use layer2_core::sandbox::{
    store::{AgentControlStoreError, AgentControlTarget, AgentWorkPublicationLineage},
    AgentLogEntry, AgentLogKind, SandboxStatus, WorkspaceStatus, WorktreeStatus,
};

pub(in crate::store) const CONNECTION_FIELD: &str = "control_restart_connection_v1";

pub(super) fn fence_live_lease(filter: &mut Document, current: &Agent) {
    if current.status == AgentStatus::Restarting {
        filter.insert("$expr", restart_live_lease_expression());
    }
}

// formal: blocked — Finish a Restart only under its parents and on its runtime. | cross-crate call | Core Store proves restart_ready_parent_guards and restart_parents_hold. The snapshot read and the two writes stay here in their order. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::publication_tests::owner_restart_ready_reconciles_ambiguous_commit_and_keeps_history
pub(super) async fn finish(
    store: &MongoSandboxStore,
    (row, current, next): (&Document, &Agent, &Agent),
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if current.status != AgentStatus::Restarting || next.status != AgentStatus::Ready {
        return Ok(());
    }

    let parents = parents.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let restart = read_work(row, current).map_err(ApplyError::Domain)?;
    let source = restart
        .acceptance
        .source
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let open = restart
        .dispatched_open
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    // The ordinary writer has already staged the Agent CAS in this transaction.
    let snapshot = load_control_snapshot(store, &AgentControlTarget::from(next), session, false)
        .await
        .map_err(lineage_error)?;
    if snapshot.agent != *next || parents.lineage != AgentWorkPublicationLineage::Authorized {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let guards = restart_ready_parent_guards(
        RestartParents {
            sandbox_status: snapshot.sandbox.status.as_str(),
            workspace_status: snapshot.workspace.status.as_str(),
            worktree_status: snapshot.worktree.status.name(),
            sandbox_revision: snapshot.sandbox.revision,
            workspace_revision: snapshot.workspace.revision,
            worktree_revision: snapshot.worktree.revision,
            has_operation: snapshot.sandbox.operation_lease().is_some(),
            has_checkpoint: snapshot.sandbox.lifecycle.checkpoint_capture.is_some(),
            credential_delivered: snapshot.sandbox.credential.delivered,
        },
        RestartParentRevisions {
            sandbox: parents.sandbox_revision,
            workspace: parents.workspace_revision,
            worktree: parents.worktree_revision,
        },
        source.worktree_revision,
    );
    if !restart_parents_hold(&guards, || {
        matches_retained_runtime(&snapshot.sandbox, source.runtime())
    }) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    fence_restart_lineage(
        store,
        &snapshot,
        &format!("{}:ready", restart.acceptance.operation_id),
        session,
    )
    .await
    .map_err(lineage_error)?;
    let settled = store
        .agents
        .update_one(
            doc! {
                "_id": next.id.as_str(),
                "revision": signed(next.revision, "restart publication revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                "control_restart_active_v1.operation_id": &restart.acceptance.operation_id,
                "control_restart_dispatch_v1.operation_id": &open.operation_id,
                "control_restart_dispatch_v1.request_sha256": &open.request_sha256,
            },
            doc! {
                "$set": {(CONNECTION_FIELD): record_bson(&open)
                    .map_err(SandboxStoreError::Corrupt).map_err(ApplyError::Domain)?},
                "$unset": {(ACTIVE_RESTART_FIELD): "", (DISPATCH_FIELD): ""},
            },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if settled.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}

fn lineage_error(error: LineageError) -> ApplyError {
    match error {
        LineageError::Driver(error) => ApplyError::Driver(error),
        LineageError::ReceiptCorrupt(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
        LineageError::Domain(_) => ApplyError::Domain(SandboxStoreError::Conflict),
    }
}

fn restart_history_error(error: AgentControlStoreError) -> SandboxStoreError {
    match error {
        AgentControlStoreError::NotFound => SandboxStoreError::NotFound,
        AgentControlStoreError::Corrupt(detail) => SandboxStoreError::Corrupt(detail),
        AgentControlStoreError::Unavailable(detail) => SandboxStoreError::Unavailable(detail),
        _ => SandboxStoreError::Conflict,
    }
}

impl MongoSandboxStore {
    pub(crate) async fn publish_scoped_restart_ready(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        dispatch: &PinnedRestartDispatch,
        acknowledgement: &crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
        at: &str,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
        use cma_am_mongo_primitives::guarded::{
            lifecycle_admission_filter, transition_with_fence_where, FenceCheck, TransitionOutcome,
        };
        use cma_core_store::operation_rules::restart_ready_rules::{
            ready_capture_source, ready_hierarchy, ready_plan, ready_readback, ready_receipt,
            ready_snapshot, ready_step, running_step, ReadyAuthority, ReadyDispatch, ReadyFacts,
            ReadyFence, ReadyHierarchy,
            ReadyLease, ReadyPlan, ReadyReadback, ReadyReceipt, ReadySnapshot, ReadyStep,
            ReadyWitness, RunningStep,
        };
        use layer2_core::sandbox::{
            lifecycle::{MajorOpKind, OpExecPhase},
            store::AgentRestartAcceptance,
            SandboxEventKind,
        };

        let DurableAgentControlReceipt::Restart {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let attachment = &dispatch.attachment;
        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let stored_error = |error: LineageError| -> BodyError {
            match error {
                LineageError::Driver(error) => error.into(),
                LineageError::Domain(_) => SandboxStoreError::Conflict.into(),
                LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
            }
        };
        let expected_effect = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let receipt_runtime = &provenance.runtime;
        let dispatch_runtime = &dispatch.provenance.runtime;
        if !ready_receipt(
            ReadyAuthority {
                restart: lease.op_kind == MajorOpKind::RestartAgent,
                executing: lease.phase == OpExecPhase::Executing,
                writer: lease.op_fence,
                original: lease.originating_fence(),
                agent: agent.id.as_str(),
                workspace: agent.workspace_id.as_str(),
                operation: &lease.op_id,
                effect: expected_effect.as_str(),
            },
            ReadyReceipt {
                writer: response.authority_fence,
                original: provenance.originating_fence,
                workspace: provenance.workspace_id.as_deref(),
                agent: response.receipt.reopened.agent_id.as_str(),
                effect: &response.receipt.rt_op_id,
                runtime: (
                    &receipt_runtime.sandbox_id,
                    receipt_runtime.generation,
                    &receipt_runtime.boot_id,
                    &receipt_runtime.home_identity,
                ),
            },
            ReadyDispatch {
                operation: &dispatch.operation_id,
                writer: dispatch.write_fence,
                original: dispatch.provenance.originating_fence,
                workspace: dispatch.provenance.workspace_id.as_deref(),
                runtime: (
                    &dispatch_runtime.sandbox_id,
                    dispatch_runtime.generation,
                    &dispatch_runtime.boot_id,
                    &dispatch_runtime.home_identity,
                ),
                effect: &dispatch.payload.rt_op_id,
                attachment_effect: &attachment.operation_id,
                attachment_sealed: attachment.has_valid_sha256(),
            },
        ) {
            return Err(SandboxStoreError::Conflict);
        }

        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartReady,
                (self, agent, lease, dispatch, at, provenance, response, attachment, stored_error, acknowledgement),
                |inputs, mut scope| {
                    let &(store, agent, lease, dispatch, at, provenance, response, attachment, stored_error, acknowledgement) = inputs;
                    Box::pin(async move {
                        let current_fence = scope.check_lifecycle_fence(
                            &store.agents, agent.id.as_str(), lease.op_fence,
                        ).await?;
                        let fence = match current_fence {
                            FenceCheck::Current => ReadyFence::Current,
                            FenceCheck::StaleFence => ReadyFence::Stale,
                            FenceCheck::Superseded => ReadyFence::Superseded,
                        };
                        let mut facts = ReadyFacts::<AgentRestartAcceptance, (), RecordedRestart> {
                            fence: Some(fence), running: None, prepared: None, matched: None,
                            history: None, effect_fenced: false, lineage_fenced: false,
                            settled: None, event_written: false,
                        };
                        let snapshot = match ready_step(&facts) {
                            ReadyStep::ReadRunning => scope
                                .control_snapshot(store, &AgentControlTarget::from(agent))
                                .await
                                .map_err(stored_error)?,
                            ReadyStep::Stale => return Ok(Body::Unchanged(TransitionOutcome::StaleFence)),
                            _ => return Ok(Body::Unchanged(TransitionOutcome::Superseded)),
                        };
                        let raw = snapshot
                            .row
                            .get(ACTIVE_RESTART_FIELD)
                            .ok_or(SandboxStoreError::Conflict)?
                            .clone();
                        let pinned = record_bson(dispatch).map_err(SandboxStoreError::Corrupt)?;
                        let accepted: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(raw.clone())
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        let Some(source) =
                            qualified_claimed_restart_source(&snapshot.row, &snapshot.agent, lease, &accepted)
                        else {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        };
                        let reopened_conversation: &str = response.receipt.reopened.conversation_id.0.as_ref();
                        let runtime = source.runtime();
                        let hierarchy = ready_hierarchy(ReadyHierarchy {
                            renewed_agent: crate::store::agent_control_transaction::same_agent_with_renewed_lease(
                                &snapshot.agent, agent, lease,
                            ),
                            stop_requested: snapshot.agent.requested_stop_reason.is_some(),
                            active_turn: snapshot.agent.conversation.active_turn.is_some(),
                            worktree: snapshot.worktree.revision,
                            source_worktree: source.worktree_revision,
                            sandbox_active: snapshot.sandbox.status == SandboxStatus::Active,
                            retained_runtime: matches_retained_runtime(&snapshot.sandbox, runtime),
                            workspace_ready: snapshot.workspace.status == WorkspaceStatus::Ready,
                            worktree_ready: snapshot.worktree.status == WorktreeStatus::Ready,
                            provenance: (
                                &provenance.runtime.sandbox_id, provenance.runtime.generation,
                                &provenance.runtime.boot_id, &provenance.runtime.home_identity,
                            ),
                            runtime: (runtime.sandbox_id.as_str(), runtime.generation, &runtime.boot_id, &runtime.home_identity),
                            reopened: reopened_conversation,
                            source_conversation: &source.conversation_id,
                            current_conversation: snapshot.agent.conversation.conversation_id.as_deref(),
                            resume: attachment.resume_conversation.as_deref(),
                            pinned: snapshot.row.get(PINNED_RESTART_DISPATCH) == Some(&pinned),
                        });
                        if !matches!(running_step(true, hierarchy, hierarchy, None), RunningStep::ReadLease) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        let persisted: layer2_core::sandbox::lifecycle::ActiveOpLease =
                            mongodb::bson::deserialize_from_bson(
                                snapshot
                                    .row
                                    .get("op_lease")
                                    .cloned()
                                    .ok_or(SandboxStoreError::Conflict)?,
                            )
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        let held = ReadyLease {
                            renewed: persisted.renews(lease),
                            held: snapshot.agent.operation_fence(),
                            fence: lease.op_fence,
                            updated: layer2_core::seconds_from_rfc3339(&snapshot.agent.updated_at),
                            published: layer2_core::seconds_from_rfc3339(at),
                        };
                        let Some(capture_agent) = ready_capture_source(
                            running_step(true, hierarchy, hierarchy, Some(held)),
                            &snapshot.agent,
                        ) else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        facts.running = Some(Some(&accepted));
                        let ReadyStep::Prepare(accepted) = ready_step(&facts) else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        let mut ready = snapshot.agent.clone();
                        let transitioned = ready.transition(AgentStatus::Ready, at.into(), None).is_ok();
                        let (opened, last, incarnation, writer, clear_debt) =
                            match ready_plan(transitioned, agent.conversation.last_seq, accepted.next_incarnation, lease.op_fence) {
                                ReadyPlan::Conflict => return Err(SandboxStoreError::Conflict.into()),
                                ReadyPlan::SequenceConflict => return Err(SandboxStoreError::SequenceConflict.into()),
                                ReadyPlan::Publish { opened, ready, incarnation, fence, clear_debt } =>
                                    (opened, ready, incarnation, fence, clear_debt),
                            };
                        ready.ready_at = Some(at.into());
                        ready.hydrate_operation_fence(writer);
                        if clear_debt {
                            ready.work.cleanup_debt.clear();
                        }
                        ready.work.settle(at.into());
                        ready.conversation.runtime_generation = Some(incarnation);
                        ready.conversation.last_seq = last;
                        let logs = [
                            AgentLogEntry {
                                agent_id: agent.id.clone(),
                                seq: opened,
                                appended_at: at.into(),
                                kind: AgentLogKind::ConversationOpened {
                                    conversation_id: reopened_conversation.to_owned(),
                                    runtime_generation: accepted.next_incarnation,
                                },
                            },
                            AgentLogEntry {
                                agent_id: agent.id.clone(),
                                seq: ready.conversation.last_seq,
                                appended_at: at.into(),
                                kind: AgentLogKind::StatusChanged {
                                    from: AgentStatus::Restarting,
                                    to: AgentStatus::Ready,
                                },
                            },
                        ];
                        let fence = signed(lease.op_fence, "Restart fence").map_err(SandboxStoreError::Corrupt)?;
                        let revision =
                            signed(ready.revision, "published revision").map_err(SandboxStoreError::Corrupt)?;
                        let mut fields = crate::store::agents::agent_replacement_fields(&ready)?;
                        crate::store::agent_conversation_store::carry_checkpoint_fields(
                            &snapshot.row,
                            agent,
                            &ready,
                            &mut fields,
                        )?;
                        fields.insert(
                            CONNECTION_FIELD,
                            record_bson(attachment).map_err(SandboxStoreError::Corrupt)?,
                        );
                        let binding = snapshot
                            .sandbox
                            .runtime
                            .as_ref()
                            .ok_or(SandboxStoreError::Conflict)?;
                        let runtime_attachment = doc! {
                            "version": 1_i64,
                            "runtime_id": &binding.runtime_id,
                            "provision_generation": signed(provenance.runtime.generation, "provision generation")
                                .map_err(SandboxStoreError::Corrupt)?,
                            "boot_id": &provenance.runtime.boot_id,
                            "rt_op_id": &response.receipt.rt_op_id,
                            "authority_fence": fence,
                            "conversation_id": reopened_conversation,
                            "conversation_generation": signed(accepted.next_incarnation, "conversation generation")
                                .map_err(SandboxStoreError::Corrupt)?,
                            "stream_id": dispatch.stream_id.map(|id| id.to_string()),
                        };
                        fields.insert("runtime_attachment", &runtime_attachment);
                        let receipt = record_bson(acknowledgement).map_err(SandboxStoreError::Corrupt)?;
                        fields.insert("agent_restart_finality", receipt.clone());
                        fields.insert(SETTLED_RESTART_DISPATCH, &pinned);
                        let settled = doc! {"operation_id": &lease.op_id, "op_fence": fence, "observation_generation": revision};
                        fields.insert("agent_settled_operation", &settled);
                        let sequence = signed(agent.conversation.last_seq, "Agent log sequence")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let mut predicate = doc! {
                            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                            "last_seq": sequence,
                            "record.conversation.last_seq": sequence,
                            ACTIVE_RESTART_FIELD: raw,
                            PINNED_RESTART_DISPATCH: &pinned,
                        };
                        let lease_min =
                            crate::store::agent_control_transaction::insert_renewed_lease_filter(
                                &mut predicate,
                                lease,
                            )?;
                        predicate.insert(
                            "$expr",
                            doc! {"$and": [restart_live_lease_expression(), lease_min]},
                        );
                        let filter = lifecycle_admission_filter(
                            agent.id.as_str(),
                            Some(lease.op_fence),
                            AgentStatus::Restarting.as_str(),
                            predicate,
                        )?;
                        let prepared = ();
                        facts.prepared = Some(&prepared);
                        let ReadyStep::MatchRow(_) = ready_step(&facts) else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        facts.matched = Some(scope
                            .find_projected(&store.agents, filter.clone(), doc! {"_id": 1})
                            .await?.is_some());
                        if !matches!(ready_step(&facts), ReadyStep::Record(_)) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        let operation = PublicationIdentity {
                            key: lease
                                .effect_keys(agent.id.as_str())
                                .supervisor_operation_key("publish_restart_ready")
                                .to_string(),
                            fingerprint: publication::request_digest(&pinned)?,
                            appended_at: at.into(),
                        };
                        let (history, tx) = restart_publication::record_numbered(
                            store,
                            scope,
                            &snapshot.row,
                            PublicationInput {
                                operation: &operation,
                                current: capture_agent,
                                next: &ready,
                                logs: &logs,
                                capacity: AppendCapacity::Normal,
                                result_digest: publication::result_digest(&receipt)?,
                            },
                            AggregateUpdate { fields, filter },
                        )
                        .await
                        .map_err(|error| match error {
                            RestartWriteError::Domain(error) => restart_history_error(error).into(),
                            RestartWriteError::Driver(error) => BodyError::from(error),
                        })?;
                        facts.history = Some(history.as_ref());
                        if !matches!(ready_step(&facts), ReadyStep::FenceEffect) {
                            return Err(SandboxStoreError::SequenceConflict.into());
                        }
                        store.fence_agent_effect_transaction(&agent.id, tx).await?;
                        facts.effect_fenced = true;
                        if matches!(ready_step(&facts), ReadyStep::FenceLineage) {
                            fence_claimed_restart_lineage(store, &snapshot, &lease.op_id, tx)
                                .await.map_err(stored_error)?;
                            facts.lineage_fenced = true;
                        }
                        if !matches!(ready_step(&facts), ReadyStep::Settle(_)) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        let removed = transition_with_fence_where(
                            &store.agents,
                            tx,
                            agent.id.as_str(),
                            lease.op_fence,
                            AgentStatus::Ready.as_str(),
                            doc! {
                                "revision": revision,
                                "agent_settled_operation": &settled,
                                PINNED_RESTART_DISPATCH: &pinned,
                            },
                            doc! {"$unset": {
                                ACTIVE_RESTART_FIELD: "", DISPATCH_FIELD: "", PINNED_RESTART_DISPATCH: "",
                                (ACTIVE_RESTART_STREAM): "", (ACTIVE_RESTART_RELAY_PREDECESSOR): "",
                            }},
                        )
                        .await
                        ?;
                        facts.settled = Some(match removed {
                            TransitionOutcome::Applied => ReadyFence::Current,
                            TransitionOutcome::StaleFence => ReadyFence::Stale,
                            TransitionOutcome::Superseded => ReadyFence::Superseded,
                        });
                        if !matches!(ready_step(&facts), ReadyStep::AppendEvent) {
                            return Ok(Body::Unchanged(removed));
                        }
                        append_in_transaction(
                            store,
                            tx,
                            &agent.sandbox_id,
                            at.into(),
                            SandboxEventKind::AgentStatusChanged {
                                agent_id: agent.id.clone(),
                                from: AgentStatus::Restarting,
                                to: AgentStatus::Ready,
                            },
                        )
                        .await
                        .map_err(|error| match error {
                            TransactionEventError::Domain(error) => error.into(),
                            TransactionEventError::Driver(error) => BodyError::from(error),
                        })?;
                        facts.event_written = true;
                        if !matches!(ready_step(&facts), ReadyStep::Published(_, _)) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        let history = history.ok_or(SandboxStoreError::SequenceConflict)?;
                        Ok(Body::Write((settled, receipt, runtime_attachment, pinned, history)))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed(_) => Ok(TransitionOutcome::Applied),
            Completion::Unknown {
                write: (settled, receipt, runtime_attachment, pinned, history),
                error,
                operation_time,
            } => {
                let operation_time = match ready_snapshot(operation_time) {
                    ReadySnapshot::ReadAt(time) => time,
                    ReadySnapshot::Unconfirmed => return Err(fail(error)),
                };
                let mut read = self
                    .client
                    .start_session()
                    .snapshot(true)
                    .snapshot_time(operation_time)
                    .await
                    .map_err(fail)?;
                let operation = mongodb::bson::Bson::Document(settled);
                let attachment = mongodb::bson::Bson::Document(runtime_attachment);
                let mut found = None;
                let mut checked_history = false;
                loop {
                    match ready_readback(
                        ReadyWitness {
                            agent: agent.id.as_str(),
                            operation: &operation,
                            finality: &receipt,
                            attachment: &attachment,
                            dispatch: &pinned,
                        },
                        found,
                        checked_history,
                    ) {
                        ReadyReadback::Read {
                            agent,
                            status,
                            operation,
                            finality,
                            attachment,
                            dispatch,
                        } => {
                            found = Some(
                                self.agents
                                    .find_one(doc! {
                                        "_id": agent, "status": status,
                                        "agent_settled_operation": operation.clone(),
                                        "agent_restart_finality": finality.clone(),
                                        "runtime_attachment": attachment.clone(),
                                        SETTLED_RESTART_DISPATCH: dispatch.clone(),
                                    })
                                    .session(&mut read)
                                    .read_concern(mongodb::options::ReadConcern::snapshot())
                                    .await
                                    .map_err(fail)?
                                    .is_some(),
                            );
                        }
                        ReadyReadback::VerifyHistory => {
                            history
                                .verify(self, &mut read)
                                .await
                                .map_err(restart_history_error)?;
                            checked_history = true;
                        }
                        ReadyReadback::Applied => return Ok(TransitionOutcome::Applied),
                        ReadyReadback::Unconfirmed => {
                            return Err(SandboxStoreError::Unavailable(
                                "Restart Ready publication is unconfirmed".into(),
                            ))
                        }
                    }
                }
            }
        }
    }
}
