use bson::{doc, Bson, Document};
use cma_access::{
    store_inventory::{frame, plan, plan_parents, AgentInventoryKey},
    store_snapshot::SnapshotCollections,
};
use cma_types::{resource_access::ResourceTarget, AgentId, SandboxId, WorkspaceId};

const COLLECTIONS: SnapshotCollections<'_> = SnapshotCollections {
    agents: "agents",
    worktrees: "trees",
    workspaces: "spaces",
    sandboxes: "boxes",
    resource_policies: "policies",
};

fn union(stage: &Document) -> (&str, &[Bson]) {
    let spec = stage.get_document("$unionWith").unwrap();
    (
        spec.get_str("coll").unwrap(),
        spec.get_array("pipeline").unwrap(),
    )
}

#[test]
fn inventory_plan_preserves_authority_query_shape() {
    let empty = doc! {"$match":{"_id":{"$in":[]}}};
    for captured in [false, true] {
        assert_eq!(
            plan(&COLLECTIONS, "shares", &[], captured),
            std::slice::from_ref(&empty)
        );
    }
    let keys = [
        AgentInventoryKey {
            id: "agt_2",
            sandbox_id: "sbx_a",
            workspace_id: "ws_a",
            worktree_id: "tree_2",
        },
        AgentInventoryKey {
            id: "agt_3",
            sandbox_id: "sbx_b",
            workspace_id: "ws_b",
            worktree_id: "tree_3",
        },
        AgentInventoryKey {
            id: "agt_1",
            sandbox_id: "sbx_a",
            workspace_id: "ws_a",
            worktree_id: "tree_1",
        },
    ];
    let reread = plan(&COLLECTIONS, "shares", &keys, false);
    let captured = plan(&COLLECTIONS, "shares", &keys, true);
    assert_eq!(
        reread[0],
        doc! {"$match":{"_id":{"$in":["agt_1","agt_2","agt_3"]}}}
    );
    assert_eq!(reread[2], doc! {"$limit":3_i64});
    assert_eq!(captured[0], empty);
    assert_eq!(&reread[6..], &captured[1..]);
    assert_eq!(
        captured[1..]
            .iter()
            .map(|branch| union(branch).0)
            .collect::<Vec<_>>(),
        ["trees", "spaces", "boxes", "policies", "shares"]
    );
    assert_eq!(
        union(&captured[2]).1[0],
        Bson::Document(doc! {"$match":{"_id":{"$in":["ws_a","ws_b"]}}}),
    );
    let (_, shares) = union(&captured[5]);
    assert_eq!(shares[2], Bson::Document(doc! {"$limit":387_i64}));
    let sandbox_selector = doc! {"$and":[
        {"$in":["sandbox",{"$cond":[{"$isArray":"$selector_kind"},"$selector_kind",["$selector_kind"]]}]},
        {"$in":["$$sandbox",{"$cond":[{"$isArray":"$selector_id"},"$selector_id",["$selector_id"]]}]}
    ]};
    let agent_selector = doc! {"$and":[
        {"$in":["agent",{"$cond":[{"$isArray":"$selector_kind"},"$selector_kind",["$selector_kind"]]}]},
        {"$gt":[{"$size":{"$setIntersection":[
            {"$arrayElemAt":[{"$literal":[["agt_2","agt_1"],["agt_3"]]},"$$sandbox_index"]},
            {"$cond":[{"$isArray":"$selector_id"},"$selector_id",["$selector_id"]]}
        ]}},0]}
    ]};
    let expected_pair = doc! {"$anyElementTrue":[{"$map":{
        "input":{"$cond":[{"$isArray":"$sandbox_id"},"$sandbox_id",["$sandbox_id"]]},
        "as":"sandbox",
        "in":{"$let":{
            "vars":{"sandbox_index":{"$indexOfArray":[{"$literal":["sbx_a","sbx_b"]},"$$sandbox"]}},
            "in":{"$cond":[{"$gte":["$$sandbox_index",0]},{"$or":[sandbox_selector,agent_selector]},false]}
        }}
    }}]};
    assert_eq!(
        shares[0],
        Bson::Document(doc! {"$match":{
            "sandbox_id":{"$in":["sbx_a","sbx_b"]},
            "revoked":false,
            "selector_kind":{"$in":["agent","sandbox"]},
            "selector_id":{"$in":["sbx_a","sbx_b","agt_2","agt_1","agt_3"]},
            "$expr":expected_pair
        }}),
    );
    assert_eq!(
        frame("agent"),
        [
            doc! {"$project":{"_id":0,"frames":{"$cond":[
                {"$gt":[{"$bsonSize":"$$ROOT"},16_776_960_i32]},
                [{"personal_inventory_source":"agent"},"$$ROOT"],
                [{"personal_inventory_source":"agent","value":"$$ROOT"}]
            ]}}},
            doc! {"$unwind":"$frames"},
            doc! {"$replaceWith":"$frames"},
        ]
    );
}

#[test]
fn inventory_parent_plan_keeps_order_and_selector_bounds() {
    let workspace = ResourceTarget::Workspace {
        workspace_id: WorkspaceId("ws_a".into()),
    };
    let sandbox = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sbx_b".into()),
    };
    let agent = ResourceTarget::Agent {
        agent_id: AgentId("agt_1".into()),
    };
    assert_eq!(plan_parents(&COLLECTIONS, "shares", &[]), Some(vec![]));
    assert_eq!(plan_parents(&COLLECTIONS, "shares", &[agent]), None);
    assert_eq!(
        plan_parents(
            &COLLECTIONS,
            "shares",
            &[sandbox.clone(), workspace.clone(), sandbox.clone()]
        ),
        None
    );
    let branches = plan_parents(&COLLECTIONS, "shares", &[workspace, sandbox]).unwrap();
    assert_eq!(
        branches
            .iter()
            .map(|branch| union(branch).0)
            .collect::<Vec<_>>(),
        ["spaces", "spaces", "boxes", "boxes"]
    );
    for (index, (id, parent_field)) in [("ws_a", "$record.sandbox_id"), ("sbx_b", "$_id")]
        .into_iter()
        .enumerate()
    {
        let (_, lineage) = union(&branches[index * 2]);
        let (_, shares) = union(&branches[index * 2 + 1]);
        assert_eq!(lineage[0], Bson::Document(doc! {"$match":{"_id":id}}));
        assert_eq!(shares[0], Bson::Document(doc! {"$match":{"_id":id}}));
        assert_eq!(
            shares[1],
            Bson::Document(doc! {"$project":{"_id":0,"parent":parent_field}})
        );
        assert_eq!(
            shares[2],
            Bson::Document(doc! {"$lookup":{
                "from":"shares","localField":"parent","foreignField":"sandbox_id","as":"shares",
                "let":{"parent":"$parent"},
                "pipeline":[
                    {"$match":{"revoked":false,"selector_kind":"sandbox","$expr":{"$cond":[
                        {"$isArray":"$selector_id"},{"$in":["$$parent","$selector_id"]},{"$eq":["$selector_id","$$parent"]}
                    ]}}},
                    {"$sort":{"_id":1}},{"$limit":129_i64}
                ]
            }}),
        );
        for (pipeline, kind) in [(lineage, "lineage"), (shares, "shares")] {
            let label = format!("parent_{index}_{kind}");
            assert_eq!(
                pipeline[pipeline.len() - 3],
                Bson::Document(doc! {"$project":{"_id":0,"frames":{"$cond":[
                    {"$gt":[{"$bsonSize":"$$ROOT"},16_776_960_i32]},
                    [{"personal_inventory_source":&label},"$$ROOT"],
                    [{"personal_inventory_source":&label,"value":"$$ROOT"}]
                ]}}}),
            );
        }
    }
}

#[test]
fn sandbox_fence_plan_preserves_source_projection_and_bounds() {
    use cma_access::store_inventory::plan_sandbox_fence;

    assert_eq!(
        plan_sandbox_fence("policies", "shares", &["sbx_a"; 202]),
        None
    );
    let (pipeline, cap, batch) =
        plan_sandbox_fence("policies", "shares", &["sbx_b", "sbx_a"]).unwrap();
    assert_eq!((cap, batch), (258, 328));
    assert_eq!(
        pipeline[0],
        doc! {"$match":{"_id":{"$in":["sbx_b","sbx_a"]}}}
    );
    assert_eq!(
        pipeline[1],
        doc! {"$project":{
            "_id":0,"personal_inventory_source":{"$literal":"sandbox"},
            "value":{
                "_id":"$_id","document_schema_version":"$document_schema_version",
                "retained_sandbox_quarantine":"$retained_sandbox_quarantine",
                "owner":"$owner","status":"$status","revision":"$revision",
                "record":{"id":"$record.id","owner":"$record.owner","created_at":"$record.created_at","status":"$record.status","revision":"$record.revision"}
            }
        }}
    );
    let (collection, policy) = union(&pipeline[2]);
    assert_eq!(collection, "policies");
    assert_eq!(
        policy[0],
        Bson::Document(doc! {"$match":{"_id":{"$in":["sbx_b","sbx_a"]}}})
    );
    let (collection, shares) = union(&pipeline[3]);
    assert_eq!(collection, "shares");
    assert_eq!(
        shares[0],
        Bson::Document(doc! {"$match":{
            "sandbox_id":{"$in":["sbx_b","sbx_a"]},"revoked":false,"selector_kind":"sandbox"
        }})
    );
    assert_eq!(shares[1], Bson::Document(doc! {"$limit":259_i64}));
    assert_eq!(shares[4], Bson::Document(doc! {"$replaceWith":"$frames"}));
}
#[test]
fn inventory_read_bounds_preserve_inclusive_and_exclusive_limits() {
    use cma_access::{
        store_inventory::{inventory_fence_count_allowed, sandbox_fence_shares_allowed},
        store_snapshot::{
            active_shares_allowed, observation_shares_allowed, parent_inventory_rows_allowed,
            ParentInventoryRows,
        },
    };

    assert!(inventory_fence_count_allowed(201));
    assert!(!inventory_fence_count_allowed(202));
    assert!(sandbox_fence_shares_allowed(2, 258));
    assert!(!sandbox_fence_shares_allowed(2, 259));
    assert!(observation_shares_allowed(2, 257));
    assert!(!observation_shares_allowed(2, 258));
    assert!(active_shares_allowed(128));
    assert!(!active_shares_allowed(129));
    assert!(parent_inventory_rows_allowed(
        ParentInventoryRows::Ancestry,
        6
    ));
    assert!(!parent_inventory_rows_allowed(
        ParentInventoryRows::Ancestry,
        7
    ));
    assert!(parent_inventory_rows_allowed(
        ParentInventoryRows::Shares,
        129
    ));
    assert!(!parent_inventory_rows_allowed(
        ParentInventoryRows::Shares,
        130
    ));
}
