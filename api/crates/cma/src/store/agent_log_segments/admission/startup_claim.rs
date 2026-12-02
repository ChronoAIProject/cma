use crate::store::{
    agent_inspection_park, agent_worker_transaction, agents, sandbox_mongo::MongoSandboxStore,
};
use cma_am_mongo_primitives::guarded::{
    preempt_with_fence, GuardedWriteError, PreemptionOutcome, TransitionOutcome,
};
use cma_am_mongo_primitives::guarded_update;
use layer2_core::agent_ownership::{execution_owner, ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{store::AgentStartupClaim, Agent};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};

use super::TransactionScope;

mod rejected_workspace;

pub(in crate::store) enum StartupClaim {
    Claimed(Box<AgentStartupClaim>),
    RejectedWorkspace,
}

impl MongoSandboxStore {
    pub(in crate::store) async fn try_claim_startup(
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

pub(in crate::store) fn assign_startup_member(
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

fn invalid(error: impl std::fmt::Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}
