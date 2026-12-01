//! Filter held IDs before the page limit; optional ownership hints join their parent.
use super::discovery_probe::pacing_latest;
pub(in crate::store) use super::discovery_probe::{pipeline_hint, probe_scope, DiscoveryScope};
use super::*;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{AgentWorkDiscovery, PendingAgentWork, StartupWorkFilter};
use layer2_core::{sandbox_shard_id, AgentId, SandboxId};

pub(in crate::store) async fn due_startup(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    after: Option<&ScopedCursor<(String, AgentId)>>,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
    if !(1..=layer2_core::sandbox::store::MAX_PAGE_SIZE).contains(&limit)
        || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
    {
        return Err(SandboxStoreError::InvalidPage);
    }
    if scope.buckets.is_empty() {
        return Ok(DuePage {
            candidates: Vec::new(),
            next: None,
        });
    }
    let (mut cursor, mut candidates) = (
        store
            .agents
            .aggregate(startup_pipeline(store, scope, now, after, limit, filter))
            .await
            .map_err(unavailable)?,
        Vec::new(),
    );
    let mut next_key = None;
    while cursor.advance().await.map_err(unavailable)? {
        if candidates.len() == usize::from(limit) {
            return Ok(DuePage {
                candidates,
                next: next_key.map(|after| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after,
                }),
            });
        }
        let row: Document = cursor.deserialize_current().map_err(unavailable)?;
        let id = AgentId(row.get_str("_id").map_err(corrupt_candidate)?.to_owned());
        let sandbox_id = SandboxId(
            row.get_str("sandbox_id")
                .map_err(corrupt_candidate)?
                .to_owned(),
        );
        let shard_id = sandbox_shard_id(sandbox_id.as_str());
        let stored_shard = row
            .get_i32("shard_id")
            .map(i64::from)
            .or_else(|_| row.get_i64("shard_id"));
        if stored_shard.ok() != Some(i64::from(shard_id))
            || scope.buckets.binary_search(&shard_id).is_err()
        {
            return Err(SandboxStoreError::Corrupt(
                "Agent shard disagrees with its Sandbox".into(),
            ));
        }
        next_key = Some((
            row.get_str("work_ready_at")
                .map_err(corrupt_candidate)?
                .to_owned(),
            id.clone(),
        ));
        candidates.push(ScopedCandidate {
            id,
            sandbox_id,
            shard_id,
            placement_revision: scope.placement_revision,
        });
    }
    Ok(DuePage {
        candidates,
        next: None,
    })
}

fn corrupt_candidate(error: mongodb::bson::error::Error) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

fn startup_pipeline(
    store: &MongoSandboxStore,
    scope: &WorkScope<'_>,
    now: SystemTime,
    after: Option<&ScopedCursor<(String, AgentId)>>,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Vec<Document> {
    use crate::store::agents::STARTUP_UNCLAIMED;
    let mut first = doc! {
        "shard_id": {"$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
        "status": "starting",
        "op_lease.op_kind": "start_agent",
        "work_ready_at": {"$lte": layer2_core::rfc3339_at(now)},
        "$expr": {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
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
        StartupWorkFilter::Exclude(ids) => excluded.push(doc! {
            "sandbox_id": {"$in": ids.iter().map(SandboxId::as_str).collect::<Vec<_>>()},
            "op_lease.owner_member": STARTUP_UNCLAIMED,
        }),
        StartupWorkFilter::Probe(id) => {
            first.insert("sandbox_id", id.as_str());
            first.insert("op_lease.owner_member", STARTUP_UNCLAIMED);
        }
    }
    if !filter.receiver_holds.is_empty() {
        excluded.push(doc! {
            "_id": {"$in": filter.receiver_holds.iter().map(AgentId::as_str).collect::<Vec<_>>()},
            "op_lease.owner_member": STARTUP_UNCLAIMED,
        });
    }
    if let Some(cooldowns) = filter.acquisition_cooldowns {
        excluded.extend(cooldowns.iter().filter_map(acquisition_cooldown));
    }
    if !excluded.is_empty() {
        first.insert("$nor", excluded);
    }
    let mut stages = vec![doc! {"$match": first}];
    if store.agent_ownership.is_some() {
        stages.extend([
            doc! {"$lookup": {
                "from": "cma_agent_manager_owners", "localField": "_id", "foreignField": "_id",
                "pipeline": [{"$match": {
                    "instance_id": {"$type": "string", "$ne": scope.member_instance_id},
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
        stages.extend([
            doc! {"$lookup": {
                "from": collection, "localField": field, "foreignField": "_id",
                "let": {"agent_owner": "$owner", "agent_sandbox": "$sandbox_id"},
                "pipeline": [
                    {"$match": {
                        "status": status,
                        "$expr": {"$and": [
                            {"$eq": ["$owner", "$$agent_owner"]},
                            {"$eq": [{"$ifNull": ["$sandbox_id", "$_id"]}, "$$agent_sandbox"]},
                        ]},
                    }},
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

#[cfg(test)]
pub(in crate::store) fn pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    holds: &std::collections::BTreeSet<layer2_core::AgentId>,
) -> Vec<Document> {
    filtered_pipeline(
        store,
        now,
        limit,
        AgentWorkDiscovery::new(holds, StartupWorkFilter::All),
    )
}

#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::store) fn filtered_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
) -> Vec<Document> {
    filtered_pipeline_scoped(store, now, limit, filter, DiscoveryScope::all(store))
}

pub(in crate::store) fn filtered_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    build_scoped(store, now, limit, None, false, filter, scope)
}

/// Ownership recovery may replace a previous epoch's live worker claim. Keep
/// the same pacing/wakeup predicates and paginate before choosing local owners.
#[cfg(test)]
pub(in crate::store) fn owned_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    holds: &std::collections::BTreeSet<layer2_core::AgentId>,
) -> Vec<Document> {
    filtered_owned_pipeline(
        store,
        now,
        limit,
        after,
        AgentWorkDiscovery::new(holds, StartupWorkFilter::All),
    )
}

#[cfg_attr(not(test), allow(dead_code))]
pub(in crate::store) fn filtered_owned_pipeline(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
) -> Vec<Document> {
    filtered_owned_pipeline_scoped(store, now, limit, after, filter, DiscoveryScope::all(store))
}

pub(in crate::store) fn filtered_owned_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    build_scoped(store, now, limit, after, true, filter, scope)
}

/// Owned discovery needs claim metadata (`work_lease_expires_at`, work epoch,
/// and step). On single-arm ordinary sweeps, project those fields directly from
/// the scanned Agent document instead of self-joining `agents` via `$lookup`.
pub(in crate::store) fn filtered_owned_candidates_pipeline_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
    projection: Document,
) -> Vec<Document> {
    let mut pipeline = filtered_owned_pipeline_scoped(store, now, limit, after, filter, scope);
    if scope.is_empty() {
        return pipeline;
    }
    if scope.ordinary && !scope.paced {
        if let Some(last) = pipeline.last_mut() {
            *last = doc! {"$project": projection};
        }
        return pipeline;
    }
    pipeline.extend([
        doc! {"$lookup": {
            "from": store.agents.name(),
            "localField": "_id",
            "foreignField": "_id",
            "pipeline": [{"$project": projection}],
            "as": "owned_candidate",
        }},
        doc! {"$unwind": "$owned_candidate"},
        doc! {"$replaceWith": "$owned_candidate"},
    ]);
    pipeline
}

fn build_scoped(
    store: &MongoSandboxStore,
    now: &str,
    limit: u16,
    after: Option<&str>,
    include_claimed: bool,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    if scope.is_empty() {
        return vec![
            doc! {"$match": {"_id": {"$in": Vec::<Bson>::new()}}},
            doc! {"$project": {"_id": 1}},
        ];
    }
    let latest = pacing_latest(now);
    let hint = format!("${FIELD}");
    let candidate = doc! {"$and": [
        {"$in": [format!("{hint}.class"), [CLASS, PARENT_CLASS]]},
        {"$eq": ["$record.work.step", "publish_connection"]},
        {"$eq": [format!("{hint}.ready_at"), "$record.work.ready_at"]},
        {"$eq": [format!("{hint}.attempts"), "$record.work.attempts"]},
        {"$gte": [format!("{hint}.repeats"), 0]},
        {"$lte": [format!("{hint}.repeats"), 4]},
        {"$gt": [format!("{hint}.until"), now]},
        {"$lte": [format!("{hint}.until"), &latest]},
    ]};
    let mut available = doc! {
        // Discovery supplies candidates only. The claim path validates the
        // exact envelope and current parents before granting a writer lease.
        "document_schema_version": {"$in": [1_i64, 2_i64]}, "work_pending": true,
        "op_lease.op_kind": {"$ne": "start_agent"},
    };
    let mut excluded = Vec::new();
    if !filter.receiver_holds.is_empty() {
        // Both union arms inherit this predicate before their sort and limit.
        // An explicit control on a held ID remains eligible immediately.
        let ids: Vec<_> = filter.receiver_holds.iter().map(|id| id.as_str()).collect();
        let steps = layer2_core::sandbox::AgentWorkStep::RECEIVER_PACED
            .map(|step| step.operation_name())
            .to_vec();
        excluded.push(doc! {"_id": {"$in": ids}, "record.work.step": {"$in": steps}});
    }
    if let Some(cooldowns) = filter.acquisition_cooldowns {
        // Both arms match the current task before their limits. A replacement
        // task on the same ID, including a new Stop or Delete, is eligible.
        excluded.extend(cooldowns.iter().filter_map(acquisition_cooldown));
    }
    match filter.startup {
        StartupWorkFilter::All => {}
        StartupWorkFilter::Exclude(sandboxes) => {
            let ids: Vec<_> = sandboxes.iter().map(|id| id.as_str()).collect();
            let mut closed = startup_candidate();
            closed.insert("record.sandbox_id", doc! {"$in": ids});
            excluded.push(closed);
        }
        StartupWorkFilter::Probe(sandbox_id) => {
            available.extend(startup_candidate());
            available.insert("record.sandbox_id", sandbox_id.as_str());
        }
    }
    if !excluded.is_empty() {
        available.insert("$nor", excluded);
    }
    if !include_claimed {
        available.insert(
            "$or",
            vec![
                doc! {"work_lease_expires_at": Bson::Null},
                doc! {"work_lease_expires_at": {"$lte": now}},
            ],
        );
    }
    if let Some(after) = after {
        available.insert("_id", doc! {"$gt": after});
    }
    let include_ownership_hints = scope.ownership_hints && store.ownership_retry_hints_active();
    let ordinary_arm = scope.ordinary.then(|| {
        let mut ordinary = available.clone();
        ordinary.insert("work_ready_at", doc! {"$lte": now});
        ordinary.insert("$expr", doc! {"$not": [candidate.clone()]});
        let mut arm = vec![doc! {"$match": ordinary}];
        if scope.inspection_park {
            arm.extend(crate::store::agent_inspection_park::filter(store, false));
        }
        if include_ownership_hints {
            arm.extend(super::ownership::discovery::filter(store));
        }
        arm.extend(page(limit));
        arm
    });
    if !scope.paced {
        return ordinary_arm.expect("non-empty scope has at least one arm");
    }

    // Only future paced work needs the three exact parent-index probes. Both
    // arms have their own LIMIT before their bounded union is sorted again.
    let mut paced = available;
    paced.insert(
        format!("{FIELD}.until"),
        doc! {"$exists": true, "$gt": now, "$lte": latest},
    );
    paced.insert("$expr", candidate);
    let projection = if include_ownership_hints {
        doc! {"_id": 1, "revision": 1, FIELD: 1, "agent_command_admission_fence": 1,
        super::ownership::FIELD: 1, "record.owner": 1, "record.sandbox_id": 1,
        "record.workspace_id": 1, "record.worktree_id": 1, "record.status": 1,
        "record.conversation.conversation_id": 1, "record.conversation.runtime_generation": 1,
        "record.work.step": 1, "record.work.ready_at": 1, "record.work.attempts": 1,
        "record.requested_stop_reason": 1, "record.deleted_at": 1}
    } else {
        doc! {"_id": 1, "revision": 1, FIELD: 1, "agent_command_admission_fence": 1,
        "record.sandbox_id": 1, "record.workspace_id": 1, "record.worktree_id": 1}
    };
    let mut wake = vec![doc! {"$match": paced}];
    if scope.inspection_park {
        wake.extend(crate::store::agent_inspection_park::filter(store, false));
    }
    wake.push(doc! {"$project": projection});
    let mut holds = vec![
        Bson::Document(doc! {
            "$eq": [format!("{hint}.agent_revision"), "$revision"]
        }),
        Bson::Document(doc! {
            "$eq": [
                {"$ifNull": [format!("{hint}.command_admission_generation"), 0_i64]},
                {"$ifNull": ["$agent_command_admission_fence", 0_i64]},
            ]
        }),
    ];
    for (name, collection) in [
        ("sandbox", &store.sandboxes),
        ("workspace", &store.workspaces),
        ("worktree", &store.worktrees),
    ] {
        let output = format!("pacing_{name}");
        wake.push(doc! {"$lookup": {
            "from": collection.name(), "localField": format!("record.{name}_id"), "foreignField": "_id",
            "pipeline": [{"$match": crate::store::work_schema::for_collection(collection,
                doc! {"document_schema_version": DOCUMENT_SCHEMA_VERSION})},
                {"$project": {"revision": 1, "record.revision": 1}}], "as": &output,
        }});
        for path in ["revision", "record.revision"] {
            holds.push(Bson::Document(doc! {"$eq": [
                {"$ifNull": [{"$arrayElemAt": [format!("${output}.{path}"), 0]}, -1_i64]},
                format!("{hint}.{name}_revision"),
            ]}));
        }
    }
    wake.push(doc! {"$match": {"$expr": {"$not": [{"$and": holds}]}}});
    if include_ownership_hints {
        wake.extend(super::ownership::discovery::filter(store));
    }
    wake.extend(page(limit));
    let Some(mut pipeline) = ordinary_arm else {
        return wake;
    };
    pipeline.push(doc! {"$unionWith": {"coll": store.agents.name(), "pipeline": wake}});
    // An advisory read race between arms may yield one ID twice; claims remain
    // authoritative, but discovery still promises unique, sorted IDs.
    pipeline.push(doc! {"$group": {"_id": "$_id"}});
    pipeline.extend(page(limit));
    pipeline
}

fn startup_candidate() -> Document {
    let steps = StartupWorkFilter::STEPS.map(|step| step.operation_name());
    // An Agent with uncertain runtime work, or an explicit control step, must
    // remain visible even when its siblings are waiting for the same Sandbox.
    doc! {
        "record.work.step": {"$in": steps},
        "record.work.lease": Bson::Null,
        "record.work.cleanup_debt.0": {"$exists": false},
    }
}

fn acquisition_cooldown((id, work): (&AgentId, &PendingAgentWork)) -> Option<Document> {
    let mut exact = doc! {
        "_id": id.as_str(),
        "record.status": work.status.name(),
        "record.work.step": work.step.operation_name(),
        "record.work.ready_at": &work.ready_at,
        "record.work.attempts": i64::from(work.attempts),
        "record.work.next_fence": i64::try_from(work.next_fence).ok()?,
    };
    if let Some(revision) = work.control_revision {
        exact.insert("record.revision", i64::try_from(revision).ok()?);
    }
    Some(exact)
}

fn page(limit: u16) -> [Document; 3] {
    [
        doc! {"$sort": {"_id": 1}},
        doc! {"$limit": i64::from(limit)},
        doc! {"$project": {"_id": 1}},
    ]
}
