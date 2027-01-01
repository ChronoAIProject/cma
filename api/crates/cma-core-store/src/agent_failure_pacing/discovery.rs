//! Filter held IDs before the page limit; optional ownership hints join their parent.
pub use super::discovery_probe::{
    marker_probe_filter, ordinary_probe_filter, paced_probe_filter, pacing_latest, pipeline_hint,
    startup_pipeline, DiscoveryScope, DUE_WORK_INDEX, PACED_WORK_INDEX,
};
use super::discovery_rules::{
    cooldown_match, discovery_plan, named_startup_owners, startup_page_accepted,
    startup_row_accepted, DiscoveryArms, DiscoveryRequest, HeldOperation, HeldStep, RefusedStep,
    StartupRow,
};
use super::*;
use crate::core_store::{SANDBOXES, WORKSPACES, WORKTREES};
use crate::create_rollback::STARTUP_UNCLAIMED;
use crate::AGENTS;
use layer2_core::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{AgentWorkDiscovery, PendingAgentWork, StartupWorkFilter};
use layer2_core::{sandbox_shard_id, AgentId, SandboxId};
use mongodb::Collection;

/// The features and readers that the calling store gives one discovery.
#[derive(Clone)]
pub struct DiscoveryContext {
    pub inspection_park: bool,
    pub ownership_hints: bool,
    /// The server time expression, or the fixed time of one test.
    pub hint_time: Bson,
    pub readers: StoredReaders,
}

/// The member rows that show which startup owners have ended.
pub struct StartupMembers {
    /// Whether Agents have an owning instance here.
    pub owned: bool,
    pub rows: Collection<Document>,
    pub terminated: Document,
}

impl CoreStore {
    /// Read one page of startup work for the given placement in time order.
    // formal: core — Page only rows that carry the shard of their own Sandbox. | MongoDB and timestamp parser | Check the page, read one row more than the page, and skip a row without valid custody. | agent_failure_pacing::discovery_rules::startup_row_accepted
    pub async fn due_agent_startup(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
        members: StartupMembers,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        if !startup_page_accepted(
            limit,
            layer2_core::sandbox::store::MAX_PAGE_SIZE,
            after.map(|cursor| scope.accepts_cursor(cursor)),
        ) {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(DuePage {
                candidates: Vec::new(),
                next: None,
            });
        }
        let owned = members.owned;
        let terminated = self
            .terminated_startup_owners(scope, members)
            .await
            .unwrap_or_default();
        let (mut cursor, mut candidates) = (
            self.agents()
                .aggregate(startup_pipeline(
                    owned,
                    scope,
                    now,
                    after,
                    limit,
                    filter,
                    &terminated,
                ))
                .await
                .map_err(unavailable)?,
            Vec::new(),
        );
        let mut next_key = None;
        for scanned in 0..=limit {
            if !cursor.advance().await.map_err(unavailable)? {
                break;
            }
            if scanned == limit {
                return Ok(DuePage {
                    candidates,
                    next: next_key.map(|after| ScopedCursor {
                        placement_revision: scope.placement_revision,
                        after,
                    }),
                });
            }
            let row: Document = cursor.deserialize_current().map_err(unavailable)?;
            let corrupt =
                |error: mongodb::bson::error::Error| SandboxStoreError::Corrupt(error.to_string());
            let id = AgentId(row.get_str("_id").map_err(corrupt)?.to_owned());
            let ready_at = row.get_str("work_ready_at").map_err(corrupt)?;
            next_key = Some((ready_at.to_owned(), id.clone()));
            if let Some(candidate) = startup_row(scope, &row, &id, ready_at) {
                candidates.push(candidate);
            } else {
                tracing::warn!(agent = %id, "Skipping Agent startup with invalid shard custody");
            }
        }
        Ok(DuePage {
            candidates,
            next: None,
        })
    }

    // formal: core — List the named startup owners whose member row shows that they ended. | MongoDB driver | The driver reads the owners of the scanned shards, then keeps those in the terminated set by majority from the primary. | agent_failure_pacing::discovery_rules::named_startup_owners
    async fn terminated_startup_owners(
        &self,
        scope: &WorkScope<'_>,
        members: StartupMembers,
    ) -> Result<Vec<String>, SandboxStoreError> {
        use futures_util::TryStreamExt as _;
        use mongodb::options::{ReadConcern, ReadPreference};

        let buckets: Vec<i32> = scope.buckets.iter().copied().map(i32::from).collect();
        let owners = self
            .agents()
            .distinct(
                "op_lease.owner_member",
                doc! {
                    "shard_id": {"$in": buckets},
                    "status": "starting",
                    "op_lease.op_kind": "start_agent",
                    "op_lease.owner_member": {
                        "$nin": [scope.member_instance_id, STARTUP_UNCLAIMED]
                    },
                },
            )
            .await
            .map_err(unavailable)?;
        let owners: Vec<Option<&str>> = owners.iter().map(Bson::as_str).collect();
        let Some(foreign) = named_startup_owners(&owners) else {
            return Ok(Vec::new());
        };
        let mut termination = members.terminated;
        termination.insert("_id", doc! {"$in": foreign});
        let rows: Vec<Document> = members
            .rows
            .find(termination)
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .filter_map(|row| row.get_str("_id").ok().map(str::to_owned))
            .collect())
    }
}

// Numbered retry writes retain millisecond precision in UTC.
// formal: core — Accept one stored startup row with its exact shard custody. | BSON and timestamp parser | Parse the time and read the shard from either integer width. | agent_failure_pacing::discovery_rules::startup_row_accepted
fn startup_row(
    scope: &WorkScope<'_>,
    row: &Document,
    id: &AgentId,
    ready_at: &str,
) -> Option<ScopedCandidate<AgentId>> {
    let sandbox_id = SandboxId(row.get_str("sandbox_id").ok()?.to_owned());
    let shard_id = sandbox_shard_id(sandbox_id.as_str());
    let observed = StartupRow {
        id: id.as_str().as_bytes(),
        ready_at: ready_at.as_bytes(),
        ready_ms: mongodb::bson::DateTime::parse_rfc3339_str(ready_at)
            .ok()
            .map(|timestamp| timestamp.timestamp_millis()),
        stored_shard: row
            .get_i32("shard_id")
            .map(i64::from)
            .or_else(|_| row.get_i64("shard_id"))
            .ok(),
        sandbox_shard: shard_id,
    };
    startup_row_accepted(scope, &observed).then(|| ScopedCandidate {
        id: id.clone(),
        sandbox_id,
        shard_id,
        placement_revision: scope.placement_revision,
    })
}

// formal: core — Build the discovery of unclaimed work. | MongoDB aggregation | Pass every argument unchanged to the pipeline builder. | agent_failure_pacing::discovery_rules::discovery_plan
pub fn filtered_pipeline_scoped(
    context: &DiscoveryContext,
    now: &str,
    limit: u16,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    build_scoped(context, now, limit, None, false, filter, scope)
}

/// Ownership recovery may replace a previous epoch's live worker claim. Keep
/// the same pacing/wakeup predicates and paginate before choosing local owners.
// formal: core — Build the discovery of all work, claimed work included. | MongoDB aggregation | Pass every argument unchanged to the pipeline builder. | agent_failure_pacing::discovery_rules::discovery_plan
pub fn filtered_owned_pipeline_scoped(
    context: &DiscoveryContext,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    build_scoped(context, now, limit, after, true, filter, scope)
}

// formal: no decision — Name the requested arms, hints and claim state of one discovery.
fn request(
    context: &DiscoveryContext,
    include_claimed: bool,
    scope: DiscoveryScope,
) -> DiscoveryRequest {
    DiscoveryRequest {
        ordinary: scope.ordinary,
        paced: scope.paced,
        hints: scope.ownership_hints,
        hints_enabled: context.ownership_hints,
        include_claimed,
    }
}

/// Owned discovery needs claim metadata. On single-arm ordinary sweeps, project it directly from
/// the scanned Agent document instead of self-joining `agents` via `$lookup`.
// formal: core — Project the claim metadata directly, or join it after a paced union. | MongoDB aggregation | Name the requested arms, then encode the selected final stage. | agent_failure_pacing::discovery_rules::discovery_plan
pub fn filtered_owned_candidates_pipeline_scoped(
    context: &DiscoveryContext,
    now: &str,
    limit: u16,
    after: Option<&str>,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
    projection: Document,
) -> Vec<Document> {
    let mut pipeline = filtered_owned_pipeline_scoped(context, now, limit, after, filter, scope);
    match discovery_plan(&request(context, true, scope)).arms {
        DiscoveryArms::Empty => return pipeline,
        DiscoveryArms::Due => {
            if let Some(last) = pipeline.last_mut() {
                *last = doc! {"$project": projection};
            }
            return pipeline;
        }
        DiscoveryArms::Paced | DiscoveryArms::Union => {}
    }
    pipeline.extend([
        doc! {"$lookup": {
            "from": AGENTS,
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

// formal: core — Build the bounded arms of the given scope as one MongoDB pipeline. | MongoDB aggregation | Name the requested arms, then encode the conditions of each selected arm before its sort and limit. | agent_failure_pacing::discovery_rules::discovery_plan
fn build_scoped(
    context: &DiscoveryContext,
    now: &str,
    limit: u16,
    after: Option<&str>,
    include_claimed: bool,
    filter: AgentWorkDiscovery<'_>,
    scope: DiscoveryScope,
) -> Vec<Document> {
    let plan = discovery_plan(&request(context, include_claimed, scope));
    if plan.arms == DiscoveryArms::Empty {
        return vec![
            doc! {"$match": {"_id": {"$in": Vec::<Bson>::new()}}},
            doc! {"$project": {"_id": 1}},
        ];
    }
    let latest = pacing_latest(now);
    let hint = format!("${FIELD}");
    let candidate = doc! {"$and": [
        {"$in": [format!("{hint}.class"), [CLASS, PARENT_CLASS]]},
        retained_connection(),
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
        excluded.push(doc! {
            "_id": {"$in": ids},
            "record.status": {"$in": ["starting", "ready", "working", "waiting_approval", "paused"]},
            "$or": [
                {"op_lease": Bson::Null},
                {"op_lease.op_kind": {"$in": ["start_agent", "turn"]}},
            ],
        });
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
    if plan.unclaimed_only {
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
    let include_ownership_hints = plan.hints;
    let due = matches!(plan.arms, DiscoveryArms::Due | DiscoveryArms::Union);
    let ordinary_arm = due.then(|| {
        let mut ordinary = available.clone();
        ordinary.insert("work_ready_at", doc! {"$lte": now});
        ordinary.insert("$expr", doc! {"$not": [candidate.clone()]});
        let mut arm = vec![doc! {"$match": ordinary}];
        if scope.inspection_park {
            arm.extend(crate::agent_inspection_park::filter(
                context.inspection_park,
                false,
            ));
        }
        if include_ownership_hints {
            arm.extend(super::ownership::discovery::filter(
                context.ownership_hints,
                &context.hint_time,
            ));
        }
        arm.extend(page(limit));
        arm
    });
    if plan.arms == DiscoveryArms::Due {
        return ordinary_arm.expect("a due arm was built");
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
        "op_lease": 1, "record.work.ready_at": 1, "record.work.attempts": 1,
        "record.requested_stop_reason": 1, "record.deleted_at": 1}
    } else {
        doc! {"_id": 1, "revision": 1, FIELD: 1, "agent_command_admission_fence": 1,
        "record.sandbox_id": 1, "record.workspace_id": 1, "record.worktree_id": 1}
    };
    let mut wake = vec![doc! {"$match": paced}];
    if scope.inspection_park {
        wake.extend(crate::agent_inspection_park::filter(
            context.inspection_park,
            false,
        ));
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
        ("sandbox", SANDBOXES),
        ("workspace", WORKSPACES),
        ("worktree", WORKTREES),
    ] {
        let output = format!("pacing_{name}");
        wake.push(doc! {"$lookup": {
            "from": collection, "localField": format!("record.{name}_id"), "foreignField": "_id",
            "pipeline": [{"$match": (context.readers.versions)(collection,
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
        wake.extend(super::ownership::discovery::filter(
            context.ownership_hints,
            &context.hint_time,
        ));
    }
    wake.extend(page(limit));
    let Some(mut pipeline) = ordinary_arm else {
        return wake;
    };
    pipeline.push(doc! {"$unionWith": {"coll": AGENTS, "pipeline": wake}});
    // An advisory read race between arms may yield one ID twice; claims remain
    // authoritative, but discovery still promises unique, sorted IDs.
    pipeline.push(doc! {"$group": {"_id": "$_id"}});
    pipeline.extend(page(limit));
    pipeline
}

// formal: blocked — Build the stored form of the domain reattachment check. | MongoDB aggregation | The server evaluates the fixed expression on each row. | work_discovery_documents::delayed_work_is_matched_against_its_stored_hint
pub(super) fn retained_connection() -> Document {
    doc! {"$and": [
        {"$in": ["$record.status", ["ready", "working", "waiting_approval"]]},
        {"$eq": [{"$ifNull": ["$record.requested_stop_reason", Bson::Null]}, Bson::Null]},
        {"$or": [
            {"$eq": [{"$ifNull": ["$op_lease.op_kind", Bson::Null]}, Bson::Null]},
            {"$and": [
                {"$eq": ["$op_lease.op_kind", "turn"]},
                {"$eq": ["$op_lease.phase", "executing"]},
                {"$in": [{"$type": "$op_lease.op_fence"}, ["int", "long"]]},
                {"$gt": ["$op_lease.op_fence", 0]},
            ]},
        ]},
        {"$eq": [{"$type": "$record.conversation.conversation_id"}, "string"]},
        {"$ne": ["$record.conversation.conversation_id", ""]},
        {"$in": [{"$type": "$record.conversation.runtime_generation"}, ["int", "long"]]},
        {"$gt": ["$record.conversation.runtime_generation", 0]},
    ]}
}

// formal: blocked — Build the stored form of an unstarted Agent without other work. | MongoDB query | The server matches the fixed condition on each row. | work_discovery_documents::a_startup_hold_excludes_only_unstarted_siblings
pub(super) fn startup_candidate() -> Document {
    // An Agent with uncertain runtime work, or an explicit control step, must
    // remain visible even when its siblings are waiting for the same Sandbox.
    doc! {
        "record.status": "starting",
        "op_lease.op_kind": "start_agent",
        "op_lease.op_fence": {"$gt": 0_i64},
        "op_lease.phase": "executing",
        "op_lease.owner_member": STARTUP_UNCLAIMED,
        "record.requested_stop_reason": Bson::Null,
        "record.work.lease": Bson::Null,
        "record.work.cleanup_debt.0": {"$exists": false},
    }
}

// formal: core — Build the exact match for one refused acquisition, or none for an unstorable number. | MongoDB query and BSON | Name the refused step, then encode the selected operation, skill and message conditions with their stored numbers. | agent_failure_pacing::discovery_rules::cooldown_match
pub(super) fn acquisition_cooldown((id, work): (&AgentId, &PendingAgentWork)) -> Option<Document> {
    use cma_kit_mongo::record_bson;
    let mut exact = doc! {
        "_id": id.as_str(),
        "record.status": work.status.name(),
        "record.work.ready_at": &work.ready_at,
        "record.work.attempts": i64::from(work.attempts),
        "record.work.next_fence": i64::try_from(work.next_fence).ok()?,
    };
    if let Some(revision) = work.control_revision {
        exact.insert("record.revision", i64::try_from(revision).ok()?);
    }
    let held = cooldown_match(&RefusedStep {
        status: work.status,
        operation: work.operation.is_some(),
        skill: work.skill.is_some(),
        first_message: work.first_message.is_some(),
    });
    match held.operation {
        HeldOperation::Exact => {
            let (kind, operation_id, fence, phase) = work.operation.as_ref()?;
            exact.extend(doc! {
                "op_lease.op_kind": record_bson(kind).ok()?,
                "op_lease.op_id": operation_id,
                "op_lease.op_fence": i64::try_from(*fence).ok()?,
                "op_lease.phase": record_bson(phase).ok()?,
            });
        }
        HeldOperation::NotStarting => {
            exact.insert("op_lease.op_kind", doc! {"$ne": "start_agent"});
        }
        HeldOperation::Unchecked => {}
    }
    if let Some(ready) = held.ready {
        exact.insert("record.requested_stop_reason", Bson::Null);
        let skill = doc! {"$cond": [{"$isArray": "$record.work.live_skills"},
        {"$arrayElemAt": ["$record.work.live_skills", -1]}, Bson::Null]};
        let pending_skill = if ready.skill == HeldStep::Exact {
            let (operation_id, fence) = work.skill.as_ref()?;
            doc! {"$and": [
                {"$eq": ["$$skill.status", "pending"]},
                {"$eq": ["$$skill.origin.operation_id", {"$literal": operation_id}]},
                {"$eq": ["$$skill.origin.originating_fence", i64::try_from(*fence).ok()?]},
            ]}
        } else {
            doc! {"$or": [
                {"$ne": [{"$ifNull": ["$$skill.status", Bson::Null]}, "pending"]},
                {"$eq": [{"$ifNull": ["$$skill.origin", Bson::Null]}, Bson::Null]},
            ]}
        };
        exact.insert(
            "$expr",
            doc! {"$let": {"vars": {"skill": skill}, "in": pending_skill}},
        );
        if ready.first_message == HeldStep::Exact {
            let (origin, attempt, recovery, dispatch) = work.first_message.as_ref()?;
            let dispatch = if *dispatch == 0 {
                Bson::Document(doc! {"$in": [Bson::Int64(0), Bson::Null]})
            } else {
                Bson::Int64(i64::try_from(*dispatch).ok()?)
            };
            exact.extend(doc! {
                "record.conversation.first_message.origin_key": origin,
                "record.conversation.first_message.attempt": i64::from(*attempt),
                "record.conversation.first_message.recovery_generation": i64::from(*recovery),
                "record.conversation.first_message.state": {"$nin": ["completed", "failed"]},
                "record.conversation.first_message.dispatch_generation": dispatch,
            });
        } else {
            exact.insert("$or", [
                doc! {"record.conversation.first_message": Bson::Null},
                doc! {"record.conversation.first_message.state": {"$in": ["completed", "failed"]}},
            ]);
        }
    }
    Some(exact)
}

// formal: blocked — Build the stable order, the page limit and the identity projection. | MongoDB aggregation | The server sorts before the limit. | work_discovery_documents::a_startup_hold_excludes_only_unstarted_siblings
fn page(limit: u16) -> [Document; 3] {
    [
        doc! {"$sort": {"_id": 1}},
        doc! {"$limit": i64::from(limit)},
        doc! {"$project": {"_id": 1}},
    ]
}
