//! Durable disposition of a bound-runtime read after receiver cancellation.
use super::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use super::agent_ownership::FenceError;
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use super::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use layer2_core::agent_ownership::{
    bounded, OwnershipError, OwnershipFailure, OwnershipStore, OwnershipToken,
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease, store::SandboxStoreError, Agent, RuntimeBinding,
};
use layer2_core::AgentId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::ClientSession;

mod claim;
mod confirm;
pub(super) use confirm::confirm;
pub(super) mod recovery;
mod retained;
pub(super) use claim::{for_claim, ClaimPark};
pub(crate) use recovery::command;
pub(super) use retained::{
    connection, for_recovery, log_retained_park, marker_custody, MarkerCustody, RetainedClaim,
    RetainedRefusal,
};

pub(super) const FIELD: &str = "runtime_inspection_park_v1";
pub(super) const CLAIM_PROOF: &str = "runtime_inspection_claim_v1";
const PARENT: &str = "__inspection_park_parent";

impl MongoSandboxStore {
    pub(crate) fn with_agent_inspection_parking(mut self, enabled: bool) -> Self {
        self.agent_inspection_parking = enabled;
        self
    }
}

pub(super) fn has_marker(row: &Document) -> bool {
    row.contains_key(FIELD)
}

pub(super) fn filter(store: &MongoSandboxStore, matching: bool) -> Vec<Document> {
    if !store.agent_inspection_parking {
        return vec![];
    }
    let marker = format!("${FIELD}");
    let same_parent = doc! {"$and": [
        {"$eq": ["$owner", "$$owner"]},
        {"$eq": ["$record.runtime", "$$binding"]},
    ]};
    let active = doc! {"$and": [
        {"$eq": [format!("{marker}.version"), 1_i64]},
        {"$eq": [{"$type": format!("{marker}.id")}, "string"]},
        {"$or": [numbered_custody(&marker), retained::custody(&marker)]},
        {"$ne": [format!("{marker}.retry"), true]},
        {"$ne": [format!("{marker}.inspection_confirmed"), true]},
        {"$or": [
            {"$ne": [{"$type": format!("{marker}.probe_at")}, "date"]},
            {"$gt": [format!("{marker}.probe_at"), "$$NOW"]},
        ]},
    ]};
    let parked = doc! {"$gt": [{"$size": format!("${PARENT}")}, 0]};
    vec![
        doc! {"$lookup": {
            "from": store.sandboxes.name(), "localField": "record.sandbox_id", "foreignField": "_id",
            "let": {"active": active, "owner": "$owner", "binding": format!("{marker}.binding")},
            "pipeline": [
                {"$match": {"$expr": {"$and": ["$$active", same_parent]}}},
                {"$project": {"_id": 1}}
            ],
            "as": PARENT,
        }},
        doc! {"$match": {"$expr": if matching { parked } else {doc! {"$not": [parked]}}}},
        doc! {"$unset": PARENT},
    ]
}

/// Aggregation custody of a retained park on the Agent row being matched.
pub(super) fn retained_custody() -> Document {
    retained::custody(&format!("${FIELD}"))
}

/// Aggregation custody of a numbered park: the exact operation lease that observed it.
fn numbered_custody(marker: &str) -> Document {
    doc! {"$and": [
        {"$eq": [{"$type": format!("{marker}.operation")}, "string"]},
        {"$eq": [format!("{marker}.operation"), "$op_lease.op_id"]},
        {"$eq": [format!("{marker}.fence"), "$op_lease.op_fence"]},
    ]}
}

pub(super) async fn parked(
    store: &MongoSandboxStore,
    id: &AgentId,
) -> Result<bool, SandboxStoreError> {
    if !store.agent_inspection_parking {
        return Ok(false);
    }
    let mut query = vec![doc! {"$match": {"_id": id.as_str(), FIELD: {"$exists": true}}}];
    query.extend(filter(store, true));
    query.push(doc! {"$project": {"_id": 1}});
    let mut cursor = store.agents.aggregate(query).await.map_err(unavailable)?;
    cursor.advance().await.map_err(unavailable)
}

pub(super) async fn park(
    store: &MongoSandboxStore,
    owner: &OwnershipToken,
    claimed: &Agent,
    lease: &ActiveOpLease,
    binding: &RuntimeBinding,
    failure: OwnershipFailure,
) -> Result<bool, SandboxStoreError> {
    if !store.agent_inspection_parking || owner.agent_id != claimed.id {
        return Ok(false);
    }
    let Some(ownership) = &store.agent_ownership else {
        return Ok(false);
    };
    if lease.owner_member != owner.instance_id || lease.op_id.is_empty() || lease.op_fence == 0 {
        return Ok(false);
    }
    let signed = |value, field| signed(value, field).map_err(SandboxStoreError::Corrupt);
    let revision = signed(claimed.revision, "Agent revision")?;
    let epoch = signed(owner.epoch, "owner epoch")?;
    let agent_filter = doc! {
        "_id": claimed.id.as_str(), "owner": claimed.owner.as_str(), "revision": revision,
        "record.revision": revision, "record.sandbox_id": claimed.sandbox_id.as_str(),
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_fence": signed(lease.op_fence, "Agent operation fence")?,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "op_lease.phase": mongodb::bson::serialize_to_bson(&lease.phase).map_err(unavailable)?,
        "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
    };
    let marker = doc! {
        "version": 1_i64, "revision": revision, "operation": &lease.op_id,
        "fence": signed(lease.op_fence, "Agent operation fence")?, "epoch": epoch,
        "originating_fence": signed(lease.originating_fence(), "Agent originating fence")?,
        "phase": failure.phase.as_str(), "reason": failure.reason.as_str(),
        "http_status": failure.http_status.map(i32::from),
    };
    let result = bounded(async {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let (mut session, admission) = store
                .open_admitted_session(
                    Some(owner.instance_id.as_str()),
                    store_deadline(),
                    "inspection_park",
                )
                .await
                .map_err(|error| match error {
                    AdmittedOpenError::Timeout => OwnershipError::Unavailable(
                        "member write admission deadline exceeded".into(),
                    ),
                    AdmittedOpenError::Driver(error) => ownership_unavailable(error),
                })?;
            let step = with_member_permit(admission, async {
                start_transaction(&mut session)
                    .await
                    .map_err(ownership_unavailable)?;
                let settlement = async {
                    ownership
                        .fence_transaction_typed(owner, &mut session)
                        .await?;
                    block_work(
                        store,
                        claimed,
                        binding,
                        &agent_filter,
                        &marker,
                        &mut session,
                    )
                    .await
                }
                .await;
                match settlement {
                    Ok(Some(id)) => match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => Ok(Some(Ok(Some(id)))),
                        CommitOutcome::Retry(_) => Ok(None),
                        CommitOutcome::Unknown(error) => {
                            Ok(Some(Err((id, error, session.operation_time()))))
                        }
                        CommitOutcome::Failed(error) => Err(ownership_unavailable(error)),
                    },
                    outcome => {
                        session
                            .abort_guarded()
                            .await
                            .map_err(ownership_unavailable)?;
                        match outcome {
                            Ok(None) | Err(FenceError::Domain(SandboxStoreError::Conflict)) => {
                                Ok(Some(Ok(None)))
                            }
                            Err(FenceError::Driver(ref error)) if is_transient(error) => Ok(None),
                            Ok(Some(_)) => unreachable!(),
                            Err(error) => Err(ownership_unavailable(error.into_store())),
                        }
                    }
                }
            })
            .await?;
            match step {
                None => continue,
                Some(Ok(done)) => return Ok(done),
                Some(Err((id, error, operation_time))) => {
                    let mut exact = agent_filter.clone();
                    exact.insert(format!("{FIELD}.id"), &id);
                    let matches = cma_kit_mongo::guarded::read_after_unknown_commit(
                        &store.client,
                        &store.agents,
                        operation_time,
                        exact,
                        std::time::Duration::from_millis(
                            layer2_core::agent_ownership::STORE_DEADLINE_MS,
                        ),
                    )
                    .await
                    .map_err(ownership_unavailable)?
                    .is_some();
                    return match ownership.check(owner).await {
                        Err(OwnershipError::Stale) => Ok(None),
                        Err(error) => Err(error),
                        Ok(()) if matches => Ok(Some(id)),
                        Ok(()) => Err(OwnershipError::Unavailable(format!(
                            "inspection park commit remained unknown: {error}"
                        ))),
                    };
                }
            }
        }
        Err(OwnershipError::Unavailable(
            "inspection park transaction did not settle".into(),
        ))
    })
    .await
    .map_err(unavailable)?;
    if let Some(id) = &result {
        tracing::warn!(
            agent_hash = %agent_hash(&claimed.id), epoch, park_id = %id,
            operation = ?lease.op_kind, phase = failure.phase.as_str(),
            reason = failure.reason.as_str(), http_status = failure.http_status,
            "Agent runtime inspection parked"
        );
    }
    Ok(result.is_some())
}

async fn block_work(
    store: &MongoSandboxStore,
    claimed: &Agent,
    binding: &RuntimeBinding,
    agent_filter: &Document,
    marker: &Document,
    session: &mut ClientSession,
) -> Result<Option<String>, FenceError> {
    let parent_filter = doc! {"_id": claimed.sandbox_id.as_str(), "owner": claimed.owner.as_str()};
    let Some(parent) = store
        .sandboxes
        .find_one(parent_filter.clone())
        .session(&mut *session)
        .await
        .map_err(FenceError::Driver)?
    else {
        return Ok(None);
    };
    let sandbox = super::sandboxes::read_sandbox(&parent).map_err(FenceError::Domain)?;
    if sandbox.runtime.as_ref() != Some(binding) {
        return Ok(None);
    }
    let parent_binding = parent
        .get_document("record")
        .and_then(|record| record.get_document("runtime"))
        .map_err(|error| FenceError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let mut marker = marker.clone();
    marker.insert("binding", parent_binding.clone());
    let Some(agent) = store
        .agents
        .find_one(agent_filter.clone())
        .projection(doc! {FIELD: 1, "op_lease": 1})
        .session(&mut *session)
        .await
        .map_err(FenceError::Driver)?
    else {
        return Ok(None);
    };
    let previous = prior_park(claimed.id.as_str(), &agent).map_err(FenceError::Domain)?;
    if let Some((previous, _)) = previous.as_ref().filter(|(previous, flags)| {
        !flags.retry_claimed
            && [
                "revision",
                "epoch",
                "operation",
                "fence",
                "originating_fence",
                "binding",
                "phase",
                "reason",
                "http_status",
            ]
            .iter()
            .all(|field| previous.get(field) == marker.get(field))
    }) {
        return previous
            .get_str("id")
            .map(|id| Some(id.to_owned()))
            .map_err(|_| {
                FenceError::Domain(SandboxStoreError::Corrupt(
                    "inspection park identity is missing".into(),
                ))
            });
    }
    let mut parent_filter = parent_filter;
    parent_filter.insert(
        "revision",
        parent.get("revision").cloned().unwrap_or(Bson::Null),
    );
    if store
        .sandboxes
        .update_one(
            parent_filter,
            doc! {"$inc": {"runtime_writer_claim_fence": 1_i64}},
        )
        .session(&mut *session)
        .await
        .map_err(FenceError::Driver)?
        .matched_count
        != 1
    {
        return Ok(None);
    }
    let generation = next_observation_generation(previous.as_ref().map(|(row, _)| *row))
        .map_err(FenceError::Domain)?;
    let lease = row_lease(&agent).map_err(FenceError::Domain)?;
    let id = observation_id(&claimed.id, &lease, generation).map_err(FenceError::Domain)?;
    marker.insert("generation", generation);
    marker.insert("id", &id);
    let had_probe = previous.is_some_and(|(prior, flags)| {
        (flags.probe_at.is_some() || flags.probe_spent)
            && ["operation", "originating_fence", "binding"]
                .iter()
                .all(|field| prior.get(field) == marker.get(field))
    });
    if had_probe {
        marker.insert("probe_spent", true);
    }
    let mut update = doc! {"$literal": marker.clone()};
    if !had_probe
        && matches!(
            marker.get_str("reason"),
            Ok("deadline" | "transport_unavailable")
        )
    {
        // A repeated failure after this probe stays parked for operator recovery.
        update = doc! {"$mergeObjects": [update, {"probe_at": {"$add": ["$$NOW", 5_000_i64]}}]};
    }
    let changed = store
        .agents
        .update_one(agent_filter.clone(), vec![doc! {"$set": {FIELD: update}}])
        .session(&mut *session)
        .await
        .map_err(FenceError::Driver)?;
    Ok((changed.matched_count == 1).then_some(id))
}

fn prior_park<'a>(
    agent_id: &str,
    row: &'a Document,
) -> Result<Option<(&'a Document, retained::RetainedFlags)>, SandboxStoreError> {
    let Some(value) = row.get(FIELD) else {
        return Ok(None);
    };
    let previous = value.as_document().ok_or_else(invalid_observation)?;
    let custody = marker_custody(agent_id, previous)?;
    Ok(Some((previous, custody.flags)))
}

fn next_observation_generation(previous: Option<&Document>) -> Result<i64, SandboxStoreError> {
    match previous.and_then(|row| row.get("generation")) {
        None => Ok(1),
        Some(Bson::Int64(value)) if *value > 0 => {
            value.checked_add(1).ok_or_else(invalid_observation)
        }
        _ => Err(invalid_observation()),
    }
}

fn row_lease(row: &Document) -> Result<ActiveOpLease, SandboxStoreError> {
    let lease = row
        .get_document("op_lease")
        .map_err(|_| invalid_observation())?;
    mongodb::bson::deserialize_from_document(lease.clone()).map_err(|_| invalid_observation())
}

fn observation_id(
    agent: &AgentId,
    lease: &ActiveOpLease,
    generation: i64,
) -> Result<String, SandboxStoreError> {
    observation_key(
        agent.as_str(),
        &lease.op_id,
        lease.originating_fence(),
        generation,
    )
}

fn observation_key(
    agent: &str,
    operation: &str,
    fence: u64,
    generation: i64,
) -> Result<String, SandboxStoreError> {
    if operation.is_empty() || fence == 0 || generation <= 0 {
        return Err(invalid_observation());
    }
    let key = DeterministicKeyTree::new(agent, operation, fence)
        .supervisor_operation_key(&format!("inspection-observation-{generation}"));
    // Preserve the operator command's UUID-shaped argument for existing and new markers.
    uuid::Uuid::parse_str(&key.as_str()[..32])
        .map(|id| id.to_string())
        .map_err(|_| invalid_observation())
}

fn invalid_observation() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid persisted Agent inspection observation".into())
}

fn agent_hash(agent: &AgentId) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(agent.as_str().as_bytes()))
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn ownership_unavailable(error: impl std::fmt::Display) -> OwnershipError {
    OwnershipError::Unavailable(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_refusal_rejects_corrupt_prior_park() {
        let key = observation_key("agt_fixture", "op_fixture", 1, 1).unwrap();
        let valid = doc! {
            "id": &key, "version": 1_i64, "operation": "op_fixture",
            "fence": 1_i64, "originating_fence": 1_i64, "generation": 1_i64,
            "binding": {"runtime_id": "fixture", "runtime_version": "fixture",
                "bound_at": "2026-01-01T00:00:00Z"},
        };
        assert!(prior_park("agt_fixture", &doc! {}).unwrap().is_none());
        let row = doc! {FIELD: &valid};
        let (previous, flags) = prior_park("agt_fixture", &row).unwrap().unwrap();
        assert_eq!(previous, &valid);
        assert!(!flags.retry_claimed);

        let mut mistyped_flags = valid;
        mistyped_flags.insert("retry_claimed", "false");
        for value in [
            Bson::String("invalid park".into()),
            Bson::Document(mistyped_flags),
        ] {
            let row = doc! {FIELD: value};
            assert!(matches!(
                prior_park("agt_fixture", &row),
                Err(SandboxStoreError::Corrupt(_))
            ));
        }
    }

    #[test]
    fn inspection_observation_replays_and_a_successor_has_a_distinct_key() {
        let old = observation_key("agent", "startup", 1, 1).unwrap();
        assert!(uuid::Uuid::parse_str(&old).is_ok());
        assert_eq!(observation_key("agent", "startup", 1, 1).unwrap(), old);
        assert_ne!(observation_key("agent", "startup", 1, 2).unwrap(), old);
        assert_ne!(observation_key("agent", "control", 2, 1).unwrap(), old);
        assert_eq!(
            next_observation_generation(Some(&doc! {"id": old})).unwrap(),
            1
        );
        assert_eq!(
            next_observation_generation(Some(&doc! {"generation": 1_i64})).unwrap(),
            2
        );
        assert!(next_observation_generation(Some(&doc! {"generation": i64::MAX})).is_err());
    }
}
