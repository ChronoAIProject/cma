use bson::{doc, Bson, Document};
use cma_access::store_snapshot::{
    lineage_fence_filter, lineage_fence_rows, plan, plan_with_shares, snapshot_row_bounds,
    SnapshotCollections, SnapshotRoot,
};
use cma_types::{
    ids::AgentCommandId, resource_access::ResourceTarget, AgentId, SandboxId, WorkspaceId,
    WorktreeId,
};

const COLLECTIONS: SnapshotCollections<'_> = SnapshotCollections {
    agents: "agent_rows",
    worktrees: "worktree_rows",
    workspaces: "workspace_rows",
    sandboxes: "sandbox_rows",
    resource_policies: "policy_rows",
};

fn lookup_sources(stages: &[Document]) -> Vec<(&str, &str, &str)> {
    stages
        .iter()
        .filter_map(|stage| stage.get_document("$lookup").ok())
        .map(|join| {
            (
                join.get_str("from").unwrap(),
                join.get_str("localField").unwrap(),
                join.get_str("as").unwrap(),
            )
        })
        .collect()
}

#[test]
fn ancestry_reads_only_the_requested_lineage() {
    use cma_access::store_snapshot::{snapshot_ancestry, SnapshotAncestryError};

    let agent = ResourceTarget::Agent {
        agent_id: AgentId("agt_1".into()),
    };
    let tree = ResourceTarget::Worktree {
        worktree_id: WorktreeId("tree_1".into()),
    };
    let workspace = ResourceTarget::Workspace {
        workspace_id: WorkspaceId("workspace_1".into()),
    };
    let sandbox = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sandbox_1".into()),
    };
    let rows = [11, 22, 33, 44, 55, 66];
    for (target, expected) in [
        (&agent, (Some(&11), Some(&22), Some(&33))),
        (&tree, (None, Some(&22), Some(&33))),
        (&workspace, (None, None, Some(&33))),
        (&sandbox, (None, None, None)),
    ] {
        let value = snapshot_ancestry(target, &rows).unwrap();
        assert_eq!((value.agent, value.worktree, value.workspace), expected);
        assert_eq!((value.sandbox, value.assigned, value.policy), (&44, &55, &66));
    }
    assert_eq!(
        snapshot_ancestry(&agent, &rows[..0]).unwrap_err(),
        SnapshotAncestryError::NotFound
    );
    for malformed in [&rows[..5], &[11, 22, 33, 44, 55, 66, 77][..]] {
        assert_eq!(
            snapshot_ancestry(&agent, malformed).unwrap_err(),
            SnapshotAncestryError::Corrupt
        );
    }
}

#[test]
fn lineage_plans_select_the_exact_root_and_joins() {
    for (target, root, id, field, expected) in [
        (
            ResourceTarget::Agent {
                agent_id: AgentId("agt_1".into()),
            },
            SnapshotRoot::Agent,
            "agt_1",
            "agent",
            vec![
                ("worktree_rows", "agent.record.worktree_id", "worktree"),
                (
                    "workspace_rows",
                    "worktree.record.workspace_id",
                    "workspace",
                ),
                ("sandbox_rows", "workspace.record.sandbox_id", "sandbox"),
                ("policy_rows", "sandbox._id", "policy"),
            ],
        ),
        (
            ResourceTarget::Worktree {
                worktree_id: WorktreeId("wkt_1".into()),
            },
            SnapshotRoot::Worktree,
            "wkt_1",
            "worktree",
            vec![
                (
                    "workspace_rows",
                    "worktree.record.workspace_id",
                    "workspace",
                ),
                ("sandbox_rows", "workspace.record.sandbox_id", "sandbox"),
                ("agent_rows", "worktree.record.agent_id", "assigned"),
                ("policy_rows", "sandbox._id", "policy"),
            ],
        ),
        (
            ResourceTarget::Workspace {
                workspace_id: WorkspaceId("wks_1".into()),
            },
            SnapshotRoot::Workspace,
            "wks_1",
            "workspace",
            vec![
                ("sandbox_rows", "workspace.record.sandbox_id", "sandbox"),
                ("policy_rows", "sandbox._id", "policy"),
            ],
        ),
        (
            ResourceTarget::Sandbox {
                sandbox_id: SandboxId("sbx_1".into()),
            },
            SnapshotRoot::Sandbox,
            "sbx_1",
            "sandbox",
            vec![("policy_rows", "sandbox._id", "policy")],
        ),
    ] {
        let (actual, stages) = plan(&COLLECTIONS, &target);
        assert_eq!(actual, root);
        assert_eq!(stages[0], doc! {"$match":{"_id":id}});
        let wrapped = [(field.to_owned(), Bson::String("$$ROOT".into()))]
            .into_iter()
            .collect::<Document>();
        assert!(stages.contains(&doc! {"$replaceWith":wrapped}));
        assert_eq!(lookup_sources(&stages), expected);
        assert!(stages
            .iter()
            .filter_map(|stage| stage.get_document("$lookup").ok())
            .all(|lookup| lookup.get_array("pipeline").unwrap()[0]
                == Bson::Document(doc! {"$limit":1})));
        assert_eq!(
            &stages[stages.len() - 3..],
            &[
                doc! {"$project":{"_id":0,"records":[
                    {"$ifNull":["$agent",{}]}, {"$ifNull":["$worktree",{}]},
                    {"$ifNull":["$workspace",{}]}, {"$ifNull":["$sandbox",{}]},
                    {"$ifNull":["$assigned",{}]}, {"$ifNull":["$policy",{}]}
                ]}},
                doc! {"$unwind":"$records"},
                doc! {"$replaceWith":"$records"},
            ],
        );
    }
}

#[test]
fn share_and_receipt_plans_preserve_filters_limits_and_output_rows() {
    let agent = ResourceTarget::Agent {
        agent_id: AgentId("agt_1".into()),
    };
    let command = AgentCommandId("cmd_1".into());
    let (root, stages) = plan_with_shares(
        &COLLECTIONS,
        &agent,
        "share_rows",
        Some(("commands", &command)),
    );
    assert_eq!(root, SnapshotRoot::Agent);
    assert_eq!(snapshot_row_bounds(true), (7, 136));
    assert_eq!(snapshot_row_bounds(false), (6, 135));
    assert_eq!(
        &stages[stages.len() - 5..],
        &[
            doc! {"$lookup":{
                "from":"share_rows", "localField":"sandbox._id", "foreignField":"sandbox_id",
                "let":{"sbx_id":"$sandbox._id"},
                "pipeline":[
                    {"$match":{"revoked":false,"$expr":{"$eq":[{"$type":"$$sbx_id"},"string"]}}},
                    {"$match":{"$or":[
                        {"selector_kind":"sandbox","$expr":{"$cond":[
                            {"$isArray":"$selector_id"},{"$in":["$$sbx_id","$selector_id"]},
                            {"$eq":["$selector_id","$$sbx_id"]}
                        ]}},
                        {"selector_kind":"agent","selector_id":"agt_1"}
                    ]}},
                    {"$sort":{"_id":1}}, {"$limit":129_i64}
                ], "as":"shares"
            }},
            doc! {"$lookup":{"from":"commands","pipeline":[{"$match":{"_id":"cmd_1"}}],"as":"receipt"}},
            doc! {"$project":{"_id":0,"records":{"$concatArrays":[[
                {"$ifNull":["$agent",{}]}, {"$ifNull":["$worktree",{}]},
                {"$ifNull":["$workspace",{}]}, {"$ifNull":["$sandbox",{}]},
                {"$ifNull":["$assigned",{}]}, {"$ifNull":["$policy",{}]},
                {"$ifNull":[{"$first":"$receipt"},{}]}
            ],{"$ifNull":["$shares",[]]}]}}},
            doc! {"$unwind":"$records"},
            doc! {"$replaceWith":"$records"},
        ],
    );

    let sandbox = ResourceTarget::Sandbox {
        sandbox_id: SandboxId("sbx_1".into()),
    };
    let (_, stages) = plan_with_shares(&COLLECTIONS, &sandbox, "share_rows", None);
    assert_eq!(
        &stages[stages.len() - 4..],
        &[
            doc! {"$lookup":{"from":"share_rows","pipeline":[
                {"$match":{"sandbox_id":"sbx_1","revoked":false,"selector_kind":"sandbox","selector_id":"sbx_1"}},
                {"$sort":{"_id":1}}, {"$limit":129_i64}
            ],"as":"shares"}},
            doc! {"$project":{"_id":0,"records":{"$concatArrays":[[
                {"$ifNull":["$agent",{}]}, {"$ifNull":["$worktree",{}]},
                {"$ifNull":["$workspace",{}]}, {"$ifNull":["$sandbox",{}]},
                {"$ifNull":["$assigned",{}]}, {"$ifNull":["$policy",{}]}
            ],{"$ifNull":["$shares",[]]}]}}},
            doc! {"$unwind":"$records"},
            doc! {"$replaceWith":"$records"},
        ],
    );
}

#[test]
fn observation_queries_keep_the_cohort_and_budgets() {
    use cma_access::store_snapshot::{
        inventory_share_scan_limit, observation_budget, observation_cohort, observation_lineage,
        observation_shares, ObservationCohort,
    };
    use std::collections::BTreeSet;

    assert!(matches!(observation_cohort(0), ObservationCohort::Empty));
    assert!(matches!(observation_cohort(100), ObservationCohort::Read));
    assert!(matches!(
        observation_cohort(101),
        ObservationCohort::OverCapacity
    ));
    assert_eq!(observation_budget(67_108_863, 1), Some(67_108_864));
    assert_eq!(observation_budget(67_108_863, 2), None);
    assert_eq!(inventory_share_scan_limit(2), Some(258));

    let agents = BTreeSet::from(["agt_b", "agt_a", "agt_b"]);
    let lineage = observation_lineage(&COLLECTIONS, &AgentId("agt_b".into()), &agents);
    assert_eq!(
        lineage[0],
        doc! {"$match":{"_id":{"$in":["agt_a","agt_b"]}}}
    );
    assert_eq!(
        &lineage[lineage.len() - 2..],
        [
            doc! {"$unwind":"$records"},
            doc! {"$replaceWith":"$records"},
        ]
    );
    let roots = BTreeSet::from(["sbx_b", "sbx_a"]);
    assert_eq!(
        observation_shares(&roots, &agents),
        doc! {"revoked":false,"$or":[
            {"selector_kind":"sandbox","selector_id":{"$in":["sbx_a","sbx_b"]}},
            {"selector_kind":"agent","selector_id":{"$in":["agt_a","agt_b"]}}
        ]}
    );
}

#[test]
fn lineage_fences_preserve_order_bounds_and_agent_schemas() {
    let rows = lineage_fence_rows(
        ("sandbox", 3),
        Some(("workspace", 5)),
        None,
        Some(("agent", i64::MAX as u64)),
    );
    assert_eq!(
        rows,
        [
            (SnapshotRoot::Sandbox, Some(("sandbox", 3))),
            (SnapshotRoot::Workspace, Some(("workspace", 5))),
            (SnapshotRoot::Worktree, None),
            (
                SnapshotRoot::Agent,
                Some(("agent", 9_223_372_036_854_775_807))
            ),
        ]
    );
    assert_eq!(
        lineage_fence_rows(("sandbox", 1), None, Some(("worktree", 2)), None),
        [
            (SnapshotRoot::Sandbox, Some(("sandbox", 1))),
            (SnapshotRoot::Workspace, None),
            (SnapshotRoot::Worktree, Some(("worktree", 2))),
            (SnapshotRoot::Agent, None),
        ]
    );
    assert_eq!(
        lineage_fence_filter("sandbox", 3, 7, false),
        Some(doc! {"_id": "sandbox", "revision": 3_i64, "document_schema_version": 7_i64})
    );
    assert_eq!(
        lineage_fence_filter("agent", 9_223_372_036_854_775_807, 7, true),
        Some(
            doc! {"_id": "agent", "revision": 9_223_372_036_854_775_807_i64,
            "document_schema_version": {"$in": [7_i64, 2_i64]}}
        )
    );
    assert_eq!(
        lineage_fence_filter("agent", 9_223_372_036_854_775_808, 7, true),
        None
    );
}
#[test]
fn snapshot_read_keeps_receipt_and_share_bounds() {
    use cma_access::store_snapshot::{snapshot_fixed_rows_present, snapshot_query_rows_allowed};

    assert!(snapshot_query_rows_allowed(false, 135));
    assert!(!snapshot_query_rows_allowed(false, 136));
    assert!(snapshot_query_rows_allowed(true, 136));
    assert!(!snapshot_query_rows_allowed(true, 137));
    assert!(!snapshot_fixed_rows_present(false, 5));
    assert!(snapshot_fixed_rows_present(false, 6));
    assert!(!snapshot_fixed_rows_present(true, 6));
    assert!(snapshot_fixed_rows_present(true, 7));
}

#[test]
fn snapshot_layout_keeps_ancestry_receipt_and_shares_distinct() {
    use cma_access::store_snapshot::{snapshot_row_layout, SnapshotRowLayout};
    use cma_types::ids::AgentCommandId;

    let command = AgentCommandId("command".into());
    assert_eq!(snapshot_row_layout(None, 0), SnapshotRowLayout::NotFound);
    assert_eq!(snapshot_row_layout(Some(&command), 0), SnapshotRowLayout::NotFound);
    assert_eq!(snapshot_row_layout(None, 5), SnapshotRowLayout::Corrupt);
    assert_eq!(snapshot_row_layout(Some(&command), 6), SnapshotRowLayout::Corrupt);
    for rows in [6, 7, 134, 135] {
        assert_eq!(
            snapshot_row_layout(None, rows),
            SnapshotRowLayout::Rows {
                receipt_index: None,
                share_start: 6,
            }
        );
    }
    for rows in [7, 8, 135, 136] {
        assert_eq!(
            snapshot_row_layout(Some(&command), rows),
            SnapshotRowLayout::Rows {
                receipt_index: Some(6),
                share_start: 7,
            }
        );
    }
}

#[test]
fn snapshot_roots_apply_only_their_own_sidecar_projection() {
    for (target, sidecar) in [
        (
            ResourceTarget::Sandbox {
                sandbox_id: SandboxId("sbx_1".into()),
            },
            Some(("op_rollback_proof", "agent_log_integrity_v1")),
        ),
        (
            ResourceTarget::Agent {
                agent_id: AgentId("agt_1".into()),
            },
            Some(("agent_log_integrity_v1", "op_rollback_proof")),
        ),
        (
            ResourceTarget::Workspace {
                workspace_id: WorkspaceId("wks_1".into()),
            },
            None,
        ),
        (
            ResourceTarget::Worktree {
                worktree_id: WorktreeId("wkt_1".into()),
            },
            None,
        ),
    ] {
        let (_, stages) = plan(&COLLECTIONS, &target);
        match sidecar {
            Some((present, absent)) => {
                let fields = stages[1].get_document("$set").unwrap();
                assert_eq!(fields.get_str(present).unwrap(), "$$REMOVE");
                assert!(!fields.contains_key(absent));
                assert!(stages[2].contains_key("$replaceWith"));
            }
            None => assert!(stages[1].contains_key("$replaceWith")),
        }
    }
}

#[test]
fn workspace_and_worktree_share_queries_use_only_the_joined_sandbox() {
    for target in [
        ResourceTarget::Workspace {
            workspace_id: WorkspaceId("wks_1".into()),
        },
        ResourceTarget::Worktree {
            worktree_id: WorktreeId("wkt_1".into()),
        },
    ] {
        let (_, stages) = plan_with_shares(&COLLECTIONS, &target, "share_rows", None);
        assert_eq!(
            stages[stages.len() - 4],
            doc! {"$lookup":{
                "from":"share_rows", "localField":"sandbox._id", "foreignField":"sandbox_id",
                "let":{"sbx_id":"$sandbox._id"},
                "pipeline":[
                    {"$match":{"revoked":false,"$expr":{"$eq":[{"$type":"$$sbx_id"},"string"]}}},
                    {"$match":{"selector_kind":"sandbox","$expr":{"$cond":[
                        {"$isArray":"$selector_id"},{"$in":["$$sbx_id","$selector_id"]},
                        {"$eq":["$selector_id","$$sbx_id"]}
                    ]}}},
                    {"$sort":{"_id":1}}, {"$limit":129_i64}
                ], "as":"shares"
            }}
        );
    }
}
