use std::time::Duration;

use cma_core_store::turn_timeout_discovery::{index, query, read_candidate, Candidate, PAGE_SIZE};
use layer2_core::{sandbox::store::SandboxStoreError, AgentId};
use mongodb::{
    bson::{doc, Document},
    options::Hint,
};

const STATE: &str = "record.conversation.turn_timeout.disposition.state";
const DEADLINE: &str = "record.conversation.turn_timeout.deadline_at_ms";

#[test]
fn due_query_preserves_floor_index_and_cursor() {
    let cursor = Candidate {
        id: AgentId("agt-a".into()),
        deadline_at_ms: 41,
    };
    assert!(query(false, Some(&cursor), 42).is_none());

    let installed_index = doc! {
        "name": "agents_turn_policy_due",
        "key": {STATE: 1, DEADLINE: 1, "_id": 1},
    };
    assert_eq!(
        serde_json::to_vec(&index()).unwrap(),
        serde_json::to_vec(&installed_index).unwrap(),
    );

    let (first, options) = query(true, None, 42).unwrap();
    assert_eq!(first, doc! {STATE: "armed", DEADLINE: {"$lte": 42_i64}});
    assert_eq!(PAGE_SIZE, 32);
    assert_eq!(
        options.hint,
        Some(Hint::Name("agents_turn_policy_due".into()))
    );
    assert_eq!(options.sort, Some(doc! {DEADLINE: 1, "_id": 1}));
    assert_eq!(options.projection, Some(doc! {"_id": 1, DEADLINE: 1}));
    assert_eq!(options.limit, Some(32));
    assert_eq!(options.batch_size, Some(32));
    assert_eq!(options.max_time, Some(Duration::from_secs(1)));

    let (next, _) = query(true, Some(&cursor), 42).unwrap();
    assert_eq!(
        next,
        doc! {
            STATE:"armed", DEADLINE:{"$lte": 42_i64},
            "$or": [
                {DEADLINE: {"$gt": 41_i64}},
                {DEADLINE: 41_i64, "_id": {"$gt": "agt-a"}},
            ],
        }
    );
}

#[test]
fn due_row_requires_original_agent_and_bson_int64() {
    let row =
        doc! {"_id":"agt-a", "record":{"conversation":{"turn_timeout":{"deadline_at_ms":-1_i64}}}};
    let candidate = read_candidate(&row).unwrap();
    assert_eq!(candidate.id.as_str(), "agt-a");
    assert_eq!(candidate.deadline_at_ms, -1);

    for invalid in [
        Document::new(),
        doc! {"_id":"agt-a", "record":{"conversation":{"turn_timeout":null}}},
        doc! {"_id":"agt-a", "record":{"conversation":{"turn_timeout":{"deadline_at_ms":-1_i32}}}},
        doc! {"_id":1, "record":{"conversation":{"turn_timeout":{"deadline_at_ms":-1_i64}}}},
    ] {
        assert!(matches!(
            read_candidate(&invalid),
            Err(SandboxStoreError::Corrupt(reason)) if reason == "invalid turn policy due row"
        ));
    }
}

#[tokio::test]
async fn due_page_without_retained_floor_skips_the_collection() {
    use cma_core_store::turn_timeout_discovery::page;

    let client =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50")
            .await
            .unwrap();
    let agents = client
        .database("opening_timeout_fixture")
        .collection::<Document>("agents");
    let cursor = Candidate {
        id: AgentId("agt-a".into()),
        deadline_at_ms: 41,
    };
    assert!(page(&agents, false, Some(&cursor), 42)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_due_page_keeps_the_driver_text() {
    use cma_core_store::turn_timeout_discovery::page;

    let client =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50")
            .await
            .unwrap();
    let agents = client
        .database("opening_timeout_fixture")
        .collection::<Document>("agents");
    assert!(matches!(
        page(&agents, true, None, 42).await,
        Err(SandboxStoreError::Unavailable(reason)) if reason.contains("127.0.0.1:1")
    ));
}
