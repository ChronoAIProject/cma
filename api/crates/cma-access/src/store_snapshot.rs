//! BSON aggregation plans for access snapshots.

use std::collections::BTreeSet;

use bson::{doc, Bson, Document};
use cma_types::{ids::AgentCommandId, resource_access::ResourceTarget, AgentId};

pub use crate::rules::{
    active_shares_allowed, inventory_share_scan_limit, lineage_fence_rows, observation_budget,
    observation_cohort, observation_shares_allowed, parent_inventory_rows_allowed,
    snapshot_ancestry, snapshot_fixed_rows_present, snapshot_query_rows_allowed,
    snapshot_row_bounds, snapshot_row_layout, LineageFenceRows, LineageRevision, ObservationCohort,
    ParentInventoryRows, SnapshotAncestry, SnapshotAncestryError, SnapshotRoot, SnapshotRowLayout,
    ANCESTRY_ROWS,
};
use crate::rules::{
    lineage_fence_revision, snapshot_route, snapshot_share_plan, LineageFenceSchema,
    SnapshotRootSidecar, SnapshotRoute, SnapshotShareScope,
};

/// Physical collection names provided by the caller's store.
pub struct SnapshotCollections<'a> {
    pub agents: &'a str,
    pub worktrees: &'a str,
    pub workspaces: &'a str,
    pub sandboxes: &'a str,
    pub resource_policies: &'a str,
}

/// Encode the fence filter for one captured row before its update.
// formal: core — Encode the signed stored revision and selected schema predicate. | rules::lineage_fence_revision
pub fn lineage_fence_filter(
    id: &str,
    revision: u64,
    schema_version: i64,
    agent_collection: bool,
) -> Option<Document> {
    let bound = lineage_fence_revision(revision, schema_version, agent_collection)?;
    let schema = match bound.schema {
        LineageFenceSchema::Current(version) => Bson::Int64(version),
        LineageFenceSchema::Agent(versions) => Bson::Document(doc! {"$in": versions.to_vec()}),
    };
    Some(doc! {"_id":id, "revision":bound.revision, "document_schema_version":schema})
}

const FIELDS: [&str; ANCESTRY_ROWS] = [
    "agent",
    "worktree",
    "workspace",
    "sandbox",
    "assigned",
    "policy",
];

// formal: core — Encode the proved lineage stages and retain each original row separately. | rules::snapshot_route
pub fn plan(
    collections: &SnapshotCollections<'_>,
    target: &ResourceTarget,
) -> (SnapshotRoot, Vec<Document>) {
    let (route, mut pipeline) = plan_joins(collections, target);
    // Intermediate aggregation documents may exceed the BSON output limit.
    // Emit each unchanged source record separately, so legal retained ancestry
    // is not required to fit into a single combined 16 MiB result document.
    let documents: Vec<Document> = FIELDS
        .iter()
        .map(|field| doc! {"$ifNull":[format!("${field}"), {}]})
        .collect();
    pipeline.extend([
        doc! {"$project":{"_id":0,"records":documents}},
        doc! {"$unwind":"$records"},
        doc! {"$replaceWith":"$records"},
    ]);
    (route.root, pipeline)
}

// formal: core — Encode the proved share selector and limit and retain the optional receipt in its own row. | rules::snapshot_share_plan
pub fn plan_with_shares(
    collections: &SnapshotCollections<'_>,
    target: &ResourceTarget,
    shares: &str,
    receipt: Option<(&str, &AgentCommandId)>,
) -> (SnapshotRoot, Vec<Document>) {
    let (route, mut pipeline) = plan_joins(collections, target);
    let share_plan = snapshot_share_plan(target, receipt.is_some());
    let share_limit = share_plan.limit;
    let shares_lookup = match share_plan.scope {
        SnapshotShareScope::DirectSandbox(id) => doc! { "$lookup": {
            "from": shares,
            "pipeline": [
                { "$match": {
                    "sandbox_id": id,
                    "revoked": false,
                    "selector_kind": "sandbox",
                    "selector_id": id,
                } },
                { "$sort": { "_id": 1 } },
                { "$limit": share_limit },
            ],
            "as": "shares",
        } },
        scope => {
            let sandbox = doc! {
                "selector_kind": "sandbox",
                "$expr": scalar_or_array_eq("$selector_id", "$$sbx_id"),
            };
            let selector = match scope {
                SnapshotShareScope::JoinedSandboxAndAgent(id) => {
                    doc! { "$or": [sandbox, { "selector_kind": "agent", "selector_id": id }] }
                }
                _ => sandbox,
            };
            // Guard the joined parent. Filtering the foreign field with $ne:null
            // would hide malformed [null, id] shares from the record decoder.
            doc! { "$lookup": {
                "from": shares,
                "localField": "sandbox._id",
                "foreignField": "sandbox_id",
                "let": { "sbx_id": "$sandbox._id" },
                "pipeline": [
                    { "$match": { "revoked": false, "$expr": { "$eq": [{ "$type": "$$sbx_id" }, "string"] } } },
                    { "$match": selector },
                    { "$sort": { "_id": 1 } },
                    { "$limit": share_limit },
                ],
                "as": "shares",
            } }
        }
    };
    pipeline.push(shares_lookup);
    let mut documents: Vec<Document> = FIELDS
        .iter()
        .map(|field| doc! {"$ifNull":[format!("${field}"), {}]})
        .collect();
    if let Some((commands, command)) = receipt {
        // Keep the receipt in its own row: every original record may already
        // approach the BSON size limit. A miss cannot shift the share rows.
        pipeline.push(doc! {"$lookup": {
            "from": commands,
            "pipeline": [{"$match":{"_id":command.as_str()}}],
            "as":"receipt",
        }});
        documents.push(doc! {"$ifNull": [{"$first": "$receipt"}, {}]});
    }
    pipeline.extend([
        doc! {"$project":{"_id":0,"records":{"$concatArrays":[documents, {"$ifNull":["$shares", []]}]}}},
        doc! {"$unwind":"$records"},
        doc! {"$replaceWith":"$records"},
    ]);
    (route.root, pipeline)
}

// formal: no decision — Encode the supplied operands in the fixed scalar or array expression.
fn scalar_or_array_eq(field: &str, expected: &str) -> Document {
    doc! { "$cond": [
        { "$isArray": field },
        { "$in": [expected, field] },
        { "$eq": [field, expected] },
    ] }
}

// formal: core — Encode the proved root projection and exact ancestor joins. | rules::snapshot_route
fn plan_joins<'a>(
    collections: &SnapshotCollections<'_>,
    target: &'a ResourceTarget,
) -> (SnapshotRoute<'a>, Vec<Document>) {
    let route = snapshot_route(target);
    let mut wrapped = Document::new();
    wrapped.insert(route.root_field, "$$ROOT");
    let mut pipeline = vec![doc! {"$match":{"_id":route.id}}];
    match route.root_sidecar {
        SnapshotRootSidecar::Sandbox => pipeline.push(sandbox_sidecar_projection()),
        SnapshotRootSidecar::Agent => pipeline.push(agent_sidecar_projection()),
        SnapshotRootSidecar::None => {}
    }
    pipeline.push(doc! {"$replaceWith":wrapped});
    if route.join_worktree {
        join(
            &mut pipeline,
            collections.worktrees,
            "agent.record.worktree_id",
            "worktree",
        );
    }
    if route.join_workspace {
        join(
            &mut pipeline,
            collections.workspaces,
            "worktree.record.workspace_id",
            "workspace",
        );
    }
    if route.join_sandbox {
        join_sandbox(
            &mut pipeline,
            collections.sandboxes,
            "workspace.record.sandbox_id",
        );
    }
    if route.join_assigned {
        join_agent(
            &mut pipeline,
            collections.agents,
            "worktree.record.agent_id",
            "assigned",
        );
    }
    join(
        &mut pipeline,
        collections.resource_policies,
        "sandbox._id",
        "policy",
    );
    (route, pipeline)
}

/// Drop unused top-level operational sidecars from Agent documents without
/// altering `record` or any field read by `read_agent`.
// formal: no decision — Encode the fixed Agent sidecar field projection.
fn agent_sidecar_projection() -> Document {
    doc! { "$set": {
        "agent_log_integrity_v1": "$$REMOVE",
        "agent_message_checkpoint": "$$REMOVE",
        "agent_message_checkpoint_lease": "$$REMOVE",
        "worker_failure_pacing_v1": "$$REMOVE",
        "op_terminal_result": "$$REMOVE",
        "op_quiescence_target": "$$REMOVE",
        "op_committed_phase": "$$REMOVE",
    } }
}

/// Drop unused top-level operational sidecars from Sandbox documents without
/// altering `record` or any field read by `read_sandbox`, `settled_rollback`,
/// `legacy_finalization`, `sandbox_inventory`, or desktop/profile callers.
// formal: no decision — Encode the fixed rollback receipt and Sandbox sidecar projection.
fn sandbox_sidecar_projection() -> Document {
    let keep_rollback_receipt = doc! { "$and": [
        { "$ne": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.failure", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.failed_at", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.completed_at", Bson::Null] }, Bson::Null] },
        { "$eq": [{ "$ifNull": ["$record.lifecycle.runtime_update.request.cancelled_at", Bson::Null] }, Bson::Null] },
    ] };
    let rollback_field = |path: &str| {
        doc! { "$cond": [keep_rollback_receipt.clone(), path, "$$REMOVE"] }
    };
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        "op_terminal_result": rollback_field("$op_terminal_result"),
        "op_image_update_result": rollback_field("$op_image_update_result"),
        "op_image_update_target": rollback_field("$op_image_update_target"),
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        "op_committed_phase": rollback_field("$op_committed_phase"),
        "op_quiescence_target": "$$REMOVE",
        "op_rollback_proof": "$$REMOVE",
        "op_rollback_cause": "$$REMOVE",
        "op_rollback_receiver_incarnation": "$$REMOVE",
    } }
}

// formal: no decision — Encode the Agent join, bound and projection for the supplied collection and field.
fn join_agent(pipeline: &mut Vec<Document>, collection: &str, local: &str, field: &str) {
    pipeline.push(doc! {"$lookup":{
        "from":collection, "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}, agent_sidecar_projection()], "as":field,
    }});
    let mut flatten = Document::new();
    flatten.insert(
        field,
        doc! {"$ifNull":[{"$arrayElemAt":[format!("${field}"),0]},{}]},
    );
    pipeline.push(doc! {"$set":flatten});
}

// formal: no decision — Encode the Sandbox join, bound and projection for the supplied collection.
fn join_sandbox(pipeline: &mut Vec<Document>, collection: &str, local: &str) {
    pipeline.push(doc! {"$lookup":{
        "from":collection, "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}, sandbox_sidecar_projection()], "as":"sandbox",
    }});
    pipeline.push(doc! {"$set":{"sandbox":{"$ifNull":[{"$arrayElemAt":["$sandbox",0]},{}]}}});
}

// formal: no decision — Encode the bounded join for the supplied collection and field.
fn join(pipeline: &mut Vec<Document>, collection: &str, local: &str, field: &str) {
    pipeline.push(doc! {"$lookup":{
        "from":collection, "localField":local, "foreignField":"_id",
        // Valid references are scalar IDs; malformed arrays must not fan out.
        "pipeline":[{"$limit":1}], "as":field,
    }});
    let mut flatten = Document::new();
    flatten.insert(
        field,
        doc! {"$ifNull":[{"$arrayElemAt":[format!("${field}"),0]},{}]},
    );
    pipeline.push(doc! {"$set":flatten});
}

/// Read each selected Agent's lineage as separate source records.
// formal: core — Encode the proved Agent ancestry plan and supplied sorted cohort IDs. | rules::snapshot_route
pub fn observation_lineage(
    collections: &SnapshotCollections<'_>,
    first: &AgentId,
    ids: &BTreeSet<&str>,
) -> Vec<Document> {
    let target = ResourceTarget::Agent {
        agent_id: first.clone(),
    };
    let (_, mut pipeline) = plan(collections, &target);
    pipeline[0] = doc! {"$match":{"_id":{"$in":ids.iter().copied().collect::<Vec<_>>()}}};
    pipeline
}

/// Match active Sandbox or Agent selectors reached by the observation cohort.
// formal: blocked — Encode both supplied selector sets. | BSON | BSON macro and BTreeSet iteration encode the sorted IDs, preserving branches for both selector kinds. The literal boundary fixture checks both predicates. | store_snapshot::observation_queries_keep_the_cohort_and_budgets
pub fn observation_shares(roots: &BTreeSet<&str>, agents: &BTreeSet<&str>) -> Document {
    doc! {"revoked":false,"$or":[
        {"selector_kind":"sandbox","selector_id":{"$in":roots.iter().copied().collect::<Vec<_>>()}},
        {"selector_kind":"agent","selector_id":{"$in":agents.iter().copied().collect::<Vec<_>>()}}
    ]}
}
