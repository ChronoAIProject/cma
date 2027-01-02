use super::*;
use crate::store::agent_control_attempt::{Body, BodyError, Completion, Stage};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use layer2_core::sandbox::AgentLogKind;

fn interrupts_turn(mutation: &AgentWorkMutation) -> bool {
    matches!(
        mutation.agent_logs.first(),
        Some(AgentLogKind::TurnInterrupted { .. })
    )
}

pub(super) fn fence_live_lease(filter: &mut Document, mutation: &AgentWorkMutation) {
    if interrupts_turn(mutation) {
        filter.insert(
            "$expr",
            doc! {
                "$gt": [
                    { "$dateFromString": {
                        "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                    }},
                    "$$NOW",
                ],
            },
        );
    }
}

pub(super) async fn settle(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if !interrupts_turn(mutation) {
        return Ok(());
    }
    if parents.is_none()
        || !super::super::agent_control_receipt::has_owner_stop_receipt(row, current)
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    super::super::budget::settle_owner_stop(store, current, &mutation.appended_at, session)
        .await
        .map_err(|error| match error {
            super::super::agent_conversation_store::ApplyError::Domain(error) => {
                ApplyError::Domain(error)
            }
            super::super::agent_conversation_store::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
        })
}

impl MongoSandboxStore {
    /// The authenticated Stop effect runs before this transaction. Bind its
    /// receipt and terminal history to the current Agent, hierarchy and lease.
    // formal: blocked — Run the guarded owner Stop transaction and confirm its terminal write. | async MongoDB transaction and majority readback | The owner_stop_entry and settlement rules select the Agent, history and companion writes from the observed custody and receipt. | store::sandbox_mongo_integration_tests::agent_worker_tests::publication_tests::owner_stop::owner_stop_settlement_fences_parents_and_retains_partial_output
    pub(crate) async fn settle_scoped_owner_stop(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        acknowledgement: &crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
        parents: &AgentWorkPublicationParents,
        completed_at: String,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::{
            agent_control_lineage::{fence_claimed_control_lineage, matches_retained_runtime},
            agent_control_receipt::{
                matches_stop_effect, settlement_predicate, OwnerStopAcknowledgement,
                OWNER_STOP_ACKNOWLEDGEMENT,
            },
            agent_control_transaction::restart_publication::{self, PublicationError},
            agent_log_integrity::AppendCapacity,
            agent_log_segments::{
                publication::{request_digest, result_digest, PublicationIdentity},
                writer_commit::{AggregateUpdate, PublicationInput},
            },
        };
        use cma_am_mongo_primitives::guarded::{
            lifecycle_admission_filter, transition_with_fence_where, FenceCheck, TransitionOutcome,
        };
        use cma_core_store::operation_rules::control_publication_rules::control_capture_source;
        use cma_core_store::sandbox_transactions::stop_receipt_rules::{
            stop_answered, stop_parents_kept, StopParentRevisions,
        };
        use layer2_core::sandbox::{
            store::{AgentControlTarget, AgentRuntimeLineage, AgentWorkPublicationLineage},
            AgentStatus, AgentStopReason,
        };

        use cma_operation_runner::fenced_timeout::control_helper_rules::owner_stop_entry;
        use cma_operation_runner::fenced_timeout::stop_settlement_rules::{
            stop_history, stop_readback, stop_receipt_plan, stop_settlement_step, StopFence,
            StopHistory, StopPublication, StopReadback, StopReason, StopReceiptPlan,
            StopSettleStep, StopSettlement,
        };
        let reason = agent.requested_stop_reason.as_ref();
        let plan = stop_receipt_plan(
            reason.map(|reason| match reason {
                AgentStopReason::Owner => StopReason::Owner,
                AgentStopReason::BindingRetired => StopReason::BindingRetired,
                _ => StopReason::Other,
            }),
            agent.conversation.conversation_id.as_deref(),
        );
        let retain_owner_acknowledgement = match plan {
            StopReceiptPlan::Refuse => return Err(SandboxStoreError::Conflict),
            StopReceiptPlan::KeepOwnerAcknowledgement => true,
            StopReceiptPlan::RemoveOwnerAcknowledgement => false,
        };
        let reason = reason.ok_or(SandboxStoreError::Conflict)?;
        if !owner_stop_entry(
            lease.op_kind,
            lease.phase,
            agent.status,
            agent.conversation.active_turn,
            parents.lineage == AgentWorkPublicationLineage::Authorized,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let DurableAgentControlReceipt::Stop {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        if !stop_answered(
            || matches_stop_effect(agent, lease, provenance, response),
            || layer2_core::seconds_from_rfc3339(&completed_at),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::OwnerStop,
                (
                    self,
                    agent,
                    lease,
                    acknowledgement,
                    parents,
                    &completed_at,
                    reason,
                    retain_owner_acknowledgement,
                    provenance,
                    response,
                ),
                |&(
                    store,
                    agent,
                    lease,
                    acknowledgement,
                    parents,
                    completed_at,
                    reason,
                    retain_owner_acknowledgement,
                    provenance,
                    _response,
                ),
                 mut scope| {
                    Box::pin(async move {
                        let fence = scope
                            .check_lifecycle_fence(&store.agents, agent.id.as_str(), lease.op_fence)
                            .await?;
                        let mut facts = StopSettlement {
                            fence: match fence {
                                FenceCheck::Current => StopFence::Current,
                                FenceCheck::StaleFence => StopFence::Stale,
                                FenceCheck::Superseded => StopFence::Superseded,
                            },
                            parents: None,
                            guarded_row: None,
                            history: None,
                            effect_fenced: false,
                            lineage_fenced: false,
                            keep_receipt: retain_owner_acknowledgement,
                            removed: None,
                            companions: None,
                        };
                        match stop_settlement_step(&facts) {
                            StopSettleStep::ReadParents => {}
                            StopSettleStep::Stale => {
                                return Ok(Body::Unchanged(TransitionOutcome::StaleFence))
                            }
                            _ => return Ok(Body::Unchanged(TransitionOutcome::Superseded)),
                        }
                        let current = scope
                            .control_snapshot(store, &AgentControlTarget::from(agent))
                            .await
                            .map_err(stop_lineage_error)?;
                        let same_agent =
                            crate::store::agent_control_transaction::same_agent_with_renewed_lease(
                                &current.agent,
                                agent,
                                lease,
                            );
                        facts.parents = Some(stop_parents_kept(
                            same_agent,
                            StopParentRevisions {
                                sandbox: current.sandbox.revision,
                                workspace: current.workspace.revision,
                                worktree: current.worktree.revision,
                            },
                            StopParentRevisions {
                                sandbox: parents.sandbox_revision,
                                workspace: parents.workspace_revision,
                                worktree: parents.worktree_revision,
                            },
                            || {
                                matches_retained_runtime(
                                    &current.sandbox,
                                    &AgentRuntimeLineage {
                                        sandbox_id: agent.sandbox_id.clone(),
                                        generation: provenance.runtime.generation,
                                        boot_id: provenance.runtime.boot_id.clone(),
                                        home_identity: provenance.runtime.home_identity.clone(),
                                    },
                                )
                            },
                        ));
                        if !matches!(stop_settlement_step(&facts), StopSettleStep::MatchRow) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        let mut stopped = current.agent.clone();
                        stopped.status = AgentStatus::Stopped;
                        stopped.stop_reason = stopped.requested_stop_reason.take();
                        stopped.stopped_at = Some(completed_at.clone());
                        stopped.updated_at.clone_from(&completed_at);
                        stopped.work.settle(completed_at.clone());
                        stopped.hydrate_operation_fence(lease.op_fence);
                        match stop_history(stopped.revision, agent.conversation.last_seq) {
                            StopHistory::RevisionConflict => {
                                return Err(SandboxStoreError::Conflict.into())
                            }
                            StopHistory::SequenceConflict => {
                                return Err(SandboxStoreError::SequenceConflict.into())
                            }
                            StopHistory::Stopped { revision, sequence } => {
                                stopped.revision = revision;
                                stopped.conversation.last_seq = sequence;
                            }
                        }
                        let logs = [AgentLogEntry {
                            agent_id: agent.id.clone(),
                            seq: stopped.conversation.last_seq,
                            appended_at: completed_at.clone(),
                            kind: AgentLogKind::Stopped {
                                reason: reason.as_str().into(),
                            },
                        }];
                        let mut fields = agent_replacement_fields(&stopped)?;
                        crate::store::agent_conversation_store::carry_checkpoint_fields(
                            &current.row,
                            agent,
                            &stopped,
                            &mut fields,
                        )?;
                        let revision = signed(stopped.revision, "Agent revision")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let fence = signed(lease.op_fence, "Stop operation fence")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let settled = doc! {
                            "operation_id": &lease.op_id,
                            "op_fence": fence,
                            "observation_generation": revision,
                        };
                        fields.insert("agent_settled_operation", &settled);
                        let finality =
                            record_bson(acknowledgement).map_err(SandboxStoreError::Corrupt)?;
                        fields.insert("agent_stop_finality", &finality);
                        if retain_owner_acknowledgement {
                            fields.extend(
                                OwnerStopAcknowledgement::from_effect(
                                    agent,
                                    lease,
                                    acknowledgement,
                                    completed_at.clone(),
                                )?
                                .settlement_fields()?,
                            );
                        }
                        let sequence = signed(agent.conversation.last_seq, "Agent log sequence")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let mut predicate = settlement_predicate(agent, lease)?;
                        predicate.insert("last_seq", sequence);
                        predicate.insert("record.conversation.last_seq", sequence);
                        let filter = lifecycle_admission_filter(
                            agent.id.as_str(),
                            Some(lease.op_fence),
                            AgentStatus::Stopping.as_str(),
                            predicate,
                        )?;
                        facts.guarded_row = Some(scope
                            .find_projected(&store.agents, filter.clone(), doc! {"_id": 1})
                            .await?);
                        if !matches!(stop_settlement_step(&facts), StopSettleStep::PublishHistory) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        let operation = PublicationIdentity {
                            key: lease
                                .effect_keys(agent.id.as_str())
                                .supervisor_operation_key("publish_owner_stop")
                                .to_string(),
                            fingerprint: request_digest(acknowledgement)?,
                            appended_at: completed_at.clone(),
                        };
                        let history = restart_publication::record_numbered_in_scope(
                            store,
                            &mut scope,
                            &current.row,
                            PublicationInput {
                                operation: &operation,
                                current: control_capture_source(&current.agent, agent),
                                next: &stopped,
                                logs: &logs,
                                capacity: AppendCapacity::StopOrFailure,
                                result_digest: result_digest(&finality)?,
                            },
                            AggregateUpdate { fields, filter },
                        )
                        .await;
                        let tx = scope.release();
                        facts.history = Some(match history {
                            Ok(Some(_)) => StopPublication::Recorded,
                            Ok(None) => StopPublication::MissingHistory,
                            Err(PublicationError::LegacyConflict) => StopPublication::Conflict,
                            Err(error) => {
                                return Err(match error.into_log() {
                                    TransactionLogError::Domain(error) => error.into(),
                                    TransactionLogError::Driver(error) => BodyError::from(error),
                                });
                            }
                        });
                        let observed_fence = |outcome| match outcome {
                            TransitionOutcome::Applied => StopFence::Current,
                            TransitionOutcome::StaleFence => StopFence::Stale,
                            TransitionOutcome::Superseded => StopFence::Superseded,
                        };
                        loop {
                            match stop_settlement_step(&facts) {
                                StopSettleStep::FenceEffect => {
                                    store.fence_agent_effect_transaction(&agent.id, tx).await?;
                                    facts.effect_fenced = true;
                                }
                                StopSettleStep::FenceLineage => {
                                    fence_claimed_control_lineage(store, &current, &lease.op_id, tx)
                                        .await
                                        .map_err(stop_lineage_error)?;
                                    facts.lineage_fenced = true;
                                }
                                StopSettleStep::RemoveReceipt => {
                                    let outcome = transition_with_fence_where(
                                        &store.agents,
                                        tx,
                                        agent.id.as_str(),
                                        lease.op_fence,
                                        AgentStatus::Stopped.as_str(),
                                        doc! {"revision": revision, "agent_settled_operation": &settled},
                                        doc! {"$unset": {(OWNER_STOP_ACKNOWLEDGEMENT): ""}},
                                    )
                                    .await?;
                                    facts.removed = Some(observed_fence(outcome));
                                }
                                StopSettleStep::WriteCompanions => {
                                    let outcome = store
                                        .finish_stop_companions_body(tx, &current, &stopped.updated_at)
                                        .await?;
                                    facts.companions = Some(observed_fence(outcome));
                                }
                                StopSettleStep::Settled => break,
                                StopSettleStep::Stale => return Ok(Body::Unchanged(TransitionOutcome::StaleFence)),
                                StopSettleStep::Superseded => return Ok(Body::Unchanged(TransitionOutcome::Superseded)),
                                StopSettleStep::SequenceConflict => return Err(SandboxStoreError::SequenceConflict.into()),
                                _ => return Err(SandboxStoreError::Conflict.into()),
                            }
                        }
                        Ok(Body::Write((settled, finality, stopped)))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed(_) => Ok(TransitionOutcome::Applied),
            Completion::Unknown {
                write: (settled, finality, stopped),
                operation_time,
                error,
            } => {
                let StopReadback::ReadAt(at) =
                    stop_readback(operation_time, &stopped, None, Agent::eq)
                else {
                    return Err(scoped_unavailable(error));
                };
                let mut session = self
                    .client
                    .start_session()
                    .await
                    .map_err(scoped_unavailable)?;
                session.advance_operation_time(at);
                let row = self
                    .agents
                    .find_one(doc! {
                        "_id": agent.id.as_str(),
                        "owner": agent.owner.as_str(),
                        "sandbox_id": agent.sandbox_id.as_str(),
                        "workspace_id": agent.workspace_id.as_str(),
                        "worktree_id": agent.worktree_id.as_str(),
                        "agent_settled_operation": settled,
                        "agent_stop_finality": finality,
                    })
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .max_time(std::time::Duration::from_millis(
                        layer2_core::agent_ownership::STORE_DEADLINE_MS,
                    ))
                    .session(&mut session)
                    .await
                    .map_err(scoped_unavailable)?;
                let recorded = row
                    .as_ref()
                    .map(crate::store::agents::read_agent)
                    .transpose()?;
                match stop_readback(Some(at), &stopped, Some(recorded.as_ref()), Agent::eq) {
                    StopReadback::Applied => Ok(TransitionOutcome::Applied),
                    _ => Err(SandboxStoreError::Unavailable(
                        "Stop settlement has no exact durable acknowledgement".into(),
                    )),
                }
            }
        }
    }

    /// Stage the Worktree and Sandbox writes after the guarded Agent Stop write.
    /// The caller owns the fenced settlement transaction and its commit.
    pub(in crate::store) async fn finish_stop_companions(
        &self,
        tx: &mut mongodb::ClientSession,
        snapshot: &crate::store::agent_control_lineage::ControlSnapshot,
        at: &str,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        self.finish_stop_companions_body(tx, snapshot, at)
            .await
            .map_err(BodyError::into_store)
    }

    async fn finish_stop_companions_body(
        &self,
        tx: &mut mongodb::ClientSession,
        snapshot: &crate::store::agent_control_lineage::ControlSnapshot,
        at: &str,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, BodyError> {
        use cma_am_mongo_primitives::guarded::{
            preempt_with_fence, PreemptionOutcome, TransitionOutcome,
        };
        use cma_operation_runner::fenced_timeout::stop_settlement_rules::{
            stop_companion, StopCompanion,
        };
        use layer2_core::sandbox::{SandboxEventKind, WorktreeStatus};

        let creating = snapshot.worktree.status == WorktreeStatus::Creating;
        let failed = match stop_companion(creating, None) {
            StopCompanion::FailWorktree => {
                let mut worktree = snapshot.worktree.clone();
                worktree
                    .transition(WorktreeStatus::Failed)
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                let fields = crate::store::worktrees::worktree_replacement_fields(&worktree)?;
                let outcome = preempt_with_fence(
                    &self.worktrees,
                    tx,
                    worktree.id.as_str(),
                    doc! {},
                    doc! {"$set": fields},
                )
                .await?;
                Some(matches!(outcome, PreemptionOutcome::Applied { .. }))
            }
            _ => None,
        };
        if !matches!(stop_companion(creating, failed), StopCompanion::AppendEvent) {
            return Ok(TransitionOutcome::Superseded);
        }
        crate::store::sandbox_events::append_in_transaction(
            self,
            tx,
            &snapshot.agent.sandbox_id,
            at.to_owned(),
            SandboxEventKind::AgentStatusChanged {
                agent_id: snapshot.agent.id.clone(),
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            },
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error.into(),
            crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                BodyError::from(error)
            }
        })?;
        Ok(TransitionOutcome::Applied)
    }
}

fn stop_lineage_error(error: crate::store::agent_control_lineage::LineageError) -> BodyError {
    use crate::store::agent_control_lineage::LineageError;
    match error {
        LineageError::Driver(error) => error.into(),
        LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
        LineageError::Domain(_) => SandboxStoreError::Conflict.into(),
    }
}

fn scoped_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
