//! Atomic Mongo scheduling for owner-authorized agent stop and deletion.

use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentControlTarget,
    AgentDeleteRequest, AgentStopRequest,
};
use layer2_core::sandbox::{Agent, AgentStatus};

use super::agent_control_transaction::{schedule_delete, schedule_stop};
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
        super::agent_worktree_recovery::begin(self, id, caller, operation_id, successor_id, now)
            .await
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

#[cfg(test)]
pub(super) fn plan_stop(
    current: Agent,
    request: &AgentStopRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    if current.status == AgentStatus::Stopping {
        return if current.requested_stop_reason.as_ref() == Some(&request.reason) {
            Ok(AgentControlResult::Existing(current))
        } else {
            Err(AgentControlStoreError::StopReasonConflict)
        };
    }
    require_exact_target(&current, &request.target)?;
    if !current.status.is_live() {
        return Err(AgentControlStoreError::StatusConflict {
            status: current.status,
        });
    }
    if current.stop_reason.is_some() || current.stopped_at.is_some() || current.deleted_at.is_some()
    {
        return Err(AgentControlStoreError::Corrupt(
            "live agent contains terminal stop data".into(),
        ));
    }
    let mut next = current;
    next.request_stop(request.reason.clone(), request.requested_at.clone())
        .map_err(|_| AgentControlStoreError::Conflict)?;
    Ok(AgentControlResult::Scheduled(next))
}

#[cfg(test)]
pub(super) fn plan_delete(
    current: Agent,
    request: &AgentDeleteRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    if matches!(current.status, AgentStatus::Deleting | AgentStatus::Deleted) {
        return Ok(AgentControlResult::Existing(current));
    }
    require_exact_target(&current, &request.target)?;
    if !matches!(current.status, AgentStatus::Stopped | AgentStatus::Failed) {
        return Err(AgentControlStoreError::StatusConflict {
            status: current.status,
        });
    }
    if current.requested_stop_reason.is_some() {
        return Err(AgentControlStoreError::Corrupt(
            "terminal agent still contains a requested stop reason".into(),
        ));
    }
    let mut next = current;
    next.request_delete(request.requested_at.clone())
        .map_err(|_| AgentControlStoreError::Conflict)?;
    Ok(AgentControlResult::Scheduled(next))
}

#[cfg(test)]
fn require_exact_target(
    agent: &Agent,
    target: &AgentControlTarget,
) -> Result<(), AgentControlStoreError> {
    if agent.status != target.expected_status || agent.revision != target.expected_revision {
        return Err(AgentControlStoreError::Conflict);
    }
    Ok(())
}

impl MongoSandboxStore {
    pub(crate) async fn due_scoped_agent_controls(
        &self,
        scope: &layer2_core::agent_ownership::WorkScope<'_>,
        now: std::time::SystemTime,
        limit: u16,
        receiver_holds: &std::collections::BTreeSet<layer2_core::AgentId>,
    ) -> Result<
        Vec<layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use futures_util::TryStreamExt as _;
        use layer2_core::agent_ownership::{ScopedCandidate, PROTOCOL_VERSION};
        use mongodb::bson::doc;
        if limit == 0 || scope.buckets.is_empty() || scope.protocol != PROTOCOL_VERSION {
            return Ok(Vec::new());
        }
        let mut filter = control_status_filter();
        filter.insert(
            "shard_id",
            doc! {"$in": scope.buckets.iter().map(|bucket| i32::from(*bucket)).collect::<Vec<_>>()},
        );
        filter.insert(
            "_id",
            doc! {"$nin": receiver_holds.iter().map(|id| id.to_string()).collect::<Vec<_>>()},
        );
        filter.insert("work_ready_at", doc! {"$lte": layer2_core::rfc3339_at(now)});
        let mut rows = self
            .agents
            .find(filter)
            .projection(doc! {"sandbox_id": 1, "shard_id": 1})
            .sort(doc! {"work_ready_at": 1, "_id": 1})
            .limit(i64::from(limit))
            .await
            .map_err(scoped_unavailable)?;
        let mut candidates = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(scoped_unavailable)? {
            let bad = || {
                layer2_core::sandbox::store::SandboxStoreError::Corrupt(
                    "invalid Agent control placement".into(),
                )
            };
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
            layer2_core::sandbox::lifecycle::ActiveOpLease,
            layer2_core::sandbox::lifecycle::AgentStatus,
            u64,
        )>,
        layer2_core::sandbox::store::SandboxStoreError,
    > {
        use super::agent_control_lineage::read_settled_agent_delete;
        use super::agent_control_transaction::delete::{log_error, paused_finality};
        use super::agent_log_segments::transaction_scope::TransactionScope;
        use super::sandbox_mongo::{commit_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use layer2_core::agent_ownership::{execution_owner, PROTOCOL_VERSION};
        use layer2_core::sandbox::AgentStatus;
        use mongodb::bson::doc;

        if !scope.accepts(candidate) || scope.protocol != PROTOCOL_VERSION {
            return Ok(None);
        }
        let Some(owner) = execution_owner().filter(|owner| {
            owner.agent_id == candidate.id
                && owner.instance_id == scope.member_instance_id
                && owner.protocol == scope.protocol
                && owner.epoch > 0
        }) else {
            return Ok(None);
        };
        let mut tx = self
            .client
            .start_session()
            .await
            .map_err(scoped_unavailable)?;
        let mut transaction = TransactionScope::start(&mut tx)
            .await
            .map_err(scoped_unavailable)?;
        let Some(StagedAgentControl {
            snapshot,
            lease,
            status,
        }) = transaction
            .stage_agent_control_claim(self, candidate, scope.member_instance_id, now)
            .await?
        else {
            tx.abort_guarded().await.map_err(scoped_unavailable)?;
            return Ok(None);
        };
        let offline = status == AgentStatus::Deleting
            && snapshot.sandbox.status == layer2_core::sandbox::SandboxStatus::Paused
            && snapshot.sandbox.runtime.is_none();
        let history = if offline {
            let result = async {
                let finality = paused_finality(self, &mut transaction, &snapshot).await?;
                self.settle_child_delete(
                    &mut transaction,
                    &AgentControlTarget::from(&snapshot.agent),
                    &lease,
                    finality,
                    &layer2_core::rfc3339_at(now),
                )
                .await
                .map_err(log_error)
            }
            .await;
            match result {
                Ok((
                    cma_am_mongo_primitives::guarded::TransitionOutcome::Applied,
                    Some(history),
                )) => Some(history),
                Ok(_) => {
                    tx.abort_guarded().await.map_err(scoped_unavailable)?;
                    return Ok(None);
                }
                Err(error) => {
                    tx.abort_guarded().await.map_err(scoped_unavailable)?;
                    return Err(error);
                }
            }
        } else {
            None
        };
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed if offline => Ok(None),
            CommitOutcome::Committed => Ok(Some((
                snapshot.agent,
                snapshot.sandbox,
                snapshot.workspace,
                snapshot.worktree,
                lease,
                status,
                owner.epoch,
            ))),
            CommitOutcome::Retry(_) => Ok(None),
            CommitOutcome::Unknown(error) if offline => {
                let (Some(at), Some(history)) = (tx.operation_time(), history.as_ref()) else {
                    return Err(scoped_unavailable(error));
                };
                let settled = read_settled_agent_delete(
                    self,
                    &snapshot.agent,
                    &lease,
                    doc! {"agent_delete_finality.kind": "offline"},
                    at,
                    history,
                )
                .await?;
                if settled {
                    Ok(None)
                } else {
                    Err(scoped_unavailable(error))
                }
            }
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                Err(scoped_unavailable(error))
            }
        }
    }

    pub(in crate::store) async fn stage_scoped_agent_control(
        &self,
        tx: &mut mongodb::ClientSession,
        candidate: &layer2_core::agent_ownership::ScopedCandidate<layer2_core::AgentId>,
        member_instance_id: &str,
        now: std::time::SystemTime,
    ) -> Result<Option<StagedAgentControl>, layer2_core::sandbox::store::SandboxStoreError> {
        use super::agent_control_lineage::{
            fence_control_lineage, load_control_snapshot, workspace_permits_stop, LineageError,
        };
        use super::agent_control_transaction::CONTROL_UNCLAIMED;
        use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
        use futures_util::TryStreamExt as _;
        use layer2_core::sandbox::lifecycle::{ActiveOpLease, AgentStatus};
        use layer2_core::sandbox::store::SandboxStoreError;
        use mongodb::bson::{doc, serialize_to_bson, Document};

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
            .map_err(scoped_unavailable)?;
        let Some(row): Option<Document> = cursor
            .stream(&mut *tx)
            .try_next()
            .await
            .map_err(scoped_unavailable)?
        else {
            return Ok(None);
        };
        let current = super::agents::read_agent(&row)?;
        let bad = || SandboxStoreError::Corrupt("invalid Agent control lease".into());
        let stored = row.get("op_lease").ok_or_else(bad)?.clone();
        let incumbent: ActiveOpLease =
            mongodb::bson::deserialize_from_bson(stored.clone()).map_err(|_| bad())?;
        let now_ms = row
            .get_datetime("control_claim_time")
            .map_err(|_| bad())?
            .timestamp_millis();
        let status_name = row.get_str("status").map_err(|_| bad())?;
        let status: AgentStatus =
            mongodb::bson::deserialize_from_bson(status_name.into()).map_err(|_| bad())?;
        let successor = if incumbent.owner_member == CONTROL_UNCLAIMED {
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
        let snapshot = load_control_snapshot(self, &AgentControlTarget::from(&current), tx, false)
            .await
            .map_err(|error| match error {
                LineageError::Driver(error) => scoped_unavailable(error),
                LineageError::Domain(_) => SandboxStoreError::Conflict,
                LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
            })?;
        if lease.op_kind == layer2_core::sandbox::lifecycle::MajorOpKind::StopAgent
            && !workspace_permits_stop(&snapshot.workspace)
        {
            return Ok(None);
        }
        self.fence_agent_effect_transaction(&current.id, tx)
            .await
            .map_err(|error| match error {
                super::agent_ownership::FenceError::Driver(error) => scoped_unavailable(error),
                super::agent_ownership::FenceError::Domain(error) => error,
            })?;
        fence_control_lineage(self, &snapshot, &lease.op_id, tx)
            .await
            .map_err(|error| match error {
                LineageError::Driver(error) => scoped_unavailable(error),
                LineageError::Domain(_) => SandboxStoreError::Conflict,
                LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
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
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let matched = self
            .agents
            .update_one(
                filter,
                doc! {
                    "$set": {"op_lease": serialize_to_bson(&lease).map_err(|_| bad())?},
                },
            )
            .session(&mut *tx)
            .await
            .map_err(scoped_unavailable)?
            .matched_count;
        if matched != 1 {
            return Ok(None);
        }
        Ok(Some(StagedAgentControl {
            snapshot,
            lease,
            status,
        }))
    }

    pub(crate) async fn scoped_agent_control_custody(
        &self,
        id: &layer2_core::AgentId,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
    ) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
        use mongodb::bson::{doc, serialize_to_bson};
        let mut query = control_status_filter();
        query.extend(doc! {
            "_id": id.as_str(),
            "op_lease": serialize_to_bson(lease).map_err(|error| layer2_core::sandbox::store::SandboxStoreError::Corrupt(error.to_string()))?,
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

fn control_status_filter() -> mongodb::bson::Document {
    use mongodb::bson::doc;
    doc! {"$or": [
        {"status": "stopping", "op_lease.op_kind": "stop_agent"},
        {"status": "restarting", "op_lease.op_kind": "restart_agent"},
        {"status": "deleting", "op_lease.op_kind": "delete_agent"},
    ]}
}

fn scoped_unavailable(
    error: mongodb::error::Error,
) -> layer2_core::sandbox::store::SandboxStoreError {
    layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string())
}

pub(in crate::store) struct StagedAgentControl {
    snapshot: super::agent_control_lineage::ControlSnapshot,
    lease: layer2_core::sandbox::lifecycle::ActiveOpLease,
    status: layer2_core::sandbox::AgentStatus,
}
