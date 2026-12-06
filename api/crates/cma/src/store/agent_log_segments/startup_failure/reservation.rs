use layer2_core::sandbox::store::{AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, TypedFailure};
use layer3_adapter::wire::v4::{OpenAgentCompletePayload, RuntimeIdentity};
use mongodb::bson::deserialize_from_bson;

use super::*;
use crate::store::agent_log_integrity::AppendCapacity;
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    writer_commit::{AggregateUpdate, PublicationInput},
};
use crate::store::agents::agent_replacement_fields;

const STARTUP_HOLD: &str = "startup_runtime_hold";

pub(super) fn binding(
    agent: &Agent,
) -> Option<&layer2_core::sandbox::agent_io::TriggerFirstMessageBinding> {
    agent
        .conversation
        .first_message
        .as_ref()
        .and_then(|first| first.common_binding.as_ref())
}

pub(super) async fn matches_agent_record(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    current: &Agent,
    expected: &Agent,
) -> Result<bool, ApplyError> {
    // Custody is checked under the numbered fence. The first-message binding
    // also lives outside the serialized Agent and has its own permanent row.
    Ok(
        record_bson(current).map_err(invalid)? == record_bson(expected).map_err(invalid)?
            && binding_matches(store, scope, current, expected).await?,
    )
}

async fn binding_matches(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    current: &Agent,
    expected: &Agent,
) -> Result<bool, ApplyError> {
    if binding(current) != binding(expected) {
        return Ok(false);
    }
    let receipt =
        crate::store::trigger_first_messages::require_receipt(store, current, scope.session())
            .await?;
    Ok(receipt.as_ref() == binding(expected))
}

impl Rollback<'_> {
    pub(super) async fn matches_claimed_agent(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        row: &Document,
        current: &Agent,
    ) -> Result<bool, ApplyError> {
        Ok(matches_startup_record(row, current, self.claim)?
            && binding_matches(store, scope, current, &self.claim.agent).await?)
    }

    pub(super) fn purge_plan(&self) -> Result<ReservedPurge, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { boot_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let home = self
            .claim
            .sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .ok_or_else(|| invalid("Agent rollback requires its original home"))?;
        Ok(ReservedPurge {
            authority_fence: lease
                .op_fence
                .checked_add(1)
                .ok_or_else(|| invalid("Purge fence overflow"))?,
            open_payload_sha256: None,
            provenance: MutationProvenance {
                originating_fence: lease.originating_fence(),
                runtime: RuntimeIdentity {
                    sandbox_id: self.context.sandbox_id.to_string(),
                    generation: self.context.runtime_generation,
                    home_identity: home.identity().map_err(invalid)?,
                    boot_id: boot_id.clone(),
                },
                workspace_id: Some(self.claim.workspace.id.to_string()),
            },
        })
    }

    pub(super) fn reservation(&self) -> Result<Document, ApplyError> {
        let lease = &self.context.lease;
        let QuiescenceTarget::AgentSlot { runtime_id, .. } = &self.context.quiescence_target else {
            return Err(invalid("Agent rollback requires a slot target"));
        };
        let plan = self.purge_plan()?;
        Ok(doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?,
            "write_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "authority_fence": signed(plan.authority_fence, "Purge fence").map_err(invalid)?,
            "receiver_epoch": signed(self.context.owner_epoch, "receiver epoch").map_err(invalid)?,
            "action_key": self.context.quiescence_key().as_str(),
            "runtime_id": runtime_id,
            "open_receiver": serialize_to_bson(&plan.provenance).map_err(invalid)?,
            "open_action_key": self.context.keys().supervisor_operation_key("open_agent_complete").as_str(),
            "slot": self.claim.agent.id.as_str(),
        })
    }

    pub(super) fn bind_open_pin(
        &self,
        row: &Document,
        reservation: &Document,
    ) -> Result<Document, ApplyError> {
        let digest = match (
            row.get("startup_open_payload"),
            row.get("startup_open_provenance"),
        ) {
            (None, None) => Bson::Null,
            (Some(payload), Some(provenance)) => {
                let payload: OpenAgentCompletePayload =
                    deserialize_from_bson(payload.clone()).map_err(invalid)?;
                let provenance: MutationProvenance =
                    deserialize_from_bson(provenance.clone()).map_err(invalid)?;
                let claim = self.claim;
                if provenance != self.purge_plan()?.provenance
                    || !matches!(reservation.get_str("open_action_key"), Ok(key) if payload.rt_op_id == key)
                    || payload.resources.agent_id.as_str() != claim.agent.id.as_str()
                    || payload.resources.worktree.workspace != claim.workspace.name
                    || payload.resources.worktree.name != claim.worktree.name
                    || claim.workspace.resolved_commit.as_deref()
                        != Some(payload.resources.base.as_str())
                {
                    return Err(invalid("Agent Open pin does not match the Purge target"));
                }
                Bson::String(layer2_core::profiles::content_digest(&payload).map_err(invalid)?)
            }
            _ => return Err(invalid("Agent Open pin is incomplete")),
        };
        let mut reservation = reservation.clone();
        reservation.insert("open_payload_sha256", digest);
        if let Some(material) = crate::store::startup_open::record_skills(row) {
            reservation.insert(crate::store::startup_open::RESOLVED_SKILLS, material);
        }
        if let Some(failure) = row.get(crate::store::startup_open::SKILL_FAILURE) {
            reservation.insert(crate::store::startup_open::SKILL_FAILURE, failure);
        }
        if let Some(refusal) = row.get(WORKTREE_REFUSAL) {
            reservation.insert(WORKTREE_REFUSAL, refusal);
        }
        Ok(reservation)
    }

    pub(super) async fn reserve(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        reservation: &Document,
    ) -> Result<(TransitionOutcome, Option<String>), ApplyError> {
        if !(self.scope_is_current)() {
            return Ok((TransitionOutcome::Superseded, None));
        }
        let lease = &self.context.lease;
        let id = self.claim.agent.id.as_str();
        let mut filter = self.live_filter()?;
        filter.insert("op_rollback_cause", doc! {"$exists": true});
        match check_fence(&store.agents, scope.session(), id, lease.op_fence).await? {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok((TransitionOutcome::StaleFence, None)),
            FenceCheck::Superseded => return Ok((TransitionOutcome::Superseded, None)),
        }
        let Some(row) = scope.find_one(&store.agents, filter.clone()).await? else {
            return Ok((TransitionOutcome::Superseded, None));
        };
        if row.contains_key(WORKTREE_REFUSAL) {
            return Ok((TransitionOutcome::Superseded, None));
        }
        let reservation = self.bind_open_pin(&row, reservation)?;
        let current = read_agent(&row)?;
        if !self
            .matches_claimed_agent(store, scope, &row, &current)
            .await?
            || !self.pin_hierarchy(store, scope, &current).await?
        {
            return Ok((TransitionOutcome::Superseded, None));
        }
        // Allow an incumbent to reuse the exact reservation and a successor
        // for the same rollback to advance its receiver authority.
        filter.insert("$or", vec![
            doc! {"startup_purge_reservation": {"$exists": false}},
            doc! {"startup_purge_reservation": &reservation},
            doc! {"startup_purge_reservation.operation_id": &lease.op_id,
                "startup_purge_reservation.runtime_id": reservation.get_str("runtime_id").map_err(invalid)?,
                "startup_purge_reservation.open_receiver": reservation.get("open_receiver").ok_or_else(|| invalid("Missing reserved receiver"))?,
                "startup_purge_reservation.open_action_key": reservation.get_str("open_action_key").map_err(invalid)?,
                "startup_purge_reservation.slot": id,
                "startup_purge_reservation.open_payload_sha256": reservation.get("open_payload_sha256").ok_or_else(|| invalid("Missing reserved Open digest"))?,
                "startup_purge_reservation.write_fence": {"$lt": signed(lease.op_fence, "Agent fence").map_err(invalid)?}},
        ]);
        let digest = reservation
            .get_str("open_payload_sha256")
            .ok()
            .map(str::to_owned);
        let outcome = transition_with_fence_where(
            &store.agents,
            scope.session(),
            id,
            lease.op_fence,
            "starting",
            filter,
            doc! {"$set": {"startup_purge_reservation": reservation}},
        )
        .await?;
        Ok((outcome, digest))
    }
}

impl MongoAgentStartupCustody {
    pub(crate) async fn schedule_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        context: &OperationContext,
        retry_not_before_ms: i64,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let mut rollback_context = context.clone();
        rollback_context.lease.phase = OpExecPhase::FencingRollback;
        let custody = Rollback {
            claim,
            context: &rollback_context,
            scope_is_current,
        };
        if context.lease != claim.lease
            || context.lease.phase != OpExecPhase::Executing
            || !custody.matches_claim()
            || !scope_is_current()
        {
            return Ok(Confirmed::Superseded);
        }
        let custody = Rollback { context, ..custody };
        let store = &self.store;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let (mut session, admission) = store
                .open_admitted_session(
                    Some(&claim.lease.owner_member),
                    store_deadline(),
                    "startup_hold",
                )
                .await
                .map_err(AdmittedOpenError::into_conflict)?;
            let outcome = with_member_permit(admission, async {
                let mut scope = TransactionScope::start(&mut session)
                    .await
                    .map_err(unavailable)?;
                let result = custody
                    .write_hold(store, &mut scope, retry_not_before_ms)
                    .await;
                let session = scope.release();
                let expected = match result {
                    Ok(Confirmed::Applied(expected)) => expected,
                    Err(ApplyError::Driver(error)) if is_transient(&error) => {
                        let _ = session.abort_guarded().await;
                        return Ok(None);
                    }
                    other => {
                        session.abort_guarded().await.map_err(unavailable)?;
                        return other
                            .map(|outcome| {
                                Some(Ok(match outcome {
                                    Confirmed::StaleFence => Confirmed::StaleFence,
                                    Confirmed::Superseded => Confirmed::Superseded,
                                    _ => unreachable!(),
                                }))
                            })
                            .map_err(ApplyError::into_store);
                    }
                };
                match commit_transaction(session).await {
                    CommitOutcome::Committed => Ok(Some(Ok(Confirmed::Applied(())))),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Unknown(error) => Ok(Some(Err((expected, error)))),
                    CommitOutcome::Failed(error) => Err(unavailable(error)),
                }
            })
            .await?;
            match outcome {
                None => continue,
                Some(Ok(confirmed)) => return Ok(confirmed),
                Some(Err((expected, error))) => {
                    return self
                        .reconcile_startup_hold(claim, &expected, scope_is_current)
                        .await?
                        .ok_or_else(|| unavailable(error));
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    pub(crate) async fn reconcile_startup_hold(
        &self,
        claim: &AgentStartupClaim,
        expected: &Document,
        scope_is_current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<Confirmed<()>>, SandboxStoreError> {
        let store = &self.store;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = TransactionScope::start(&mut session)
            .await
            .map_err(unavailable)?;
        let outcome = async {
            match scope
                .check_lifecycle_fence(&store.agents, claim.agent.id.as_str(), claim.lease.op_fence)
                .await?
            {
                FenceCheck::StaleFence => return Ok(Some(Confirmed::StaleFence)),
                FenceCheck::Superseded => return Ok(Some(Confirmed::Superseded)),
                FenceCheck::Current => {}
            }
            if !scope_is_current() {
                return Ok(Some(Confirmed::Superseded));
            }
            let row = scope.find_one(&store.agents, expected.clone()).await?;
            Ok::<_, ApplyError>(
                row.filter(|row| row.get(STARTUP_HOLD) == expected.get(STARTUP_HOLD))
                    .map(|_| Confirmed::Replayed(())),
            )
        }
        .await;
        let session = scope.release();
        if matches!(outcome, Ok(Some(Confirmed::Replayed(())))) {
            return match commit_transaction(session).await {
                CommitOutcome::Committed if scope_is_current() => Ok(Some(Confirmed::Replayed(()))),
                CommitOutcome::Committed => Ok(Some(Confirmed::Superseded)),
                CommitOutcome::Retry(error)
                | CommitOutcome::Unknown(error)
                | CommitOutcome::Failed(error) => Err(unavailable(error)),
            };
        }
        session.abort_guarded().await.map_err(unavailable)?;
        outcome.map_err(ApplyError::into_store)
    }
}

impl Rollback<'_> {
    async fn write_hold(
        &self,
        store: &MongoSandboxStore,
        scope: &mut TransactionScope<'_>,
        retry_not_before_ms: i64,
    ) -> Result<Confirmed<Document>, ApplyError> {
        let lease = &self.context.lease;
        let agent = &self.claim.agent;
        match scope
            .check_lifecycle_fence(&store.agents, agent.id.as_str(), lease.op_fence)
            .await?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
        }
        let predicate = self.live_filter()?;
        let Some(row) = scope.find_one(&store.agents, predicate.clone()).await? else {
            return Ok(Confirmed::Superseded);
        };
        let current = read_agent(&row)?;
        if !self
            .matches_claimed_agent(store, scope, &row, &current)
            .await?
            || !self.pin_hierarchy(store, scope, &current).await?
        {
            return Ok(Confirmed::Superseded);
        }

        // An expired operation is due for rollback even if the policy would
        // normally defer another Open attempt beyond that point.
        let due_ms = retry_not_before_ms.min(lease.deadline_at_ms);
        let ready_at = mongodb::bson::DateTime::from_millis(due_ms)
            .try_to_rfc3339_string()
            .map_err(invalid)?;
        let mut next = current.clone();
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| invalid("Agent revision overflow"))?;
        next.work.attempts = next.work.attempts.saturating_add(1);
        next.updated_at = layer2_core::now_rfc3339().max(current.updated_at.clone());
        next.work.ready_at = ready_at.clone();
        let origin = signed(lease.originating_fence(), "original Agent fence").map_err(invalid)?;
        let mut logs = Vec::new();
        let marker_seq = if let Some(marker) = row.get(STARTUP_HOLD) {
            let marker = marker
                .as_document()
                .ok_or_else(|| invalid("Invalid startup hold"))?;
            let seq = marker.get_i64("marker_seq").map_err(invalid)?;
            if marker.get_str("operation_id").ok() != Some(lease.op_id.as_str())
                || marker.get_i64("originating_fence").ok() != Some(origin)
                || seq <= 0
                || u64::try_from(seq).map_err(invalid)? > current.conversation.last_seq
            {
                return Err(invalid("Startup hold belongs to a different operation"));
            }
            seq
        } else {
            let seq = current
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or_else(|| invalid("Agent sequence overflow"))?;
            next.conversation.last_seq = seq;
            logs.push(AgentLogEntry {
                agent_id: current.id.clone(),
                seq,
                appended_at: next.updated_at.clone(),
                kind: AgentLogKind::LifecycleCapacityExhausted {
                    failure: TypedFailure {
                        class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                        detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
                    },
                },
            });
            signed(seq, "Agent startup hold sequence").map_err(invalid)?
        };

        let revision = signed(next.revision, "Agent retry revision").map_err(invalid)?;
        let marker = doc! {
            "operation_id": &lease.op_id, "originating_fence": origin,
            "marker_seq": marker_seq, "retry_not_before_ms": retry_not_before_ms,
            "attempts": i64::from(next.work.attempts), "revision": revision,
        };
        let mut fields = agent_replacement_fields(&next)?;
        crate::store::agent_conversation_store::carry_checkpoint_fields(
            &row,
            &current,
            &next,
            &mut fields,
        )?;
        fields.insert(STARTUP_HOLD, &marker);
        let live_until = row
            .get_document("op_lease")
            .and_then(|lease| lease.get_i64("lease_until_ms"))
            .map_err(invalid)?;
        fields.insert("op_lease.lease_until_ms", live_until.min(due_ms));
        let operation = PublicationIdentity {
            key: self
                .context
                .keys()
                .supervisor_operation_key(&format!("startup_hold_{revision}"))
                .to_string(),
            fingerprint: publication::request_digest(&marker)?,
            appended_at: next.updated_at.clone(),
        };
        projection::publish_starting_change(
            store,
            scope,
            &row,
            PublicationInput {
                operation: &operation,
                current: &current,
                next: &next,
                logs: &logs,
                capacity: if logs.is_empty() {
                    AppendCapacity::Normal
                } else {
                    AppendCapacity::StopOrFailure
                },
                result_digest: publication::result_digest(&marker)?,
            },
            AggregateUpdate {
                fields,
                filter: cma_am_mongo_primitives::guarded::lifecycle_admission_filter(
                    agent.id.as_str(),
                    Some(lease.op_fence),
                    AgentStatus::Starting.as_str(),
                    predicate,
                )?,
            },
        )
        .await?;
        Ok(Confirmed::Applied(doc! {
            "_id": agent.id.as_str(), "revision": revision, "status": "starting",
            "op_lease.op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "work_ready_at": &ready_at, "record.work.ready_at": &ready_at,
            "record.work.attempts": i64::from(next.work.attempts),
            (STARTUP_HOLD): marker,
        }))
    }
}
