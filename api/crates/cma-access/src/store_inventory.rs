//! Aggregation plans for fenced personal inventory reads.
use std::collections::{BTreeMap, BTreeSet};

use bson::{doc, Document};
use cma_types::resource_access::ResourceTarget;

use crate::rules::{
    inventory_agent_source, inventory_inline_row_limit, inventory_parent_count_allowed,
    inventory_share_scan_limit, parent_share_route, sandbox_fence_bounds, InventoryAgentSource,
};
use crate::store_snapshot::{self, SnapshotCollections, SnapshotRoot};

pub use crate::rules::{inventory_fence_count_allowed, sandbox_fence_shares_allowed};

/// Keys projected from each selected Agent, in the caller's original order.
pub struct AgentInventoryKey<'a> {
    pub id: &'a str,
    pub sandbox_id: &'a str,
    pub workspace_id: &'a str,
    pub worktree_id: &'a str,
}

/// Build the ancestry and share reads in the supplied snapshot.
// formal: blocked — Build batched evidence queries from exact parent keys. | BSON | bson::doc!, BTreeMap and BTreeSet encode the sorted collections and filters. inventory_agent_source and inventory_share_scan_limit prove the source and bounded share scan. | store_inventory::inventory_plan_preserves_authority_query_shape
pub fn plan(
    store: &SnapshotCollections<'_>,
    shares_collection: &str,
    agents: &[AgentInventoryKey<'_>],
    captured: bool,
) -> Vec<Document> {
    let empty = || doc! {"$match":{"_id":{"$in":[]}}};
    let limit = agents.len();
    let mut pipeline = match inventory_agent_source(limit, captured) {
        InventoryAgentSource::Empty => return vec![empty()],
        InventoryAgentSource::Captured => vec![empty()],
        InventoryAgentSource::Read => {
            let filter = ids(agents.iter().map(|agent| agent.id));
            let mut rows = selection(filter, limit);
            rows.extend(frame("agent"));
            rows
        }
    };
    // These identifiers are candidate hints only. Complete current records are
    // fetched on this snapshot; every Agent must still equal its selected row,
    // and every parent relationship is revalidated before anything is released.
    let mut parents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for agent in agents {
        parents.entry(agent.sandbox_id).or_default().push(agent.id);
    }
    let sandbox_ids = doc! {"_id":{"$in":parents.keys().copied().collect::<Vec<_>>()}};
    for (kind, filter, collection) in [
        (
            "worktree",
            ids(agents.iter().map(|a| a.worktree_id)),
            store.worktrees,
        ),
        (
            "workspace",
            ids(agents.iter().map(|a| a.workspace_id)),
            store.workspaces,
        ),
        ("sandbox", sandbox_ids.clone(), store.sandboxes),
        ("policy", sandbox_ids, store.resource_policies),
    ] {
        let mut branch = selection(filter, limit);
        branch.extend(frame(kind));
        pipeline.push(doc! {"$unionWith":{"coll":collection,"pipeline":branch}});
    }
    let share_limit =
        inventory_share_scan_limit(limit).expect("Agent inventory uses bounded batches");
    let mut shares = selection(share_filter(parents), share_limit);
    shares.extend(frame("share"));
    pipeline.push(doc! {"$unionWith":{"coll":shares_collection,"pipeline":shares}});
    pipeline
}

// formal: blocked — Pair candidate Agent IDs with their actual Sandbox. | BSON | BTreeMap supplies each unique sorted Sandbox with its original Agent IDs, and bson::doc! expresses that membership test inside MongoDB. The literal boundary case pins the full same-Sandbox filter. | store_inventory::inventory_plan_preserves_authority_query_shape
fn share_filter(parents: BTreeMap<&str, Vec<&str>>) -> Document {
    let (sandboxes, agent_ids): (Vec<_>, Vec<_>) = parents.into_iter().unzip();
    let selectors: Vec<_> = sandboxes
        .iter()
        .chain(agent_ids.iter().flatten())
        .copied()
        .collect();
    // Use resource_share_selector to narrow both parent and selector
    // candidates. Check their exact pairing before the limit.
    //
    // Query equality also matches an element of a malformed array. Preserve
    // those matches so the full share decoder can refuse the record.
    let values = |field: &str| doc! {"$cond":[{"$isArray":field},field,[field]]};
    let selector_kinds = values("$selector_kind");
    let selector_ids = values("$selector_id");
    let sandbox_selector = doc! {"$and":[
        {"$in":["sandbox",&selector_kinds]},
        {"$in":["$$sandbox",&selector_ids]}
    ]};
    let agents_in_sandbox = doc! {"$arrayElemAt":[{"$literal":agent_ids},"$$sandbox_index"]};
    let agent_selector = doc! {"$and":[
        {"$in":["agent",selector_kinds]},
        {"$gt":[{"$size":{"$setIntersection":[agents_in_sandbox,selector_ids]}},0]}
    ]};
    let exact_pair = doc! {"$anyElementTrue":[{"$map":{
        "input":values("$sandbox_id"),
        "as":"sandbox",
        "in":{"$let":{
            "vars":{"sandbox_index":{"$indexOfArray":[{"$literal":&sandboxes},"$$sandbox"]}},
            "in":{"$cond":[
                {"$gte":["$$sandbox_index",0]},
                {"$or":[sandbox_selector,agent_selector]},
                false
            ]}
        }}
    }}]};
    doc! {
        "sandbox_id":{"$in":sandboxes},
        "revoked":false,
        "selector_kind":{"$in":["agent","sandbox"]},
        "selector_id":{"$in":selectors},
        "$expr":exact_pair
    }
}

// formal: no decision — Encode the supplied filter, stable sort, and limit.
fn selection(filter: Document, limit: usize) -> Vec<Document> {
    vec![
        doc! {"$match":filter},
        doc! {"$sort":{"_id":1}},
        doc! {"$limit":limit as i64},
    ]
}

// formal: blocked — Deduplicate and sort the supplied keys. | BTreeSet | Collecting the BTreeSet supplies the distinct sorted keys for the BSON filter. The exact native set projection is boundary-tested. | store_inventory::inventory_plan_preserves_authority_query_shape
fn ids<'a>(values: impl Iterator<Item = &'a str>) -> Document {
    doc! {"_id":{"$in":values.collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()}}
}

// formal: core — Encode fixed aggregation stages and the exact inline-row limit. | rules::inventory_inline_row_limit
pub fn frame(kind: &str) -> [Document; 3] {
    [
        doc! {"$project":{"_id":0,"frames":frames(kind,"$$ROOT")}},
        doc! {"$unwind":"$frames"},
        doc! {"$replaceWith":"$frames"},
    ]
}

// formal: blocked — Emit a separate source tag only above the BSON inline limit. | BSON | bson::doc! encodes the conditional Mongo expression over the supplied row. inventory_inline_row_limit proves the threshold. | store_inventory::inventory_plan_preserves_authority_query_shape
fn frames(kind: &str, source: &str) -> Document {
    // Most records use one tagged row. Near Mongo's BSON ceiling, put the tag
    // in a separate row so the original record still fits without truncation.
    doc! {"$cond":[
        {"$gt":[{"$bsonSize":source},inventory_inline_row_limit()]},
        [{"personal_inventory_source":kind},source],
        [{"personal_inventory_source":kind,"value":source}]
    ]}
}

/// Build lineage and active Sandbox-share reads for explicit inventory parents.
// formal: blocked — Encode parent lineage and share rows in request order. | BSON | bson::doc! and format! encode the per-parent union branches. inventory_parent_count_allowed and parent_share_route prove the bound, target, exact ID, and parent field. | store_inventory::inventory_parent_plan_keeps_order_and_selector_bounds
pub fn plan_parents(
    store: &SnapshotCollections<'_>,
    shares_collection: &str,
    parents: &[ResourceTarget],
) -> Option<Vec<Document>> {
    if !inventory_parent_count_allowed(parents.len()) {
        return None;
    }
    let share_limit = inventory_share_scan_limit(1).expect("one bounded Sandbox share scan") as i64;
    let mut result = Vec::new();
    for (index, target) in parents.iter().enumerate() {
        let (root, id, parent) = parent_share_route(target)?;
        let collection = match root {
            SnapshotRoot::Sandbox => store.sandboxes,
            SnapshotRoot::Workspace => store.workspaces,
            _ => unreachable!("only Sandbox and Workspace have parent-share routes"),
        };
        let (_, mut branch) = store_snapshot::plan(store, target);
        branch.extend(frame(&format!("parent_{index}_lineage")));
        result.push(doc! {"$unionWith":{"coll":collection,"pipeline":branch}});
        let mut branch = vec![
            doc! {"$match":{"_id":id}},
            doc! {"$project":{"_id":0,"parent":parent}},
            doc! {"$lookup":{
                "from":shares_collection,"localField":"parent","foreignField":"sandbox_id","as":"shares","let":{"parent":"$parent"},
                "pipeline":[{"$match":{"revoked":false,"selector_kind":"sandbox","$expr":{"$cond":[{"$isArray":"$selector_id"},{"$in":["$$parent","$selector_id"]},{"$eq":["$selector_id","$$parent"]}]}}},{"$sort":{"_id":1}},{"$limit":share_limit}]
            }},
            doc! {"$unwind":"$shares"},
            doc! {"$replaceWith":"$shares"},
        ];
        branch.extend(frame(&format!("parent_{index}_shares")));
        result.push(doc! {"$unionWith":{"coll":collection,"pipeline":branch}});
    }
    Some(result)
}

/// Build the fresh personal Sandbox fence query. The cap in the returned
/// tuple is for decoded share rows; Mongo reads one extra row to detect overflow.
// formal: blocked — Frame Sandbox, policy and Sandbox-share source rows. | BSON | bson::doc! encodes the exact scalar projection and indexed share filter. sandbox_fence_bounds proves the maximum cohort, share cap, query lookahead and cursor size. | store_inventory::sandbox_fence_plan_preserves_source_projection_and_bounds
pub fn plan_sandbox_fence(
    policies: &str,
    shares: &str,
    ids: &[&str],
) -> Option<(Vec<Document>, usize, u32)> {
    let (share_cap, share_limit, batch_size) = sandbox_fence_bounds(ids.len())?;
    // Project only the authoritative scalar fields checked by the release fence
    // so MongoDB does not compute $bsonSize or transfer full Sandbox profiles
    // a second time per GET /api/v1/sandboxes request.
    let mut pipeline = vec![
        doc! { "$match": { "_id": { "$in": ids } } },
        doc! { "$project": {
            "_id": 0,
            "personal_inventory_source": { "$literal": "sandbox" },
            "value": {
                "_id": "$_id",
                "document_schema_version": "$document_schema_version",
                "retained_sandbox_quarantine": "$retained_sandbox_quarantine",
                "owner": "$owner",
                "status": "$status",
                "revision": "$revision",
                "record": {
                    "id": "$record.id",
                    "owner": "$record.owner",
                    "created_at": "$record.created_at",
                    "status": "$record.status",
                    "revision": "$record.revision",
                },
            },
        } },
    ];

    let mut policy_branch = vec![doc! { "$match": { "_id": { "$in": ids } } }];
    policy_branch.extend(frame("policy"));
    pipeline.push(doc! { "$unionWith": {
        "coll": policies,
        "pipeline": policy_branch,
    } });

    // Match the leading prefix of resource_share_selector
    // { sandbox_id, revoked, selector_kind, selector_id } without a second
    // $in on selector_id that expands into N*N index bounds; exact
    // selector_id == sandbox_id equality is verified per decoded share below.
    let mut share_branch = vec![
        doc! { "$match": {
            "sandbox_id": { "$in": ids },
            "revoked": false,
            "selector_kind": "sandbox",
        } },
        doc! { "$limit": share_limit },
    ];
    share_branch.extend(frame("share"));
    pipeline.push(doc! { "$unionWith": {
        "coll": shares,
        "pipeline": share_branch,
    } });

    Some((pipeline, share_cap, batch_size))
}
