//! Atomic Mongo scheduling for owner-authorized agent stop and deletion.

use crate::store::agent_log_segments::transaction_scope::StoreScope;
use cma_core_store::operation_rules::delete_settlement_rules::{
    DeleteClaimAttempt, DeleteClaimError, DeleteClaimGate, DeleteClaimOwner, DeleteClaimPark,
    DeleteClaimParkWrite, DeleteClaimRetry, delete_claim_attempt, delete_claim_gate,
    delete_claim_park,
};
use cma_operation_runner::fenced_timeout::delete_settlement_rules::{
    DeleteLeaseWrite, delete_lease_write,
};
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentControlTarget,
    AgentDeleteRequest, AgentStopRequest, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentStatus, lifecycle::ActiveOpLease};
use mongodb::bson::{Bson, Document, doc, serialize_to_bson};

use super::agent_control_transaction::{schedule_delete, schedule_stop};
use super::agent_inspection_park::{self, CLAIM_PROOF, ClaimPark, FIELD};
use super::sandbox_mongo::MongoSandboxStore;

#[async_trait::async_trait]
impl AgentControlStore for MongoSandboxStore {
    async fn begin_agent_worktree_recovery(
        &self,
        id: &layer2_core::AgentId,
        caller: &layer2_core::Caller,
        operation_id: &str,
        successor_id: &layer2_core::WorktreeId,
        now: String,
    ) -> Result<Agent, AgentControlStoreError> {
        let request = cma_core_store::agent_worktree_recovery::RecoveryRequest {
            agent: id,
            caller,
            operation_id,
            successor: successor_id,
            now: &now,
        };
        super::agent_worktree_recovery::begin(self, request).await
    }

    async fn schedule_agent_restart(
        &self,
        request: layer2_core::sandbox::store::AgentRestartRequest,
    ) -> Result<layer2_core::sandbox::store::AgentRestartAcceptance, AgentControlStoreError> {
        super::agent_control_transaction::schedule_restart(self, request).await
    }

    async fn schedule_agent_stop(
        &self,
        request: AgentStopRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        schedule_stop(self, request).await
    }

    async fn schedule_agent_delete(
        &self,
        request: AgentDeleteRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        schedule_delete(self, request).await
    }
}

impl MongoSandboxStore {
    pub(crate) async fn due_scoped_agent_controls(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        now: std::time::SystemTime,
        limit: u16,
        _receiver_holds: &std::collections::BTreeSet<layer2_core::AgentId>,
    ) -> Result<
        Vec<layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>>,
        SandboxStoreError,
    > {
        use futures_util::TryStreamExt as _;
        use layer2_core::agent_ownership::{PROTOCOL_VERSION, ScopedCandidate};
        if !delete_claim_gate(
            DeleteClaimGate::Scan {
                limit,
                buckets: scope.buckets.len(),
                protocol: scope.protocol,
            },
            PROTOCOL_VERSION,
        ) {
            return Ok(Vec::new());
        }
        let mut filter = control_status_filter();
        filter.insert(
            "shard_id",
            doc! {"$in": scope.buckets.iter().map(|bucket| i32::from(*bucket)).collect::<Vec<_>>()},
        );
        // Background receiver cooldowns apply to startup and skill work.
        // Owner controls have their own lease-qualified inspection park.
        filter.insert("work_ready_at", doc! {"$lte": layer2_core::rfc3339_at(now)});
        let mut pipeline = vec![doc! {"$match": filter}];
        pipeline.extend(agent_inspection_park::filter(self, false));
        pipeline.extend([
            doc! {"$sort": {"work_ready_at": 1, "_id": 1}},
            doc! {"$limit": i64::from(limit)},
            doc! {"$project": {"sandbox_id": 1, "shard_id": 1}},
        ]);
        let mut rows = self
            .agents
            .aggregate(pipeline)
            .await
            .map_err(scoped_unavailable)?;
        let mut candidates = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(scoped_unavailable)? {
            let bad = || SandboxStoreError::Corrupt("invalid Agent control placement".into());
            let candidate = ScopedCandidate {
                id: layer2_core::AgentId(row.get_str("_id").map_err(|_| bad())?.into()),
                sandbox_id: layer2_core::SandboxId(
                    row.get_str("sandbox_id").map_err(|_| bad())?.into(),
                ),
                shard_id: row
                    .get_i32("shard_id")
                    .ok()
                    .and_then(|bucket| u16::try_from(bucket).ok())
                    .ok_or_else(bad)?,
                placement_revision: scope.placement_revision,
            };
            if !scope.accepts(&candidate) {
                return Err(bad());
            }
            candidates.push(candidate);
        }
        Ok(candidates)
    }

    pub(crate) async fn claim_scoped_agent_control(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        now: std::time::SystemTime,
    ) -> Result<
        Option<(
            Agent,
            layer2_core::sandbox::Sandbox,
            layer2_core::sandbox::Workspace,
            layer2_core::sandbox::Worktree,
            ActiveOpLease,
            AgentStatus,
            u64,
        )>,
        SandboxStoreError,
    > {
        use super::agent_log_segments::transaction_scope::TransactionScope;
        use super::agent_ownership::admission::{AdmittedOpenError, store_deadline};
        use super::sandbox_mongo::{TRANSACTION_ATTEMPTS, is_transient};
        use crate::store::transaction_terminal::{GuardedTerminal as _, with_member_permit};
        use layer2_core::agent_ownership::{PROTOCOL_VERSION, execution_owner};

        if !delete_claim_gate(
            DeleteClaimGate::Candidate {
                in_scope: scope.accepts(candidate),
                protocol: scope.protocol,
            },
            PROTOCOL_VERSION,
        ) {
            return Ok(None);
        }
        let owner = execution_owner();
        if !delete_claim_gate(
            DeleteClaimGate::Owner {
                observed: owner.as_ref().map(|owner| DeleteClaimOwner {
                    agent: owner.agent_id.as_str(),
                    member: owner.instance_id.as_str(),
                    protocol: owner.protocol,
                    epoch: owner.epoch,
                }),
                agent: candidate.id.as_str(),
                member: scope.member_instance_id,
                protocol: scope.protocol,
            },
            PROTOCOL_VERSION,
        ) {
            return Ok(None);
        }
        let Some(owner) = owner else { return Ok(None) };
        for attempt in 0..TRANSACTION_ATTEMPTS {
            super::contention::backoff(attempt).await;
            let open = self
                .open_admitted_session(
                    Some(owner.instance_id.as_str()),
                    store_deadline(),
                    "agent_control_claim",
                )
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => {
                        DeleteClaimError::Terminal(SandboxStoreError::Unavailable(
                            "member write admission deadline exceeded".into(),
                        ))
                    }
                    AdmittedOpenError::Driver(error) if is_transient(&error) => {
                        DeleteClaimError::Transient
                    }
                    AdmittedOpenError::Driver(error) => {
                        DeleteClaimError::Terminal(scoped_unavailable(error))
                    }
                });
            let (mut tx, admission) = match delete_claim_attempt(DeleteClaimAttempt::Open(open)) {
                DeleteClaimRetry::Use(opened) => opened,
                DeleteClaimRetry::Retry => continue,
                DeleteClaimRetry::Fail(error) => return Err(error),
                _ => return Err(SandboxStoreError::Conflict),
            };
            let claimed = with_member_permit(admission, async {
                let begin = TransactionScope::start(&mut tx).await.map_err(|error| {
                    if is_transient(&error) {
                        DeleteClaimError::Transient
                    } else {
                        DeleteClaimError::Terminal(scoped_unavailable(error))
                    }
                });
                let mut transaction = match delete_claim_attempt(DeleteClaimAttempt::Begin(begin)) {
                    DeleteClaimRetry::Use(scope) => scope,
                    DeleteClaimRetry::Retry => return Ok(None),
                    DeleteClaimRetry::Fail(error) => return Err(error),
                    _ => return Err(SandboxStoreError::Conflict),
                };
                let stage = Box::pin(transaction.stage_agent_control_claim(
                    self,
                    candidate,
                    scope.member_instance_id,
                    now,
                ))
                .await
                .map_err(|error| match error {
                    StageControlError::Transient => DeleteClaimError::Transient,
                    StageControlError::Store(error) => DeleteClaimError::Terminal(error),
                });
                let staged = match delete_claim_attempt(DeleteClaimAttempt::Stage(stage)) {
                    DeleteClaimRetry::Use(staged) => staged,
                    DeleteClaimRetry::AbortEmpty => {
                        tx.abort_guarded().await.map_err(scoped_unavailable)?;
                        return Ok(Some(None));
                    }
                    DeleteClaimRetry::AbortRetry => {
                        let _ = tx.abort_guarded().await;
                        return Ok(None);
                    }
                    DeleteClaimRetry::AbortError(error) => {
                        let _ = tx.abort_guarded().await;
                        return Err(error);
                    }
                    _ => return Err(SandboxStoreError::Conflict),
                };
                Box::pin(
                    super::agent_control_transaction::undispatched::finish_claim(
                        self,
                        transaction,
                        staged.snapshot,
                        staged.lease,
                        staged.status,
                        owner.epoch,
                        now,
                    ),
                )
                .await
                .map(Some)
            })
            .await?;
            match delete_claim_attempt::<_, SandboxStoreError>(DeleteClaimAttempt::Finish(claimed))
            {
                DeleteClaimRetry::Use(result) => return Ok(result),
                DeleteClaimRetry::Retry => continue,
                _ => return Err(SandboxStoreError::Conflict),
            }
        }
        Ok(None)
    }

    pub(in crate::store) async fn stage_scoped_agent_control(
        &self,
        tx: &mut mongodb::ClientSession,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        member_instance_id: &str,
        now: std::time::SystemTime,
    ) -> Result<Option<StagedAgentControl>, StageControlError> {
        use super::agent_control_lineage::{
            LineageError, control_snapshot_from_row, fence_control_claim_lineage,
        };
        use super::agent_control_transaction::CONTROL_UNCLAIMED;
        use super::agent_control_transaction::undispatched::workspace_permits_stop;
        use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
        use futures_util::TryStreamExt as _;

        let mut query = control_status_filter();
        query.extend(doc! {
            "_id": candidate.id.as_str(), "sandbox_id": candidate.sandbox_id.as_str(),
            "shard_id": i32::from(candidate.shard_id),
            "work_ready_at": {"$lte": layer2_core::rfc3339_at(now)},
        });
        let mut cursor = self
            .agents
            .aggregate([
                doc! {"$match": query},
                doc! {"$set": {"control_claim_time": "$$NOW"}},
            ])
            .session(&mut *tx)
            .await
            .map_err(stage_driver)?;
        let Some(mut row): Option<Document> = cursor
            .stream(&mut *tx)
            .try_next()
            .await
            .map_err(stage_driver)?
        else {
            return Ok(None);
        };
        let current = super::agents::read_agent(&row).map_err(StageControlError::Store)?;
        let bad = || {
            StageControlError::Store(SandboxStoreError::Corrupt(
                "invalid Agent control lease".into(),
            ))
        };
        let stored = row.get("op_lease").ok_or_else(bad)?.clone();
        let incumbent: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(stored.clone()).map_err(|_| bad())?;
        let now_ms = row
            .get_datetime("control_claim_time")
            .map_err(|_| bad())?
            .timestamp_millis();
        row.remove("control_claim_time");
        let status_name = row.get_str("status").map_err(|_| bad())?;
        let status: AgentStatus =
            mongodb::bson::deserialize_from_bson(status_name.into()).map_err(|_| bad())?;
        let successor = if matches!(
            incumbent.op_kind,
            layer2_core::sandbox::lifecycle::MajorOpKind::DeleteAgent
        ) {
            use cma_operation_runner::fenced_timeout::delete_agent_rules::DeleteClaimStore;

            let duration =
                i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).map_err(|_| bad())?;
            match delete_lease_write(
                DeleteClaimStore::Mongo,
                &incumbent,
                member_instance_id.to_owned(),
                now_ms,
                duration,
            ) {
                DeleteLeaseWrite::Assign {
                    retained,
                    member,
                    expires_ms,
                } => {
                    let mut lease = retained.clone();
                    lease.owner_member = member;
                    lease.lease_until_ms = expires_ms;
                    Some(lease)
                }
                DeleteLeaseWrite::Replace(lease) => Some(lease),
                DeleteLeaseWrite::Hold => None,
                DeleteLeaseWrite::Invalid => return Err(bad()),
            }
        } else if incumbent.owner_member == CONTROL_UNCLAIMED {
            if incumbent.lease_until_ms != 0
                || incumbent.originating_fence() != incumbent.op_fence
                || incumbent.phase != layer2_core::sandbox::lifecycle::OpExecPhase::Executing
            {
                return Err(bad());
            }
            let mut claimed = incumbent.clone();
            claimed.owner_member = member_instance_id.to_owned();
            claimed.lease_until_ms = now_ms
                .checked_add(
                    i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis()).map_err(|_| bad())?,
                )
                .ok_or_else(bad)?;
            Some(claimed)
        } else if incumbent.owner_member == member_instance_id {
            incumbent
                .reacquire_expired(now_ms)
                .or_else(|| incumbent.renew(now_ms))
        } else if incumbent.lease_until_ms <= now_ms {
            incumbent.take_over(member_instance_id.into(), now_ms)
        } else {
            None
        };
        let Some(lease) = successor else {
            return Ok(None);
        };
        let mut snapshot = control_snapshot_from_row(
            self,
            &AgentControlTarget::from(&current),
            tx,
            false,
            row,
            current,
        )
        .await
        .map_err(|error| match error {
            LineageError::Driver(error) => stage_driver(error),
            LineageError::Domain(_) => StageControlError::Store(SandboxStoreError::Conflict),
            LineageError::ReceiptCorrupt(detail) => {
                StageControlError::Store(SandboxStoreError::Corrupt(detail))
            }
        })?;
        let row = &snapshot.row;
        let current = &snapshot.agent;
        let status_name = row.get_str("status").map_err(|_| bad())?;
        if lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent
            && (snapshot.sandbox.status == layer2_core::sandbox::SandboxStatus::Reviving
                || !workspace_permits_stop(&snapshot, true))
        {
            // Starting may be preempted during Revive, but Stop execution needs
            // the successor runtime published by that parent operation.
            return Ok(None);
        }
        // A confirmed inspection retry and its successor custody are published together.
        let mut fields = doc! {"op_lease": serialize_to_bson(&lease).map_err(|_| bad())?};
        if self.agent_inspection_parking {
            let invalid = || {
                StageControlError::Store(SandboxStoreError::Corrupt(
                    "invalid Agent control inspection claim".into(),
                ))
            };
            let park = match agent_inspection_park::for_claim(
                self,
                row,
                &snapshot.agent,
                &snapshot.sandbox,
                &lease,
                tx,
            )
            .await
            .map_err(StageControlError::Store)?
            {
                ClaimPark::Hold => DeleteClaimPark::Hold,
                ClaimPark::Proceed => DeleteClaimPark::Proceed,
                ClaimPark::Retry(marker) => DeleteClaimPark::Retry(marker),
            };
            let proof = match delete_claim_park(park, incumbent.op_fence, lease.op_fence) {
                DeleteClaimParkWrite::Hold => return Ok(None),
                DeleteClaimParkWrite::KeepProof => {
                    row.get(CLAIM_PROOF).cloned().unwrap_or(Bson::Null)
                }
                DeleteClaimParkWrite::ClearProof => Bson::Null,
                DeleteClaimParkWrite::WriteRetry(marker) => {
                    let id = marker.get_str("id").map_err(|_| invalid())?;
                    let binding = marker.get_document("binding").map_err(|_| invalid())?;
                    let proof = doc! {"id": id, "binding": binding};
                    fields.insert(FIELD, marker);
                    Bson::Document(proof)
                }
            };
            fields.insert(CLAIM_PROOF, proof);
            self.agent_work_owner_fields(&snapshot.agent.id, &mut fields)
                .map_err(StageControlError::Store)?;
        }
        self.fence_agent_effect_transaction(&current.id, tx)
            .await
            .map_err(|error| match error {
                super::agent_ownership::FenceError::Driver(error) => stage_driver(error),
                super::agent_ownership::FenceError::Domain(error) => {
                    StageControlError::Store(error)
                }
            })?;
        fence_control_claim_lineage(self, &snapshot, &lease.op_id, tx)
            .await
            .map_err(|error| match error {
                LineageError::Driver(error) => stage_driver(error),
                LineageError::Domain(_) => StageControlError::Store(SandboxStoreError::Conflict),
                LineageError::ReceiptCorrupt(detail) => {
                    StageControlError::Store(SandboxStoreError::Corrupt(detail))
                }
            })?;
        let filter = lifecycle_admission_filter(
            current.id.as_str(),
            Some(incumbent.op_fence),
            status_name,
            doc! {
                "op_lease": stored,
                "revision": row.get_i64("revision").map_err(|_| bad())?,
                "sandbox_id": candidate.sandbox_id.as_str(),
                "shard_id": i32::from(candidate.shard_id),
            },
        )
        .map_err(|error| StageControlError::Store(SandboxStoreError::Corrupt(error.to_string())))?;
        let matched = self
            .agents
            .update_one(filter, doc! {"$set": fields})
            .session(&mut *tx)
            .await
            .map_err(stage_driver)?
            .matched_count;
        if !delete_claim_gate(
            DeleteClaimGate::Written(matched),
            layer2_core::agent_ownership::PROTOCOL_VERSION,
        ) {
            return Ok(None);
        }
        snapshot.agent.hydrate_operation_lease(Some(lease.clone()));
        Ok(Some(StagedAgentControl {
            snapshot,
            lease,
            status,
        }))
    }

    #[cfg(test)]
    pub(crate) async fn claim_before_local_settlement_for_test(
        &self,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        member: &str,
    ) -> ActiveOpLease {
        use super::sandbox_mongo::{CommitOutcome, commit_transaction, start_transaction};
        let mut tx = self.client.start_session().await.unwrap();
        start_transaction(&mut tx).await.unwrap();
        let claim = self
            .stage_scoped_agent_control(&mut tx, candidate, member, std::time::SystemTime::now())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            commit_transaction(&mut tx).await,
            CommitOutcome::Committed
        ));
        claim.lease
    }

    pub(crate) async fn scoped_agent_control_custody(
        &self,
        id: &layer2_core::AgentId,
        lease: &ActiveOpLease,
    ) -> Result<bool, SandboxStoreError> {
        let mut query = control_status_filter();
        query.extend(doc! {
            "_id": id.as_str(),
            "op_lease": serialize_to_bson(lease).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        });
        Ok(self
            .agents
            .find_one(query)
            .projection(doc! {"_id": 1})
            .read_concern(mongodb::options::ReadConcern::majority())
            .await
            .map_err(scoped_unavailable)?
            .is_some())
    }
}

fn control_status_filter() -> Document {
    doc! {"$or": [
        {"status": "stopping", "op_lease.op_kind": "stop_agent"},
        {"status": "restarting", "op_lease.op_kind": "restart_agent"},
        {"status": "deleting", "op_lease.op_kind": "delete_agent"},
    ]}
}

fn scoped_unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

#[derive(Debug)]
pub(in crate::store) enum StageControlError {
    Transient,
    Store(SandboxStoreError),
}

fn stage_driver(error: mongodb::error::Error) -> StageControlError {
    if super::sandbox_mongo::is_transient(&error) {
        StageControlError::Transient
    } else {
        StageControlError::Store(scoped_unavailable(error))
    }
}

pub(in crate::store) struct StagedAgentControl {
    snapshot: super::agent_control_lineage::ControlSnapshot,
    lease: ActiveOpLease,
    status: AgentStatus,
}
