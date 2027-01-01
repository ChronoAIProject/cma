//! BSON aggregation plans for access snapshots.

use std::collections::BTreeSet;

use bson::{doc, Bson, Document};
use cma_types::{ids::AgentCommandId, resource_access::ResourceTarget, AgentId};

pub use crate::rules::{
    active_shares_allowed, inventory_share_scan_limit, lineage_fence_rows, observation_budget,
    observation_cohort, observation_shares_allowed, parent_inventory_rows_allowed,
    rollback_receipt_plan, snapshot_ancestry, snapshot_fixed_rows_present,
    snapshot_query_rows_allowed, snapshot_row_bounds, snapshot_row_layout, stored_selector_plan,
    LineageFenceRows, LineageRevision, ObservationCohort, ParentInventoryRows, RollbackReceiptPlan,
    SnapshotAncestry, SnapshotAncestryError, SnapshotRoot, SnapshotRowLayout, StoredSelectorPlan,
    ANCESTRY_ROWS,
};
use crate::rules::{lineage_fence_revision, snapshot_route, LineageFenceSchema, SnapshotRoute};

/// Physical collection names provided by the caller's store.
pub struct SnapshotCollections<'a> {
    pub agents: &'a str,
    pub worktrees: &'a str,
    pub workspaces: &'a str,
    pub sandboxes: &'a str,
    pub resource_policies: &'a str,
}

/// Encode the fence filter for one captured row before its update.
// formal: blocked — Encode the exact stored revision and schema filter. | BSON | lineage_fence_revision selects the signed revision and schema; BSON encodes the supplied row ID and selected predicate. | store_snapshot::lineage_fences_preserve_order_bounds_and_agent_schemas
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

// formal: blocked — Encode the lineage stages and emit each original row separately. | BSON | bson::doc! and format! assemble the stages. snapshot_route proves the typed target, key and joins. | store_snapshot::lineage_plans_select_the_exact_root_and_joins
pub fn plan(
    collections: &SnapshotCollections<'_>,
    target: &ResourceTarget,
) -> (SnapshotRoot, Vec<Document>) {
    let route = snapshot_route(target);
    let mut pipeline = plan_joins(collections, &route);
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

// formal: blocked — Add active share and optional receipt rows after ancestry. | BSON | bson::doc! and format! assemble the stages. snapshot_route proves the target and snapshot_row_bounds proves the bounded rows. | store_snapshot::share_and_receipt_plans_preserve_filters_limits_and_output_rows
pub fn plan_with_shares(
    collections: &SnapshotCollections<'_>,
    target: &ResourceTarget,
    shares: &str,
    receipt: Option<(&str, &AgentCommandId)>,
) -> (SnapshotRoot, Vec<Document>) {
    let route = snapshot_route(target);
    let mut pipeline = plan_joins(collections, &route);
    let (fixed, max_docs) = snapshot_row_bounds(receipt.is_some());
    let share_limit = (max_docs - fixed) as i64;
    let shares_lookup = match route.root {
        SnapshotRoot::Sandbox => doc! { "$lookup": {
            "from": shares,
            "pipeline": [
                { "$match": {
                    "sandbox_id": route.id,
                    "revoked": false,
                    "selector_kind": "sandbox",
                    "selector_id": route.id,
                } },
                { "$sort": { "_id": 1 } },
                { "$limit": share_limit },
            ],
            "as": "shares",
        } },
        SnapshotRoot::Agent | SnapshotRoot::Workspace | SnapshotRoot::Worktree => {
            let sandbox = doc! {
                "selector_kind": "sandbox",
                "$expr": scalar_or_array_eq("$selector_id", "$$sbx_id"),
            };
            let selector = if matches!(route.root, SnapshotRoot::Agent) {
                doc! { "$or": [sandbox, { "selector_kind": "agent", "selector_id": route.id }] }
            } else {
                sandbox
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

// formal: core — Compare a stored selector as a list or as one identifier. | BSON | Encode the planned operators and operands in the fixed condition. | rules::stored_selector_plan
fn scalar_or_array_eq(field: &str, expected: &str) -> Document {
    let plan = stored_selector_plan(field, expected);
    doc! { "$cond": [
        { (plan.list_test.0): plan.list_test.1 },
        { (plan.in_list.0): plan.in_list.1.to_vec() },
        { (plan.single.0): plan.single.1.to_vec() },
    ] }
}

// formal: blocked — Encode the retained lineage route. | BSON | bson::doc!, Document and format! assemble the aggregation stages for the proved snapshot_route. | store_snapshot::lineage_plans_select_the_exact_root_and_joins
fn plan_joins(collections: &SnapshotCollections<'_>, route: &SnapshotRoute<'_>) -> Vec<Document> {
    let mut wrapped = Document::new();
    wrapped.insert(route.root_field, "$$ROOT");
    let mut pipeline = vec![doc! {"$match":{"_id":route.id}}];
    match route.root {
        SnapshotRoot::Sandbox => pipeline.push(sandbox_sidecar_projection()),
        SnapshotRoot::Agent => pipeline.push(agent_sidecar_projection()),
        SnapshotRoot::Worktree | SnapshotRoot::Workspace => {}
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
    pipeline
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
// formal: core — Keep the rollback receipt fields only under the planned condition and remove the other sidecars. | BSON | Encode the planned operators, request fields and receipt fields in the fixed stage. | rules::rollback_receipt_plan
fn sandbox_sidecar_projection() -> Document {
    let plan = rollback_receipt_plan();
    let conditions: Vec<Document> = plan
        .conditions
        .into_iter()
        .map(|(operator, path)| {
            doc! { (operator): [{ "$ifNull": [path, Bson::Null] }, Bson::Null] }
        })
        .collect();
    let keep_rollback_receipt = doc! { "$and": conditions };
    let rollback_field = |field: &str| {
        doc! { "$cond": [keep_rollback_receipt.clone(), format!("${field}"), "$$REMOVE"] }
    };
    let [terminal, result, target, phase] = plan.retained;
    doc! { "$set": {
        "warm_pool_v2_claim_guard": "$$REMOVE",
        (terminal): rollback_field(terminal),
        (result): rollback_field(result),
        (target): rollback_field(target),
        "op_image_update_rollback": "$$REMOVE",
        "op_image_update_target_dispatch": "$$REMOVE",
        (phase): rollback_field(phase),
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
// formal: blocked — Encode the Agent cohort match and ancestry rows. | BSON | BSON macro and BTreeSet iteration encode the supplied unique sorted IDs. snapshot_route proves the Agent lineage plan. | store_snapshot::observation_queries_keep_the_cohort_and_budgets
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
