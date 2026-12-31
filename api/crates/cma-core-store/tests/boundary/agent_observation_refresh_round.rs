use cma_core_store::agent_observation_refresh_round::{
    allocate_refresh_round, member_filter,
    rules::{next_refresh_round, refresh_round_time_available},
};
use layer2_core::sandbox::AgentReadError;
use mongodb::bson::{doc, Document};
use std::time::Duration;
use tokio::time::Instant;

#[test]
fn refresh_round_rejects_an_expired_budget() {
    assert!(!refresh_round_time_available(0));
    assert!(refresh_round_time_available(1));
    assert!(refresh_round_time_available(u128::MAX));
}

#[test]
fn refresh_round_counter_stops_before_wraparound() {
    assert_eq!(next_refresh_round(1), Some(2));
    assert_eq!(next_refresh_round(i64::MAX - 1), Some(i64::MAX));
    assert_eq!(next_refresh_round(i64::MAX), None);
}

#[test]
fn refresh_query_keeps_the_exact_member_and_database_clock() {
    assert_eq!(
        member_filter("member-a", 7),
        doc! {
            "_id": "member-a",
            "draining": false,
            "protocol": 7_i64,
            "expires_at": {"$type": "date"},
            "$expr": {"$gt": ["$expires_at", "$$NOW"]},
        }
    );
}

#[tokio::test]
async fn a_round_without_an_answer_keeps_its_reason() {
    let client =
        mongodb::Client::with_uri_str("mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50")
            .await
            .unwrap();
    let members = client
        .database("refresh_round_fixture")
        .collection::<Document>("members");
    let reason = |answer| match answer {
        Err(AgentReadError::Unavailable(reason)) => reason,
        other => panic!("{other:?}"),
    };
    // An ended deadline is refused before the collection is asked.
    assert_eq!(
        reason(allocate_refresh_round(&members, "member-a", 7, Instant::now()).await),
        "read observation: observation refresh round timed out"
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let unread = reason(allocate_refresh_round(&members, "member-a", 7, deadline).await);
    let driver = unread.strip_prefix("read observation: ").unwrap();
    assert!(driver.contains("127.0.0.1:1"), "{driver}");
}
