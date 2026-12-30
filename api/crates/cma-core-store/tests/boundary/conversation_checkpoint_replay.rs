use cma_core_store::conversation_checkpoint_replay::{checkpoint_lease_record, rules::*};
use mongodb::bson::{doc, Bson};

#[test]
fn saved_lease_only_belongs_to_its_exact_update() {
    let row = doc! {"agent_message_checkpoint_lease": {"update_id": "first", "lease": {"op_fence": 4_i64}}, "op_lease": {"op_fence": 5_i64}};
    assert_eq!(
        checkpoint_lease_record(&row, "first"),
        doc! {"update_id": "first", "lease": {"op_fence": 4_i64}}
    );
    assert_eq!(
        checkpoint_lease_record(&row, "other"),
        doc! {"update_id": "other", "lease": {"op_fence": 5_i64}}
    );
    assert_eq!(
        checkpoint_lease_record(&doc! {}, "other"),
        doc! {"update_id": "other", "lease": Bson::Null}
    );
}

#[test]
fn retained_lease_wins_and_legacy_replay_needs_the_original_fence() {
    assert!(lease_matches(Lease::Retained(true), 0, true));
    assert!(!lease_matches(Lease::Retained(false), 0, false));
    assert!(lease_matches(Lease::LegacyBlank, 0, false));
    assert!(!lease_matches(Lease::LegacyBlank, 1, false));
    assert!(lease_matches(Lease::LegacySettled(Some(8)), 8, true));
    assert!(!lease_matches(Lease::LegacySettled(Some(7)), 8, false));
}

#[test]
fn required_anchor_must_cover_the_requested_coordinate() {
    assert!(!anchor_allows(true, Some(7), 8));
    assert!(!anchor_allows(true, None, 8));
    assert!(anchor_allows(true, Some(8), 8));
    assert!(anchor_allows(false, None, 8));
}

#[test]
fn matching_update_with_changed_content_refuses() {
    assert_eq!(replay(Some((true, false, 7))), Replay::Conflict);
    assert_eq!(replay(Some((true, true, 7))), Replay::Exact(7));
    assert_eq!(replay(Some((false, true, 7))), Replay::Missing);
}

#[test]
fn only_capacity_may_replay_failed_agent() {
    assert!(!status_allows(false, false, true));
    assert!(status_allows(false, true, true));
    assert!(status_allows(true, false, false));
    assert!(!status_allows(false, true, false));
}

#[test]
fn open_timeout_and_mismatched_closed_head_refuse_replay() {
    assert!(!turn_allows(true, false, 7, 8));
    assert!(turn_allows(true, true, 8, 8));
    assert!(!turn_allows(false, true, 8, 8));
    assert!(turn_allows(false, false, 7, 8));
}

#[test]
fn replay_requires_the_same_agent_creation_and_next_fence() {
    let saved = Identity {
        agent: "agt",
        created_at: "created",
        creation_identity: "origin",
        creation_fingerprint: "creation",
        next_fence: 5,
    };
    assert!(identity_matches(
        ExpectedIdentity(saved),
        StoredIdentity(saved)
    ));
    assert!(!identity_matches(
        ExpectedIdentity(saved),
        StoredIdentity(Identity {
            next_fence: 6,
            ..saved
        })
    ));
    assert!(!identity_matches(
        ExpectedIdentity(saved),
        StoredIdentity(Identity {
            created_at: "recreated",
            ..saved
        })
    ));
}
