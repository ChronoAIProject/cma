use bson::doc;
use cma_kit_mongo::index_plan::{sanitize, verifies};
use serde_json::json;

#[test]
fn public_explain_projection_omits_unreviewed_values() {
    let projected = sanitize(
        &doc! {
            "stage": "SHARD_MERGE",
            "nodeType": "private spelling",
            "private": "redacted canary",
            "inputStage": {
                "stage": "IXSCAN", "indexName": "chosen", "planNodeId": 17,
                "keyPattern": {"ascending": 1_i32, "descending": -1_i64, "omitted": 1, "bad": 2},
            },
        },
        "chosen",
        &["ascending", "descending", "bad"],
    );
    assert_eq!(
        projected,
        json!({
            "stage": "SHARD_MERGE",
            "input_stage": {
                "stage": "IXSCAN", "index_name": "chosen", "plan_node_id": 17,
                "key_pattern": {"ascending": 1, "descending": -1},
            },
        })
    );
    assert!(verifies(&projected, "chosen"));
    for private in ["lower", "É", "raw-path"] {
        assert_eq!(
            sanitize(&doc! {"stage": private}, "chosen", &[])["stage"],
            "<redacted>"
        );
    }
    assert_eq!(
        sanitize(&doc! {"stage": "A".repeat(64)}, "chosen", &[])["stage"],
        "A".repeat(64)
    );
    assert_eq!(
        sanitize(&doc! {"stage": "A".repeat(65)}, "chosen", &[])["stage"],
        "<redacted>"
    );
}

#[test]
fn index_topology_requires_every_branch_to_use_the_expected_index() {
    let leaf = json!({"stage":"IXSCAN","index_name":"chosen"});
    assert!(verifies(&json!({"children":[leaf.clone()]}), "chosen"));
    assert!(verifies(
        &json!({"stage":"OR","children":[leaf.clone()]}),
        "chosen"
    ));
    assert!(!verifies(
        &json!({"stage":"SORT","children":[leaf.clone()]}),
        "chosen"
    ));
    assert!(!verifies(&json!({"stage":"OR","children":[]}), "chosen"));
    assert!(!verifies(
        &json!({"stage":"OR","children":[leaf, {"stage":"COLLSCAN"}]}),
        "chosen"
    ));
}
