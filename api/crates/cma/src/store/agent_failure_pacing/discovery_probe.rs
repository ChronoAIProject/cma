//! Bounded indexed pre-probes that narrow Agent work discovery to active arms and filters.
use super::discovery::{acquisition_cooldown, startup_candidate};
use super::*;
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{AgentWorkDiscovery, StartupWorkFilter};
use layer2_core::{AgentId, SandboxId};
use mongodb::options::Hint;

pub(super) const DUE_WORK_INDEX: &str = "agents_due_work";
pub(super) const PACED_WORK_INDEX: &str = "agents_paced_work";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::store) struct DiscoveryScope {
    pub ordinary: bool,
    pub paced: bool,
    pub inspection_park: bool,
    pub ownership_hints: bool,
}

impl DiscoveryScope {
    pub(in crate::store) fn all(store: &MongoSandboxStore) -> Self {
        Self {
            ordinary: true,
            paced: true,
            inspection_park: store.agent_inspection_parking,
            ownership_hints: store.ownership_retry_hints_active(),
        }
    }

    pub(in crate::store) fn is_empty(self) -> bool {
        !self.ordinary && !self.paced
    }
}

/// Pin the outer discovery scan to the exact matching work index so MongoDB's
/// planner never falls back to `_id_` ordering or multi-index enumeration.
pub(in crate::store) fn pipeline_hint(scope: DiscoveryScope) -> Option<Hint> {
    if scope.ordinary {
        Some(Hint::Name(DUE_WORK_INDEX.into()))
    } else if scope.paced {
        Some(Hint::Name(PACED_WORK_INDEX.into()))
    } else {
        None
    }
}

pub(super) fn pacing_latest(now: &str) -> String {
    layer2_core::seconds_from_rfc3339(now)
        .map(|seconds| {
            layer2_core::rfc3339_at(
                SystemTime::UNIX_EPOCH + Duration::from_secs(seconds.saturating_add(MAX_DELAY)),
            )
        })
        .unwrap_or_else(|| now.to_owned())
}

fn probe_base(now: &str, include_claimed: bool) -> Document {
    let mut filter = doc! {
        "document_schema_version": {"$in": [1_i64, 2_i64]},
        "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
    };
    if !include_claimed {
        filter.insert(
            "$or",
            vec![
                doc! {"work_lease_expires_at": Bson::Null},
                doc! {"work_lease_expires_at": {"$lte": now}},
            ],
        );
    }
    filter
}

pub(super) fn ordinary_probe_filter(now: &str, include_claimed: bool) -> Document {
    let mut filter = probe_base(now, include_claimed);
    filter.insert("work_ready_at", doc! {"$lte": now});
    filter
}

pub(super) fn paced_probe_filter(now: &str, latest: &str, include_claimed: bool) -> Document {
    let mut filter = probe_base(now, include_claimed);
    filter.insert(
        format!("{FIELD}.until"),
        doc! {"$exists": true, "$gt": now, "$lte": latest},
    );
    filter
}

pub(super) fn marker_probe_filter(field: &str) -> Document {
    doc! {
        "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
        field: {"$exists": true},
    }
}

async fn exists(
    collection: &mongodb::Collection<Document>,
    filter: Document,
    index: &str,
) -> Result<bool, SandboxStoreError> {
    collection
        .find_one(filter)
        .hint(Hint::Name(index.into()))
        .projection(doc! {"_id": 1})
        .await
        .map(|row| row.is_some())
        .map_err(unavailable)
}

async fn optional_marker_exists(
    enabled: bool,
    collection: &mongodb::Collection<Document>,
    field: &str,
) -> Result<bool, SandboxStoreError> {
    if !enabled {
        return Ok(false);
    }
    exists(collection, marker_probe_filter(field), DUE_WORK_INDEX).await
}

/// Probe the indexed candidate arms first, then advisory marker presence only
/// when at least one due or paced arm exists. Claims and preflight still
/// revalidate the exact document atomically if a marker is written concurrently.
pub(in crate::store) async fn probe_scope(
    store: &MongoSandboxStore,
    now: &str,
    include_claimed: bool,
) -> Result<DiscoveryScope, SandboxStoreError> {
    let latest = pacing_latest(now);
    let (ordinary, paced) = tokio::try_join!(
        exists(
            &store.agents,
            ordinary_probe_filter(now, include_claimed),
            DUE_WORK_INDEX,
        ),
        exists(
            &store.agents,
            paced_probe_filter(now, &latest, include_claimed),
            PACED_WORK_INDEX,
        ),
    )?;
    if !ordinary && !paced {
        return Ok(DiscoveryScope {
            ordinary: false,
            paced: false,
            inspection_park: false,
            ownership_hints: false,
        });
    }
    let (inspection_park, ownership_hints) = tokio::try_join!(
        optional_marker_exists(
            store.agent_inspection_parking,
            &store.agents,
            crate::store::agent_inspection_park::FIELD,
        ),
        optional_marker_exists(
            store.ownership_retry_hints_active(),
            &store.agents,
            super::ownership::FIELD,
        ),
    )?;
    Ok(DiscoveryScope {
        ordinary,
        paced,
        inspection_park,
        ownership_hints,
    })
}

pub(super) fn startup_pipeline(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    after: Option<&ScopedCursor<(String, AgentId)>>,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
    terminated_owners: &[String],
) -> Vec<Document> {
    // Keep the coarse string bound for the index and compare parsed dates before paging.
    let retry_ready_at = doc! {"$dateFromString": {
        "dateString": "$work_ready_at", "onError": null, "onNull": null,
    }};
    let lease_available = if terminated_owners.is_empty() {
        doc! {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]}
    } else {
        let dead: Vec<&str> = terminated_owners.iter().map(String::as_str).collect();
        doc! {"$or": [
            {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            {"$in": ["$op_lease.owner_member", dead]},
        ]}
    };
    let mut first = doc! {
        "shard_id": {"$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
        "status": "starting",
        "op_lease.op_kind": "start_agent",
        "_id": {"$type": "string"},
        "work_ready_at": {
            "$type": "string", "$lte": layer2_core::rfc3339_at(now),
            "$regex": r"^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}([.][0-9]+)?Z$",
        },
        "$expr": {"$and": [
            {"$eq": [{"$type": "$work_ready_at"}, "string"]},
            {"$gte": [retry_ready_at.clone(), mongodb::bson::DateTime::from_millis(0)]},
            {"$lte": [retry_ready_at, {"$min": [
                mongodb::bson::DateTime::from_system_time(now), "$$NOW",
            ]}]},
            lease_available,
        ]},
    };
    if let Some(cursor) = after {
        let (ready, id) = &cursor.after;
        first.insert(
            "$or",
            [
                doc! {"work_ready_at": {"$gt": ready}},
                doc! {"work_ready_at": ready, "_id": {"$gt": id.as_str()}},
            ],
        );
    }
    let mut excluded = Vec::new();
    match filter.startup {
        StartupWorkFilter::All => (),
        StartupWorkFilter::Exclude(ids) => {
            let mut held = startup_before_deadline();
            held.insert(
                "sandbox_id",
                doc! {"$in": ids.iter().map(SandboxId::as_str).collect::<Vec<_>>()},
            );
            excluded.push(held);
        }
        StartupWorkFilter::Probe(id) => {
            first.insert("$and", [startup_before_deadline()]);
            first.insert("sandbox_id", id.as_str());
        }
    }
    if !filter.receiver_holds.is_empty() {
        let mut held = startup_before_deadline();
        held.insert(
            "_id",
            doc! {"$in": filter.receiver_holds.iter().map(AgentId::as_str).collect::<Vec<_>>()},
        );
        excluded.push(held);
    }
    if let Some(cooldowns) = filter.acquisition_cooldowns {
        excluded.extend(cooldowns.iter().filter_map(startup_acquisition_cooldown));
    }
    if !excluded.is_empty() {
        first.insert("$nor", excluded);
    }
    let mut stages = vec![doc! {"$match": first}];
    if store.agent_ownership.is_some() {
        let foreign_instance = if terminated_owners.is_empty() {
            doc! {"$type": "string", "$ne": scope.member_instance_id}
        } else {
            let mut excluded = Vec::with_capacity(terminated_owners.len() + 1);
            excluded.push(scope.member_instance_id);
            excluded.extend(terminated_owners.iter().map(String::as_str));
            doc! {"$type": "string", "$nin": excluded}
        };
        stages.extend([
            doc! {"$lookup": {
                "from": "cma_agent_manager_owners", "localField": "_id", "foreignField": "_id",
                "pipeline": [{"$match": {
                    "instance_id": foreign_instance,
                    "$expr": {"$gt": ["$expires_at", "$$NOW"]},
                }}],
                "as": "foreign_custody",
            }},
            doc! {"$match": {"foreign_custody.0": {"$exists": false}}},
        ]);
    }
    for (collection, field, status) in [
        (store.sandboxes.name(), "sandbox_id", "active"),
        (store.workspaces.name(), "workspace_id", "ready"),
    ] {
        let readiness = if field == "sandbox_id" {
            doc! {"record.runtime": {"$type": "object"}}
        } else {
            doc! {"record.resolved_commit": {"$type": "string"}}
        };
        stages.extend([
            doc! {"$lookup": {
                "from": collection, "localField": field, "foreignField": "_id",
                "let": {"agent_owner": "$owner", "agent_sandbox": "$sandbox_id"},
                "pipeline": [
                    {"$match": {"$and": [readiness, {
                        "status": status,
                        "$expr": {"$and": [
                            {"$eq": ["$owner", "$$agent_owner"]},
                            {"$eq": [{"$ifNull": ["$sandbox_id", "$_id"]}, "$$agent_sandbox"]},
                        ]},
                    }]}},
                    {"$project": {"_id": 1}},
                ],
                "as": "eligible_parent",
            }},
            doc! {"$match": {"eligible_parent.0": {"$exists": true}}},
        ]);
    }
    stages.extend([
        doc! {"$sort": {"work_ready_at": 1, "_id": 1}},
        doc! {"$limit": i64::from(limit) + 1},
        doc! {"$project": {"_id": 1, "sandbox_id": 1, "shard_id": 1, "work_ready_at": 1}},
    ]);
    stages
}

fn startup_before_deadline() -> Document {
    let mut candidate = startup_candidate();
    candidate.insert(
        "$expr",
        doc! {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
    );
    candidate
}

fn startup_acquisition_cooldown(
    (id, work): (&AgentId, &layer2_core::sandbox::store::PendingAgentWork),
) -> Option<Document> {
    let exact = acquisition_cooldown((id, work))?;
    Some(doc! {"$and": [startup_before_deadline(), exact]})
}

#[cfg(test)]
pub(in crate::store) async fn assert_bad_startup_row_does_not_hide_next(
    store: &MongoSandboxStore,
    agent: &layer2_core::sandbox::Agent,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
    now: std::time::SystemTime,
) {
    use layer2_core::sandbox::store::AgentWorkerStore;
    let healthy_bucket = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
    let bad_bucket = (healthy_bucket + 1) % layer2_core::SHARD_BUCKET_COUNT;
    let mut buckets = [healthy_bucket, bad_bucket];
    buckets.sort_unstable();
    let scope = layer2_core::agent_ownership::WorkScope {
        buckets: &buckets,
        ..*scope
    };
    let id = "000-incorrect-shard";
    store.agents.insert_one(doc! {
        "_id": id, "owner": agent.owner.as_str(), "sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(), "worktree_id": "fixture-invalid-worktree",
        "creation_key": "fixture-invalid-creation", "status": "starting", "shard_id": i32::from(bad_bucket),
        "work_ready_at": &agent.work.ready_at, "op_lease": {"op_kind": "start_agent",
            "owner_member": "unclaimed", "lease_until_ms": 0_i64},
    }).await.unwrap();
    let empty = Default::default();
    let filter = AgentWorkDiscovery::new(&empty, StartupWorkFilter::All);
    let page = store.due_in(&scope, now, None, 1, filter).await.unwrap();
    assert!(page.candidates.is_empty());
    let next = page.next.expect("the skipped row consumed one scan slot");
    let page = store
        .due_in(&scope, now, Some(&next), 1, filter)
        .await
        .unwrap();
    assert_eq!(page.candidates[0].id, agent.id);
    store.agents.delete_one(doc! {"_id": id}).await.unwrap();
}
