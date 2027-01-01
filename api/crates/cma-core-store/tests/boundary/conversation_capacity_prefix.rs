use cma_core_store::conversation_capacity_prefix::{
    plan_write, require_matched_update, snapshot_matches,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson};

#[test]
fn prefix_write_preserves_agent_and_payload_and_refuses_conflicts() {
    let expected = Bson::String("retained".into());
    let identical = doc! { "agent_capacity_prefix_v1": "retained" };
    let foreign = doc! { "agent_capacity_prefix_v1": "different" };
    assert!(plan_write(&foreign, "agt_fixture", None).unwrap().is_none());
    assert!(matches!(
        plan_write(&foreign, "agt_fixture", Some(expected.clone())),
        Err(SandboxStoreError::Conflict)
    ));
    for row in [doc! {}, identical] {
        let request = plan_write(&row, "agt_fixture", Some(expected.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(request.filter, doc! {"_id":"agt_fixture"});
        assert_eq!(
            request.update,
            doc! {"$set":{"agent_capacity_prefix_v1":"retained"}}
        );
    }
}

#[test]
fn prefix_replay_checks_old_bytes_only_when_a_prefix_exists() {
    let expected = Bson::String("retained".into());
    assert!(snapshot_matches(&doc! {}, None));
    assert!(!snapshot_matches(&doc! {}, Some(&expected)));
    assert!(!snapshot_matches(
        &doc! {"agent_capacity_prefix_v1":"foreign"},
        Some(&expected)
    ));
    assert!(snapshot_matches(
        &doc! {"agent_capacity_prefix_v1":"retained"},
        Some(&expected)
    ));
}

#[test]
fn prefix_update_requires_exactly_one_matched_agent() {
    assert!(require_matched_update(1).is_ok());
    for count in [0, 2, u64::MAX] {
        assert!(matches!(
            require_matched_update(count),
            Err(SandboxStoreError::Conflict)
        ));
    }
}
