use std::collections::BTreeSet;
use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, GuardedWriteError};
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{
    execution_authority, ScopedCandidate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::Agent;
use layer2_core::{rfc3339_at, sandbox_shard_id, AgentId, SandboxId};
use mongodb::bson::{doc, Bson, DateTime, Document};
use mongodb::ClientSession;

use crate::store::{
    agent_capacity_recovery::source::envelope_filter,
    agent_log_integrity::{carry_integrity_for_revision, TransactionLogError},
    agent_log_segments::{active_proof, ordinary},
    agent_ownership::admission::{store_deadline, AdmittedOpenError},
    agents::{self, agent_replacement_fields},
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
        TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::{with_member_permit, GuardedTerminal as _},
    work_publication::{self, FenceError},
};

fn valid_scope(store: &MongoSandboxStore, scope: &WorkScope<'_>) -> bool {
    scope.protocol == PROTOCOL_VERSION
        && !scope.member_instance_id.trim().is_empty()
        && scope.member_instance_id != agents::STARTUP_UNCLAIMED
        && store
            .agent_manager_instance()
            .is_none_or(|local| local == scope.member_instance_id)
}

// Select the last installation, which is the one AgentWorkState may claim.
// Filter the shard, receiver holds and claim expiry before the page limit.
fn due_filter(scope: &WorkScope<'_>, now: &str) -> Document {
    let as_date = |field: &str| {
        doc! {"$convert": {
            "input": field, "to": "date", "onError": Bson::Null, "onNull": Bson::Null,
        }}
    };
    let ready = as_date("$work_ready_at");
    let expiry = as_date("$work_lease_expires_at");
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
    let skills = "$record.work.live_skills";
    let pending_skill = doc! {"$let": {
        "vars": {"skill": {"$cond": [
            {"$isArray": skills}, {"$arrayElemAt": [skills, -1]}, Bson::Null,
        ]}},
        "in": {"$and": [
            {"$eq": ["$$skill.status", "pending"]},
            {"$eq": [{"$type": "$$skill.origin.operation_id"}, "string"]},
            {"$ne": ["$$skill.origin.operation_id", ""]},
            {"$in": [{"$type": "$$skill.origin.originating_fence"}, ["int", "long"]]},
            {"$gt": ["$$skill.origin.originating_fence", 0]},
        ]},
    }};
    doc! {
        "shard_id": {"$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
        "status": "ready",
        "record.requested_stop_reason": Bson::Null,
        "work_ready_at": {"$lte": now},
        "owned_workspace_cleanup_admission_v1": {"$exists": false},
        "channel_reuse_cleanup_execution": {"$exists": false},
        "$expr": {"$and": [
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
    }
}

pub(super) async fn due(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    limit: u16,
    holds: &BTreeSet<AgentId>,
) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
    if !(1..=MAX_PAGE_SIZE).contains(&limit) {
        return Err(SandboxStoreError::InvalidPage);
    }
    if !valid_scope(store, scope) || scope.buckets.is_empty() {
        return Ok(Vec::new());
    }
    let mut filter = due_filter(scope, &rfc3339_at(now));
    filter.insert(
        "_id",
        doc! {"$nin": holds.iter().map(AgentId::as_str).collect::<Vec<_>>()},
    );
    let mut rows = store
        .agents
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
        if id.is_empty()
            || sandbox.is_empty()
            || !scope.buckets.contains(&shard)
            || !matches!(row.get("shard_id"),
                Some(Bson::Int32(value)) if *value == i32::from(shard))
                && !matches!(row.get("shard_id"),
                    Some(Bson::Int64(value)) if *value == i64::from(shard))
        {
            continue;
        }
        if row.get_document("op_lease").is_ok_and(|lease| {
            lease.len() > 1
                && mongodb::bson::deserialize_from_document::<ActiveOpLease>(lease.clone()).is_err()
        }) {
            continue;
        }
        candidates.push(ScopedCandidate {
            id: AgentId(id.to_owned()),
            sandbox_id: SandboxId(sandbox.to_owned()),
            shard_id: shard,
            placement_revision: scope.placement_revision,
        });
        if candidates.len() == usize::from(limit) {
            break;
        }
    }
    Ok(candidates)
}

pub(super) async fn claim(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: SystemTime,
    lease_duration: Duration,
) -> Result<Option<Agent>, SandboxStoreError> {
    if !valid_scope(store, scope) || !scope.accepts(candidate) || lease_duration.as_secs() == 0 {
        return Ok(None);
    }
    let authority = execution_authority().filter(|authority| {
        let token = &authority.token;
        authority.is_current()
            && token.instance_id == scope.member_instance_id
            && token.protocol == scope.protocol
            && token.agent_id == candidate.id
            && authority.placement_target().is_some_and(|target| {
                target.agent_id == candidate.id && target.sandbox_id == candidate.sandbox_id
            })
    });
    if store.agent_ownership.is_some() && authority.is_none() {
        return Ok(None);
    }
    let epoch = store
        .agent_ownership
        .as_ref()
        .and(authority.as_ref())
        .map(|authority| authority.token.epoch);
    let member = authority
        .as_ref()
        .map(|authority| authority.token.instance_id.as_str());
    let now = rfc3339_at(now);
    for attempt in 0..TRANSACTION_ATTEMPTS {
        crate::store::contention::backoff(attempt).await;
        let (mut session, admission) = store
            .open_admitted_session(member, store_deadline(), "skill_claim")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => SandboxStoreError::Unavailable(
                    "member write admission deadline exceeded".into(),
                ),
                AdmittedOpenError::Driver(error) => unavailable(error),
            })?;
        let outcome = with_member_permit(admission, async {
            match start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) if is_transient(&error) => return Ok(None),
                Err(error) => return Err(unavailable(error)),
            }
            match claim_transaction(
                store,
                scope,
                candidate,
                &now,
                lease_duration,
                epoch,
                &mut session,
            )
            .await
            {
                Ok(Some(agent)) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Ok(Some(Some(agent))),
                    CommitOutcome::Retry(_) => Ok(None),
                    CommitOutcome::Failed(error) | CommitOutcome::Unknown(error) => {
                        Err(unavailable(error))
                    }
                },
                outcome => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    match outcome {
                        Ok(None) => Ok(Some(None)),
                        Err(FenceError::Driver(error)) if is_transient(&error) => Ok(None),
                        Err(FenceError::Driver(error)) => Err(unavailable(error)),
                        Err(FenceError::Domain(SandboxStoreError::Conflict)) => Ok(Some(None)),
                        Err(FenceError::Domain(error)) => Err(error),
                        Ok(Some(_)) => unreachable!("successful claims commit"),
                    }
                }
            }
        })
        .await?;
        if let Some(claimed) = outcome {
            return Ok(claimed);
        }
    }
    Err(SandboxStoreError::Conflict)
}

async fn claim_transaction(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<AgentId>,
    now: &str,
    lease_duration: Duration,
    epoch: Option<u64>,
    session: &mut ClientSession,
) -> Result<Option<Agent>, FenceError> {
    let mut predicate = due_filter(scope, now);
    predicate.insert("sandbox_id", candidate.sandbox_id.as_str());
    predicate.insert("shard_id", i32::from(candidate.shard_id));
    predicate.insert("_id", candidate.id.as_str());
    let mut cursor = store
        .agents
        .aggregate([
            doc! {"$match": &predicate},
            doc! {"$set": {"skill_claim_time": "$$NOW"}},
        ])
        .session(&mut *session)
        .await?;
    let Some(row): Option<Document> = cursor.stream(&mut *session).try_next().await? else {
        return Ok(None);
    };
    let current = agents::read_agent(&row)?;
    if current.id != candidate.id
        || current.sandbox_id != candidate.sandbox_id
        || current.operation_lease().is_some()
        || !current.work.skill_is_due(now)
    {
        return Ok(None);
    }
    let server_time = row
        .get_datetime("skill_claim_time")
        .map_err(corrupt)?
        .timestamp_millis();
    let expiry_ms = i64::try_from(lease_duration.as_millis())
        .ok()
        .and_then(|duration| server_time.checked_add(duration))
        .ok_or(SandboxStoreError::Conflict)?;
    let expiry = DateTime::from_millis(expiry_ms);
    let mut next = current.clone();
    next.work
        .claim_skill(
            scope.member_instance_id.to_owned(),
            now,
            rfc3339_at(expiry.to_system_time()),
        )
        .map_err(corrupt)?;
    next.revision = current
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;

    if !crate::store::agent_worker_transaction::fence_startup_receiver(
        store,
        &current.id,
        scope.member_instance_id,
        epoch,
        session,
    )
    .await
    .map_err(guard_error)?
    {
        return Ok(None);
    }
    work_publication::fence_transaction(store, session).await?;
    // Share the parent write with retirement so an old snapshot cannot begin
    // a receiver effect after the Sandbox has been sealed.
    let sandbox_id = current.sandbox_id.as_str();
    let parent = work_publication::sandbox(
        doc! {
            "_id": sandbox_id,
            "owner": current.owner.as_str(),
            "status": "active",
            "document_schema_version": crate::store::work_schema::versions(),
            "retirement_seal": {"$exists": false},
            "native_retirement_action_v1": {"$exists": false},
            "record.lifecycle.checkpoint_capture": Bson::Null,
        },
        sandbox_id,
    )?;
    if store
        .sandboxes
        .update_one(parent, doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}})
        .session(&mut *session)
        .await?
        .matched_count
        != 1
    {
        return Ok(None);
    }

    if let Some((head, _)) = ordinary::source(store.logs(), &current, &row, session)
        .await
        .map_err(log_error)?
    {
        active_proof::carry_claim(store.logs(), &head, &current, &next, session)
            .await
            .map_err(log_error)?;
    }
    let mut fields = agent_replacement_fields(&next)?;
    store.agent_work_owner_fields(&current.id, &mut fields)?;
    carry_integrity_for_revision(&row, &current, &next, &mut fields)?;
    let envelope = envelope_filter(&current, &row)?;
    let expiry = next
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let expiry_ms = layer2_core::seconds_from_rfc3339(&expiry.expires_at)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1000))
        .ok_or(SandboxStoreError::Conflict)?;
    let fence = current.operation_fence();
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        (fence != 0).then_some(fence),
        "ready",
        doc! {"$and": [
            envelope, predicate, {"$expr": {"$gt": [DateTime::from_millis(expiry_ms), "$$NOW"]}},
        ]},
    )
    .map_err(guard_error)?;
    let result = store
        .agents
        .update_one(filter, doc! {"$set": fields})
        .session(session)
        .await?;
    Ok((result.matched_count == 1).then_some(next))
}

fn guard_error(error: GuardedWriteError) -> FenceError {
    match error {
        GuardedWriteError::Mongo(error) => error.into(),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail).into(),
    }
}

fn log_error(error: TransactionLogError) -> FenceError {
    match error {
        TransactionLogError::Driver(error) => error.into(),
        TransactionLogError::Domain(error) => error.into(),
    }
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
