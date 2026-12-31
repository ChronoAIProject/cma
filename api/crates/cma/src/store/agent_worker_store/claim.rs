//! Fenced Agent writer claims and exact Workspace wait recovery.
use std::time::SystemTime;

use crate::store::{
    agent_failure_pacing, agent_inspection_park, agent_worker_transaction, agents,
    child_writer_claims::persist_observed,
    sandbox_mongo::{MongoSandboxStore, TRANSACTION_ATTEMPTS},
};
use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, transition_with_fence_where, GuardedWriteError, PreemptionOutcome,
    TransitionOutcome,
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
use mongodb::ClientSession;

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
        super::startup_claim_transaction::claim(self, scope, candidate, &now, retry_revision).await
    }

    pub(super) async fn try_claim_startup(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: &str,
        retry_revision: Option<u64>,
        observed: &std::sync::OnceLock<ActiveOpLease>,
        session: &mut ClientSession,
    ) -> Result<Option<AgentStartupClaim>, GuardedWriteError> {
        use futures_util::TryStreamExt as _;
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
                {"$or": [
                    {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    {"$and": [
                        {"$ne": ["$op_lease.owner_member", {"$literal": scope.member_instance_id}]},
                        {"$ne": ["$op_lease.owner_member", {"$literal": agents::STARTUP_UNCLAIMED}]},
                    ]},
                ]},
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
        if original.op_kind != MajorOpKind::StartAgent || original.op_id.is_empty() {
            return Ok(None);
        }
        if original.lease_until_ms > now_ms {
            if original.owner_member == scope.member_instance_id
                || original.owner_member == agents::STARTUP_UNCLAIMED
                || original.owner_member.is_empty()
            {
                return Ok(None);
            }
            let members = self
                .client
                .database(&self.agents.namespace().db)
                .collection::<Document>(crate::store::agent_ownership::MEMBERS);
            let mut termination = crate::store::agent_ownership::terminated_incarnation_filter();
            termination.insert("_id", &original.owner_member);
            let dead = members
                .find_one(termination)
                .projection(doc! {"_id": 1})
                .session(&mut *session)
                .await?;
            if dead.is_none() {
                return Ok(None);
            }
        }
        let Some(hierarchy) =
            agent_worker_transaction::startup_hierarchy(self, &agent, session).await?
        else {
            return Ok(None);
        };
        let unclaimed = original.owner_member == agents::STARTUP_UNCLAIMED;
        let waited_for_parent = unclaimed && hierarchy.worktree.base_commit.is_empty();
        if let Some(first) = observed.get() {
            if first != &original || (!waited_for_parent && now_ms >= first.deadline_at_ms) {
                return Ok(None);
            }
        } else {
            observed.get_or_init(|| original.clone());
        }
        if retry_revision.is_some()
            && (!agent.has_no_runtime_effects() || !hierarchy.worktree.base_commit.is_empty())
        {
            return Ok(None);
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
        // Recheck the exact scoped observation and expiry before assigning custody.
        let pinned = self
            .pin_startup_claim(
                &agent,
                original.op_fence,
                row.get_document("op_lease").map_err(invalid)?,
                predicate,
                session,
            )
            .await?;
        if pinned != TransitionOutcome::Applied {
            return Ok(None);
        }
        let epoch = crate::store::sandbox_mongo::record_bson(&receiver_epoch).map_err(invalid)?;
        let lease = if unclaimed {
            let mut assigned = assign_startup_member(original, scope.member_instance_id, now_ms)?;
            // Admission leaves the base empty only when the parent is still preparing.
            // Start the child's own budget once, under the pinned Ready hierarchy.
            if waited_for_parent {
                let budget =
                    i64::try_from(assigned.op_kind.hard_deadline().as_millis()).map_err(invalid)?;
                assigned.deadline_at_ms = now_ms
                    .checked_add(budget)
                    .ok_or_else(|| invalid("invalid startup deadline"))?;
            }
            assigned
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
            // Confirmation matches the proof to this claim's owner epoch, as for control claims.
            // The receiver fence above proved that owner, so this cannot refuse.
            self.agent_work_owner_fields(&agent.id, &mut fields)
                .map_err(invalid)?;
        }
        if unclaimed {
            fields.insert("op_lease.owner_member", &lease.owner_member);
            fields.insert("op_lease.lease_until_ms", lease.lease_until_ms);
            fields.insert("op_lease.deadline_at_ms", lease.deadline_at_ms);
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
        let startup_open_payload = row
            .get("startup_open_payload")
            .cloned()
            .map(mongodb::bson::deserialize_from_bson)
            .transpose()
            .map_err(invalid)?;
        let mut agent = agent;
        agent.hydrate_operation_lease(Some(lease.clone()));
        Ok(Some(AgentStartupClaim {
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
            startup_open_payload,
        }))
    }

    pub(in crate::store) async fn pin_startup_claim(
        &self,
        agent: &Agent,
        fence: u64,
        lease: &Document,
        predicate: Document,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        transition_with_fence_where(
            &self.agents,
            session,
            agent.id.as_str(),
            fence,
            "starting",
            doc! {"$and": [
                predicate,
                doc! {"revision": i64::try_from(agent.revision).map_err(invalid)?,
                    "op_lease": lease},
            ]},
            doc! {"$inc": {"agent_startup_claim_revision": 1_i64}},
        )
        .await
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

pub(super) fn guard_error(error: impl std::fmt::Display) -> AgentWorkClaimError {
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
            if agent_worker_transaction::pending_adoption::witness::blocks_claim(
                self.segment_adoption_enabled,
                &row,
                &agent,
            )
            .map_err(|error| {
                AgentWorkClaimError::with_detail(error, ClaimDetail::PublicationCustody)
            })? {
                let retired =
                    agent_worker_transaction::pending_adoption::retirement::retire_expired(
                        self.core(),
                        &row,
                        &agent,
                        agents::read_agent,
                        &now,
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
            match persist_observed(self, expected, Box::new(agent.clone())).await {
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
