//! Live custody helpers and correlated spans for scoped Agent Restart transactions.
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{AgentRestartAcceptance, AgentRestartSource, SandboxStoreError};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, serialize_to_document, Bson, Document};
use mongodb::options::ReadConcern;
use sha2::{Digest as _, Sha256};
use std::sync::OnceLock;
use std::time::Instant;

use super::ACTIVE_RESTART_FIELD;
use crate::store::agent_control_receipt::{matches_restart_predecessor, RESTART_PREDECESSOR_FIELD};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::AgentStatus;

fn monotonic_us() -> u64 {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    let origin = ORIGIN.get_or_init(Instant::now);
    origin.elapsed().as_micros().min(u128::from(u64::MAX)) as u64
}

fn sha256_hex(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

/// Match `lease` after zero or more confirmed background renewals (which advance
/// only `op_lease.lease_until_ms` forward without altering any fence, owner,
/// operation identity, phase, or original deadline).
pub(in crate::store) fn extend_renews_filter(
    filter: &mut Document,
    lease: &ActiveOpLease,
) -> Result<(), SandboxStoreError> {
    let mut fields = serialize_to_document(lease)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let admitted = fields
        .remove("admitted_fence")
        .unwrap_or_else(|| Bson::Document(doc! {"$exists": false}));
    let op_kind = fields
        .remove("op_kind")
        .ok_or_else(|| SandboxStoreError::Corrupt("missing op_lease.op_kind".into()))?;
    let phase = fields
        .remove("phase")
        .ok_or_else(|| SandboxStoreError::Corrupt("missing op_lease.phase".into()))?;
    let fence = fields
        .remove("op_fence")
        .ok_or_else(|| SandboxStoreError::Corrupt("missing op_lease.op_fence".into()))?;
    filter.insert("op_lease.op_id", &lease.op_id);
    filter.insert("op_lease.op_kind", op_kind);
    filter.insert("op_lease.op_fence", fence);
    filter.insert("op_lease.admitted_fence", admitted);
    filter.insert("op_lease.owner_member", &lease.owner_member);
    filter.insert("op_lease.deadline_at_ms", lease.deadline_at_ms);
    filter.insert("op_lease.phase", phase);
    filter.insert(
        "op_lease.lease_until_ms",
        doc! {"$gte": lease.lease_until_ms},
    );
    Ok(())
}

pub(in crate::store) fn read_renewed_lease(
    row: &Document,
    expected: &ActiveOpLease,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    let Some(raw) = row.get("op_lease").cloned() else {
        return Ok(None);
    };
    let persisted: ActiveOpLease = mongodb::bson::deserialize_from_bson(raw)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(persisted.renews(expected).then_some(persisted))
}

pub(in crate::store) fn agent_with_renewed_lease(
    agent: &Agent,
    persisted: &ActiveOpLease,
) -> Agent {
    let mut expected = agent.clone();
    expected.hydrate_operation_lease(Some(persisted.clone()));
    expected
}

pub(super) fn dispatch_custody_filter(
    agent: &Agent,
    lease: &ActiveOpLease,
) -> Result<Document, SandboxStoreError> {
    let revision =
        signed(agent.revision, "Restart Agent revision").map_err(SandboxStoreError::Corrupt)?;
    let mut filter = doc! {
        "_id": agent.id.as_str(),
        "revision": revision,
        "status": "restarting",
        "owner": agent.owner.as_str(),
        "$expr": {"$and": [
            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    };
    extend_renews_filter(&mut filter, lease)?;
    Ok(filter)
}

pub(super) fn log_restart_admission(
    agent_id: &str,
    operation_id: &str,
    fresh: bool,
    wake_emitted: bool,
    started: Instant,
) {
    let elapsed_ms = started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
    tracing::info!(
        target: "agent_restart_trace",
        phase = "restart_admission",
        agent_hash = %sha256_hex(agent_id),
        operation_hash = %sha256_hex(operation_id),
        outcome = if fresh { "admitted" } else { "replayed" },
        wake_emitted,
        elapsed_ms,
        monotonic_us = monotonic_us(),
        "Agent Restart durable admission completed"
    );
}

pub(in crate::store) fn log_restart_claim(
    agent_id: &str,
    incumbent: &ActiveOpLease,
    claimed: &ActiveOpLease,
    now_ms: i64,
    claim_mode: &'static str,
) {
    tracing::info!(
        target: "agent_restart_trace",
        phase = "restart_claim",
        agent_hash = %sha256_hex(agent_id),
        operation_hash = %sha256_hex(&claimed.op_id),
        claim_mode,
        originating_fence = claimed.originating_fence(),
        old_fence = incumbent.op_fence,
        write_fence = claimed.op_fence,
        old_confirmed_expiry_ms = incumbent.lease_until_ms,
        new_confirmed_expiry_ms = claimed.lease_until_ms,
        remaining_deadline_ms = claimed.deadline_at_ms.saturating_sub(now_ms),
        monotonic_us = monotonic_us(),
        "Agent Restart custody claimed"
    );
}

impl MongoSandboxStore {
    /// Observe the current durably confirmed Restart lease and MongoDB server
    /// clock in one majority read so the worker can register live lease renewal.
    pub(crate) async fn scoped_restart_custody_snapshot(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<Option<(ActiveOpLease, i64)>, SandboxStoreError> {
        let mut filter = doc! {
            "_id": agent.id.as_str(),
            "owner": agent.owner.as_str(),
            "status": "restarting",
            "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
        };
        extend_renews_filter(&mut filter, lease)?;
        let mut rows = self
            .agents
            .aggregate([
                doc! {"$match": filter},
                doc! {"$project": {"_id": 0, "op_lease": 1, "now_ms": {"$toLong": "$$NOW"}}},
            ])
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let Some(row) = rows
            .try_next()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let now_ms = row
            .get_i64("now_ms")
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let Some(persisted) = read_renewed_lease(&row, lease)? else {
            return Ok(None);
        };
        Ok(Some((persisted, now_ms)))
    }

    pub(crate) async fn scoped_restart_source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        let mut filter = doc! {
            "_id": agent.id.as_str(),
            "owner": agent.owner.as_str(),
            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
            "status": "restarting",
        };
        extend_renews_filter(&mut filter, lease)?;
        let row = self
            .agents
            .find_one(filter)
            .projection(doc! {
                (ACTIVE_RESTART_FIELD): 1,
                (RESTART_PREDECESSOR_FIELD): 1,
                "op_lease": 1,
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)?;
        let persisted = read_renewed_lease(&row, lease)?.ok_or(SandboxStoreError::Conflict)?;
        let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(
            row.get(ACTIVE_RESTART_FIELD)
                .ok_or(SandboxStoreError::Conflict)?
                .clone(),
        )
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        qualified_restart_source(&row, agent, &persisted, &acceptance)
            .cloned()
            .ok_or(SandboxStoreError::Conflict)
    }
}

pub(in crate::store) fn qualified_restart_source<'acceptance>(
    row: &Document,
    agent: &Agent,
    lease: &ActiveOpLease,
    acceptance: &'acceptance AgentRestartAcceptance,
) -> Option<&'acceptance AgentRestartSource> {
    let source = acceptance.source.as_ref()?;
    let stop = &source.stop;
    let originating_fence = lease.originating_fence();
    (agent.status == AgentStatus::Restarting
        && lease.op_kind == MajorOpKind::RestartAgent
        && lease.op_fence >= originating_fence
        && !acceptance.operation_id.is_empty()
        && acceptance.operation_id == lease.op_id
        && acceptance.agent_id == agent.id
        && acceptance.worktree_id == agent.worktree_id
        && acceptance.revision > 0
        && acceptance.revision <= agent.revision
        && acceptance.next_incarnation > 1
        && agent
            .conversation
            .runtime_generation
            .and_then(|generation| generation.checked_add(1))
            == Some(acceptance.next_incarnation)
        && !source.conversation_id.trim().is_empty()
        && agent.conversation.conversation_id.as_deref() == Some(source.conversation_id.as_str())
        && stop.agent_id == agent.id
        && stop.workspace_id == agent.workspace_id
        && stop.runtime.sandbox_id == agent.sandbox_id
        && source.qualified_runtime.as_ref().is_none_or(|runtime| {
            runtime.sandbox_id == stop.runtime.sandbox_id
                && runtime.home_identity == stop.runtime.home_identity
                && runtime.generation > stop.runtime.generation
                && !runtime.boot_id.is_empty()
                && runtime.boot_id != stop.runtime.boot_id
        })
        && !stop.operation_id.is_empty()
        && stop.operation_id == acceptance.predecessor_stop_operation
        && stop.originating_fence > 0
        && stop.originating_fence < originating_fence
        && matches_restart_predecessor(row, acceptance))
    .then_some(source)
}
