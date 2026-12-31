use cma_core_store::agent_observation_refresh_round::{
    member_filter,
    rules::{next_refresh_round, refresh_round_time_available},
};
use mongodb::bson::doc;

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
