//! Fenced Agent writer claims and exact Workspace wait recovery.
use std::time::SystemTime;

use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::{
    agent_failure_pacing, agent_inspection_park, agent_worker_transaction, agents,
    child_writer_claims::{persist_observed, ChildWriterClaim},
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
};
use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, GuardedWriteError, PreemptionOutcome, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::agent_ownership::{execution_owner, ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    store::{
        AgentStartupClaim, AgentWorkClaimDetail as ClaimDetail, AgentWorkClaimError,
        AgentWorkerStore, SandboxStoreError,
    },
    Agent, AgentStatus,
};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};

use crate::store::sandbox_mongo::{commit_transaction, is_transient, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;

mod rejected_workspace;

enum StartupClaim {
    Claimed(Box<AgentStartupClaim>),
    RejectedWorkspace,
}

impl MongoSandboxStore {
    pub(super) async fn claim_startup_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        if !scope.accepts(candidate)
            || scope.protocol != PROTOCOL_VERSION
            || scope.member_instance_id.is_empty()
            || scope.member_instance_id == agents::STARTUP_UNCLAIMED
            || self
                .agent_manager_instance
                .as_deref()
                .is_some_and(|id| id != scope.member_instance_id)
        {
            return Ok(None);
        }
        let now = layer2_core::rfc3339_at(now);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let mut session = self.client.start_session().await.map_err(guard_error)?;
            let mut transaction = TransactionScope::start(&mut session)
                .await
                .map_err(guard_error)?;
            let result = self
                .try_claim_startup(scope, candidate, &now, retry_revision, &mut transaction)
                .await;
            let session = transaction.release();
            match result {
                Ok(Some(outcome)) => match commit_transaction(session).await {
                    CommitOutcome::Committed => {
                        let StartupClaim::Claimed(claim) = outcome else {
                            return Ok(None);
                        };
                        tracing::debug!(agent_id = %claim.agent.id, sandbox_id = %claim.sandbox.id,
                            fence = claim.lease.op_fence, placement_revision = scope.placement_revision,
                            "Claimed Agent startup");
                        return Ok(Some(*claim));
                    }
                    CommitOutcome::Retry(_) => continue,
                    CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                        return Err(guard_error(error));
                    }
                },
                result => {
                    if let Err(error) = session.abort_guarded().await {
                        return Err(guard_error(error));
                    }
                    match result {
                        Ok(None) => return Ok(None),
                        Err(GuardedWriteError::Mongo(error)) if is_transient(&error) => continue,
                        Err(error) => return Err(guard_error(error)),
                        Ok(Some(_)) => unreachable!("a claimed operation enters commit"),
                    }
                }
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }

    async fn try_claim_startup(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: &str,
        retry_revision: Option<u64>,
        transaction: &mut TransactionScope<'_>,
    ) -> Result<Option<StartupClaim>, GuardedWriteError> {
        use futures_util::TryStreamExt as _;
        let session = transaction.session();
        let ready_at = doc! {"$dateFromString": {
            "dateString": "$work_ready_at", "onError": null, "onNull": null,
        }};
        let mut predicate = doc! {
            "_id": candidate.id.as_str(),
            "sandbox_id": candidate.sandbox_id.as_str(),
            "shard_id": {"$eq": i32::from(candidate.shard_id),
                "$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
            "status": "starting",
            "work_ready_at": {"$lte": now},
            "op_lease.op_kind": "start_agent",
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
            "channel_reuse_cleanup_execution": {"$exists": false},
            "$expr": {"$and": [
                {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$ne": [ready_at.clone(), null]},
                {"$lte": [ready_at, "$$NOW"]},
            ]},
        };
        if let Some(revision) = retry_revision {
            predicate.insert("revision", i64::try_from(revision).map_err(invalid)?);
        }
        let mut cursor = self
            .agents
            .aggregate([
                doc! {"$match": &predicate},
                doc! {"$set": {"claim_time": "$$NOW"}},
            ])
            .session(&mut *session)
            .await?;
        let row: Document = match cursor.stream(session).try_next().await? {
            Some(row) => row,
            None => return Ok(None),
        };
        let agent = agents::read_agent(&row).map_err(invalid)?;
        let now_ms = row
            .get_datetime("claim_time")
            .map_err(invalid)?
            .timestamp_millis();
        let original: ActiveOpLease = mongodb::bson::deserialize_from_document(
            row.get_document("op_lease").map_err(invalid)?.clone(),
        )
        .map_err(invalid)?;
        if original.op_kind != MajorOpKind::StartAgent
            || original.op_id.is_empty()
            || original.lease_until_ms > now_ms
        {
            return Ok(None);
        }
        let Some(hierarchy) =
            agent_worker_transaction::observe_startup_hierarchy(self, &agent, session).await?
        else {
            return Ok(None);
        };
        if retry_revision.is_some()
            && (!agent.has_no_runtime_effects() || !hierarchy.worktree.base_commit.is_empty())
        {
            return Ok(None);
        }
        if hierarchy.workspace.owner != agent.owner {
            return rejected_workspace::Rejection {
                row: &row,
                agent: &agent,
                lease: &original,
                hierarchy: &hierarchy,
                predicate,
                now_ms,
            }
            .settle(self, scope.member_instance_id, transaction)
            .await
            .map(|settled| settled.then_some(StartupClaim::RejectedWorkspace));
        }
        let first = crate::store::agent_log_segments::admission::first_message::command_witness(
            self, &row, &agent, session,
        )
        .await?;
        if first.receipt.is_some() && !first.pending {
            return Ok(None);
        }
        let receiver_epoch = self
            .agent_ownership
            .as_ref()
            .and_then(|_| execution_owner())
            .map(|owner| owner.epoch);
        if !agent_worker_transaction::fence_startup_receiver(
            self,
            &agent.id,
            scope.member_instance_id,
            receiver_epoch,
            session,
        )
        .await?
        {
            return Ok(None);
        }
        if hierarchy.worktree.status != layer2_core::sandbox::WorktreeStatus::Creating
            || !agent_worker_transaction::pin_startup_hierarchy(self, &hierarchy, session).await?
        {
            return Ok(None);
        }
        // Pin the exact scoped observation before the lifecycle primitive.
        // This write also rechecks expiry against the store clock at dispatch.
        let pinned = self
            .agents
            .update_one(
                doc! {"$and": [
                    predicate,
                    doc! {"revision": i64::try_from(agent.revision).map_err(invalid)?,
                        "op_lease": row.get_document("op_lease").map_err(invalid)?},
                ]},
                doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
            )
            .session(&mut *session)
            .await?;
        if pinned.matched_count != 1 {
            return Ok(None);
        }
        let epoch = crate::store::sandbox_mongo::record_bson(&receiver_epoch).map_err(invalid)?;
        let unclaimed = original.owner_member == agents::STARTUP_UNCLAIMED;
        let lease = if unclaimed {
            assign_startup_member(original, scope.member_instance_id, now_ms)?
        } else if original.owner_member == scope.member_instance_id {
            original
                .reacquire_expired(now_ms)
                .ok_or_else(|| invalid("invalid startup custody reacquisition"))?
        } else {
            original
                .take_over(scope.member_instance_id.to_owned(), now_ms)
                .ok_or_else(|| invalid("invalid startup custody takeover"))?
        };
        let mut fields = doc! {"startup_receiver_epoch": epoch};
        if self.agent_inspection_parking {
            use agent_inspection_park::{ClaimPark, CLAIM_PROOF, FIELD};
            let proof = match agent_inspection_park::for_claim(
                self,
                &row,
                &agent,
                &hierarchy.sandbox,
                &lease,
                session,
            )
            .await
            .map_err(invalid)?
            {
                ClaimPark::Hold => return Ok(None),
                ClaimPark::Proceed => Bson::Null,
                ClaimPark::Retry(marker) => {
                    let id = marker.get_str("id").map_err(invalid)?;
                    let binding = marker.get_document("binding").map_err(invalid)?;
                    let proof = doc! {"id": id, "binding": binding};
                    fields.insert(FIELD, marker);
                    Bson::Document(proof)
                }
            };
            fields.insert(CLAIM_PROOF, proof);
        }
        if unclaimed {
            fields.insert("op_lease.owner_member", &lease.owner_member);
            fields.insert("op_lease.lease_until_ms", lease.lease_until_ms);
            let updated = guarded_update!(
                &self.agents,
                session,
                agent.id.as_str(),
                lease.op_fence,
                "starting",
                doc! {"$set": fields},
            )
            .await?;
            if updated != TransitionOutcome::Applied {
                return Ok(None);
            }
        } else {
            let new_lease = mongodb::bson::serialize_to_document(&lease).map_err(invalid)?;
            let updated = preempt_with_fence(
                &self.agents,
                session,
                agent.id.as_str(),
                new_lease,
                doc! {"$set": fields},
            )
            .await?;
            if updated
                != (PreemptionOutcome::Applied {
                    fence: lease.op_fence,
                })
            {
                return Ok(None);
            }
        }
        let mut agent = agent;
        agent.hydrate_operation_lease(Some(lease.clone()));
        Ok(Some(StartupClaim::Claimed(Box::new(AgentStartupClaim {
            lease,
            receiver_epoch,
            agent,
            sandbox: hierarchy.sandbox,
            sandbox_fence: hierarchy.sandbox_fence,
            workspace: hierarchy.workspace,
            workspace_fence: hierarchy.workspace_fence,
            worktree: hierarchy.worktree,
            first_command: first.receipt,
            first_command_hold: first.hold,
        }))))
    }
}

fn assign_startup_member(
    mut admitted: ActiveOpLease,
    holder: &str,
    now_ms: i64,
) -> Result<ActiveOpLease, GuardedWriteError> {
    // Fresh admission and recovered startup both reserve an operation and fence
    // before any member owns the row.
    if admitted.op_fence == 0
        || admitted.op_fence != admitted.originating_fence()
        || admitted.phase != OpExecPhase::Executing
    {
        return Err(invalid("invalid unclaimed startup lease"));
    }
    let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).map_err(invalid)?;
    admitted.lease_until_ms = now_ms
        .checked_add(lease_ms)
        .ok_or_else(|| invalid("invalid startup custody"))?;
    admitted.owner_member = holder.to_owned();
    Ok(admitted)
}

fn guard_error(error: impl std::fmt::Display) -> AgentWorkClaimError {
    AgentWorkClaimError::with_detail(
        SandboxStoreError::Unavailable(error.to_string()),
        ClaimDetail::Read,
    )
}

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

impl MongoSandboxStore {
    pub(super) async fn claim_agent_work_rechecking(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
        retry_revision: Option<u64>,
    ) -> Result<Option<Agent>, AgentWorkClaimError> {
        if let Some(revision) = retry_revision {
            let Some(authority) =
                layer2_core::agent_ownership::execution_authority().filter(|authority| {
                    authority.is_current() && authority.token.instance_id == holder
                })
            else {
                return Ok(None);
            };
            let Some(target) = authority
                .placement_target()
                .filter(|target| &target.agent_id == id)
            else {
                return Ok(None);
            };
            let Some(view) = self
                .sandbox_admission_routing()
                .and_then(|routing| routing.snapshot(tokio::time::Instant::now()))
            else {
                return Ok(None);
            };
            let Some(scope) = view.work_scope() else {
                return Ok(None);
            };
            if scope.member_instance_id != holder {
                return Ok(None);
            }
            let Some(now) = layer2_core::seconds_from_rfc3339(&now).and_then(|seconds| {
                SystemTime::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(seconds))
            }) else {
                return Ok(None);
            };
            let candidate = ScopedCandidate {
                id: id.clone(),
                sandbox_id: target.sandbox_id.clone(),
                shard_id: layer2_core::sandbox_shard_id(target.sandbox_id.as_str()),
                placement_revision: scope.placement_revision,
            };
            return self
                .claim_in(&scope, &candidate, now, Some(revision))
                .await
                .map(|claim| claim.map(|claim| claim.agent));
        }
        for _ in 0..TRANSACTION_ATTEMPTS {
            let Some(row) = self
                .agents
                .find_one(doc! {"_id": id.as_str()})
                .await
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(
                        SandboxStoreError::Unavailable(error.to_string()),
                        ClaimDetail::Read,
                    )
                })?
            else {
                return Ok(None);
            };
            if row
                .get_document("op_lease")
                .ok()
                .and_then(|lease| lease.get_str("op_kind").ok())
                == Some("start_agent")
            {
                return Ok(None);
            }
            if agent_inspection_park::has_marker(&row) && self.agent_inspection_parked(id).await? {
                return Ok(None);
            }
            let mut agent = agents::read_agent(&row)?;
            if agent_worker_transaction::pending_adoption::witness::blocks_claim(self, &row, &agent)
                .map_err(|error| {
                    AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                })?
            {
                let retired =
                    agent_worker_transaction::pending_adoption::retirement::retire_expired(
                        self, &row, &agent, &now,
                    )
                    .await
                    .map_err(|error| {
                        AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
                    })?;
                if retired && self.segment_adoption_enabled {
                    continue;
                }
                return Ok(None);
            }
            if self.ownership_retry_hints_active() {
                use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
                if self.preflight(id).await == AdvisoryDecision::Hold {
                    return Ok(None);
                }
            }
            self.recover_agent_work_owner(&mut agent)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?;
            if agent
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.expires_at > now)
            {
                return Ok(None);
            }
            match agent_failure_pacing::decision(self, &row, &agent, &now)
                .await
                .map_err(|error| AgentWorkClaimError::with_detail(error, ClaimDetail::Read))?
            {
                agent_failure_pacing::Decision::Hold => return Ok(None),
                agent_failure_pacing::Decision::Wake => {
                    agent.work.ready_at = now.clone();
                }
                agent_failure_pacing::Decision::Ordinary => {}
            }
            if agent.status != AgentStatus::Ready
                || agent.requested_stop_reason.is_some()
                || !agent.work.skill_is_due(&now)
            {
                return Ok(None);
            }
            let expected = agent.revision;
            agent
                .work
                .claim_skill(holder.to_string(), &now, lease_expires_at.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            agent.revision = expected.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
            match persist_observed(
                self,
                expected,
                ChildWriterClaim::Agent(Box::new(agent.clone())),
            )
            .await
            {
                Ok(true) => return Ok(Some(agent)),
                Ok(false) => return Ok(None),
                Err(error) if matches!(error.store_error, SandboxStoreError::Conflict) => {
                    tokio::task::yield_now().await
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict.into())
    }
}

#[cfg(test)]
mod tests;
