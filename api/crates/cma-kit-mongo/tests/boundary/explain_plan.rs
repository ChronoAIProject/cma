use cma_kit_mongo::explain_plan::{sanitize, verifies};
use mongodb::bson::doc;
use serde_json::json;

#[test]
fn projection_preserves_only_public_plan_fields() {
    let long = "A".repeat(65);
    let maximum = "A".repeat(64);
    let plan = doc! {
        "stage":"IXSCAN",
        "nodeType":"IGNORED",
        "planNodeId":7_i32,
        "indexName":"unapproved_index",
        "keyPattern":{"k":-1_i64,"tie":1_i32,"K":1,"zero":0,"far":2,"other":1},
        "sortPattern":{"tie":1_i64,"k":"-1"},
        "direction":&long,
        "queryPlan":{"nodeType":&maximum,"private":"internal","direction":"AB_09"},
        "shards":{"private-shard":{"stage":"a","private":"internal"}},
        "secret":"credential",
    };
    assert_eq!(
        sanitize(&plan, "expected", &["k", "tie", "zero", "far"]),
        json!({
            "stage":"IXSCAN",
            "plan_node_id":7,
            "index_name":"<redacted>",
            "key_pattern":{"k":-1,"tie":1},
            "sort_pattern":{"tie":1},
            "direction":"<redacted>",
            "query_plan":{"stage":maximum,"direction":"AB_09"},
            "shards":[{"stage":"<redacted>"}],
        }),
    );
    assert_eq!(
        sanitize(&doc! {"stage":"É","direction":""}, "expected", &[]),
        json!({"stage":"<redacted>","direction":""}),
    );
    let leaf = doc! {"stage":"IXSCAN","indexName":"expected"};
    let projected_leaf = json!({"stage":"IXSCAN","index_name":"expected"});
    for (wire, projected) in [
        ("inputStage", "input_stage"),
        ("outerStage", "outer_stage"),
        ("innerStage", "inner_stage"),
        ("queryPlan", "query_plan"),
        ("winningPlan", "winning_plan"),
        ("child", "child"),
    ] {
        let mut plan = doc! {"stage":"FETCH"};
        plan.insert(wire, leaf.clone());
        assert_eq!(
            sanitize(&plan, "expected", &[]),
            json!({"stage":"FETCH",(projected):projected_leaf}),
        );
    }
    for (wire, projected) in [
        ("inputStages", "input_stages"),
        ("children", "children"),
        ("shards", "shards"),
    ] {
        let mut plan = doc! {"stage":"SHARD_MERGE"};
        plan.insert(wire, vec![leaf.clone()]);
        assert_eq!(
            sanitize(&plan, "expected", &[]),
            json!({"stage":"SHARD_MERGE",(projected):[projected_leaf]}),
        );
    }
}

#[test]
fn verification_requires_every_recognized_branch() {
    let index = json!({"stage":"IXSCAN","index_name":"expected"});
    let distinct = json!({"stage":"DISTINCT_SCAN","index_name":"expected"});
    let express = json!({"stage":"EXPRESS_IXSCAN","index_name":"expected"});
    let branch = json!({"stage":"FETCH","input_stage":index});
    assert!(verifies(
        &json!({"stage":"SHARD_MERGE","shards":[branch,distinct,express]}),
        "expected",
    ));
    assert!(verifies(&json!({"winning_plan":index}), "expected"));
    for stage in [
        "LIMIT",
        "SKIP",
        "FETCH",
        "PROJECTION_SIMPLE",
        "PROJECTION_DEFAULT",
        "PROJECTION_COVERED",
        "SHARD_MERGE",
        "SINGLE_SHARD",
        "SHARDING_FILTER",
        "OR",
        "SORT_MERGE",
        "AND_HASH",
        "AND_SORTED",
    ] {
        assert!(
            verifies(&json!({"stage":stage,"child":index}), "expected"),
            "{stage}"
        );
    }
    for refused in [
        json!({"stage":"SORT","input_stage":index}),
        json!({"stage":"FETCH"}),
        json!({"stage":"IXSCAN","index_name":"other"}),
        json!({"stage":"IXSCAN"}),
        json!({"stage":"IXSCAN","index_name":"expected","child":null}),
        json!({"stage":"IXSCAN","index_name":"expected","incomplete":true}),
        json!({"stage":"SHARD_MERGE","shards":[]}),
        json!({"stage":"SHARD_MERGE","shards":[index,{"stage":"COLLSCAN"}]}),
        json!({"stage":"SHARD_MERGE","shards":[index,false]}),
        json!({"stage":"SHARD_MERGE","shards":{},"child":index}),
    ] {
        assert!(!verifies(&refused, "expected"), "{refused}");
    }
    for child in [
        "input_stage",
        "outer_stage",
        "inner_stage",
        "query_plan",
        "winning_plan",
        "child",
        "input_stages",
        "children",
        "shards",
    ] {
        let mut malformed = index.clone();
        malformed[child] = index.clone();
        assert!(!verifies(&malformed, "expected"), "{child}");
    }
    let malformed = sanitize(
        &doc! {"stage":"IXSCAN","indexName":"expected","inputStages":[false]},
        "expected",
        &[],
    );
    assert_eq!(malformed["incomplete"], true);
    assert!(!verifies(&malformed, "expected"));
}
