//! Page the Agents whose pending skill a member may claim.
use std::{collections::BTreeSet, time::SystemTime};

use futures_util::TryStreamExt as _;
use layer2_core::{
    agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION},
    rfc3339_at,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{SandboxStoreError, MAX_PAGE_SIZE},
    },
    sandbox_shard_id, AgentId, SandboxId,
};
use mongodb::bson::{deserialize_from_document, doc, Bson, Document};

use super::{
    rules::{
        due_read, due_row, lease_must_read, member_accepted, page_full, skill_due_guard,
        ClaimMember, DueRead, DueRow,
    },
    unavailable,
};
use crate::{create_rollback::STARTUP_UNCLAIMED, CoreStore};

/// Whether this process may ask for skills as a member of the scope.
// formal: core — Accept only a named member of the present protocol that this process is. | Work scope and Rust strings | A name of white space counts as blank. | agent_worker_store::skill_claim::rules::member_accepted
pub fn skill_scope_accepted(scope: &WorkScope<'_>, local: Option<&str>) -> bool {
    let asks = ClaimMember {
        protocol: scope.protocol,
        member: scope.member_instance_id,
        blank: scope.member_instance_id.trim().is_empty(),
        local,
    };
    member_accepted(&asks, PROTOCOL_VERSION, STARTUP_UNCLAIMED)
}

// Select the last installation, which is the one AgentWorkState may claim.
// Filter the shard, receiver holds and claim expiry before the page limit.
// formal: core — Select ready Agents with a last pending installation, no stop or cleanup and available custody at both clocks. | BSON and MongoDB server clock | The atomic query preserves the signed settled-lease and installation-origin predicates. The claim repeats it for its one candidate. | agent_worker_store::skill_claim::rules::skill_due_guard
pub fn due_filter(scope: &WorkScope<'_>, now: &str) -> Document {
    let fields = skill_due_guard(now);
    let as_date = |field: &str| {
        doc! {"$convert": {
            "input": field, "to": "date", "onError": Bson::Null, "onNull": Bson::Null,
        }}
    };
    let ready = as_date(fields.ready_source);
    let expiry = as_date(fields.lease_source);
    let matching_settlement = doc! {"$and": [
        {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
        {"$ne": ["$op_lease.op_id", ""]},
        {"$eq": [{"$type": "$agent_settled_operation"}, "object"]},
        {"$eq": ["$agent_settled_operation.operation_id", "$op_lease.op_id"]},
        {"$in": [{"$type": "$agent_settled_operation.op_fence"}, ["int", "long"]]},
        {"$eq": ["$agent_settled_operation.op_fence", "$op_lease.op_fence"]},
    ]};
    let settled_lease = doc! {"$and": [
        {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
        {"$gt": ["$op_lease.op_fence", 0]},
        {"$or": [
            {"$eq": [{"$size": {"$objectToArray": "$op_lease"}}, 1]},
            matching_settlement,
        ]},
    ]};
    let available_custody = doc! {"$or": [
        {"$in": [{"$type": "$op_lease"}, ["missing", "null"]]},
        {"$cond": [
            {"$eq": [{"$type": "$op_lease"}, "object"]},
            settled_lease,
            false,
        ]},
    ]};
    let skills = fields.skill_source;
    let pending_skill = doc! {"$let": {
        "vars": {"skill": {"$cond": [
            {"$isArray": skills}, {"$arrayElemAt": [skills, fields.skill_index]}, Bson::Null,
        ]}},
        "in": {"$and": [
            {"$eq": ["$$skill.status", fields.skill_status]},
            {"$eq": [{"$type": "$$skill.origin.operation_id"}, "string"]},
            {"$ne": ["$$skill.origin.operation_id", ""]},
            {"$in": [{"$type": "$$skill.origin.originating_fence"}, ["int", "long"]]},
            {"$gt": ["$$skill.origin.originating_fence", 0]},
        ]},
    }};
    let mut filter = doc! {
        "shard_id": {"$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
        "status": fields.agent_status,
        "record.requested_stop_reason": Bson::Null,
        "work_ready_at": {"$lte": fields.submit_at},
    };
    for field in fields.absent {
        filter.insert(field, doc! {"$exists": false});
    }
    filter.insert(
        "$expr",
        doc! {"$and": [
                {"$eq": [{"$type": "$status"}, "string"]},
                available_custody,
                {"$ne": [ready.clone(), Bson::Null]},
                {"$lte": [ready, "$$NOW"]},
                {"$or": [
                    {"$in": [{"$type": "$work_lease_expires_at"}, ["missing", "null"]]},
                    {"$and": [{"$ne": [expiry.clone(), Bson::Null]}, {"$lte": [expiry, "$$NOW"]}]},
                ]},
                pending_skill,
        ]},
    );
    filter
}

/// One page of due skills, in the order in which they became ready.
// formal: core — Refuse a wrong page size, read nothing for another member, and skip every row outside the scope. | MongoDB cursor and BSON | The held Agents are left out before the limit, and a row without its IDs is skipped. Also decided by agent_worker_store::skill_claim::rules::lease_must_read, agent_worker_store::skill_claim::rules::due_row, agent_worker_store::skill_claim::rules::page_full. | agent_worker_store::skill_claim::rules::due_read
pub async fn due_skills(
    core: &CoreStore,
    scope: &WorkScope<'_>,
    local: Option<&str>,
    now: SystemTime,
    limit: u16,
    holds: &BTreeSet<AgentId>,
) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
    let accepted = skill_scope_accepted(scope, local);
    match due_read(limit, MAX_PAGE_SIZE, accepted, scope.buckets.len()) {
        DueRead::InvalidPage => return Err(SandboxStoreError::InvalidPage),
        DueRead::Nothing => return Ok(Vec::new()),
        DueRead::Rows => {}
    }
    let mut filter = due_filter(scope, &rfc3339_at(now));
    filter.insert(
        "_id",
        doc! {"$nin": holds.iter().map(AgentId::as_str).collect::<Vec<_>>()},
    );
    let mut rows = core
        .agents()
        .find(filter)
        .sort(doc! {"work_ready_at": 1, "_id": 1})
        .projection(doc! {"_id": 1, "sandbox_id": 1, "shard_id": 1, "op_lease": 1})
        .batch_size(u32::from(limit))
        .await
        .map_err(unavailable)?;
    let mut candidates = Vec::new();
    while let Some(row) = rows.try_next().await.map_err(unavailable)? {
        let (Ok(id), Ok(sandbox)) = (row.get_str("_id"), row.get_str("sandbox_id")) else {
            continue;
        };
        let shard = sandbox_shard_id(sandbox);
        let lease = match row.get_document("op_lease") {
            Ok(lease) if lease_must_read(lease.len()) => {
                Some(deserialize_from_document::<ActiveOpLease>(lease.clone()).is_ok())
            }
            _ => None,
        };
        let found = DueRow {
            agent: id.as_bytes(),
            sandbox: sandbox.as_bytes(),
            stored_shard: row.get("shard_id").into(),
            shard,
            served: scope.buckets.contains(&shard),
            lease,
        };
        if !due_row(&found) {
            continue;
        }
        candidates.push(ScopedCandidate {
            id: AgentId(id.to_owned()),
            sandbox_id: SandboxId(sandbox.to_owned()),
            shard_id: shard,
            placement_revision: scope.placement_revision,
        });
        if page_full(candidates.len(), limit) {
            break;
        }
    }
    Ok(candidates)
}
