use cma_core_store::message_feedback::{list_query, replacement_filter, rules::*};
use layer2_core::sandbox::message_feedback::{
    FeedbackDetails, FeedbackReason, FeedbackReasonError, FeedbackReasonRequest, MessageVote,
};
use layer2_core::{AgentId, SubjectId};
use mongodb::bson::doc;

#[test]
fn expanded_shape_survives_writer_admission_closure() {
    assert!(feedback_expanded(false, Some(true)));
    assert!(feedback_expanded(true, None));
    assert!(!feedback_expanded(false, Some(false)));
    assert!(!feedback_expanded(false, None));
}

#[test]
fn replacement_fences_the_original_vote_and_version() {
    let legacy = FeedbackPredecessor {
        version: 0,
        vote: Some(MessageVote::Down),
    };
    let legacy_filter = replacement_filter("entry", Some(legacy)).unwrap().unwrap();
    let expected_legacy = doc! {"_id":"entry", "document_schema_version":1_i64,
    "$or":[{"version":0_i32}, {"version":{"$exists":false}}], "vote":"down"};
    assert_eq!(
        legacy_filter.to_vec().unwrap(),
        expected_legacy.to_vec().unwrap()
    );
    let current = FeedbackPredecessor {
        version: i64::MAX as u64,
        vote: None,
    };
    let current_filter = replacement_filter("entry", Some(current)).unwrap().unwrap();
    let expected_current =
        doc! {"_id":"entry", "document_schema_version":1_i64, "version":i64::MAX, "vote":null};
    assert_eq!(
        current_filter.to_vec().unwrap(),
        expected_current.to_vec().unwrap()
    );
    assert!(replacement_filter(
        "entry",
        Some(FeedbackPredecessor {
            version: i64::MAX as u64 + 1,
            vote: Some(MessageVote::Up)
        })
    )
    .is_err());
    assert_eq!(replacement_filter("entry", None).unwrap(), None);
}

#[test]
fn replacement_succeeds_only_after_one_match() {
    assert!(!feedback_write_matched(0));
    assert!(feedback_write_matched(1));
    assert!(!feedback_write_matched(2));
    assert!(!feedback_write_matched(u64::MAX));
}

#[test]
fn feedback_row_matches_the_exact_requested_subject() {
    let requested = FeedbackSubject {
        key: "row-a",
        owner: "tenant-a",
        agent: "agt-one",
        sequence: 0,
    };
    let row = StoredFeedbackSubject {
        key: "row-a",
        owner: "tenant-a",
        agent: "agt-one",
        sequence: 0,
        schema: 1,
    };
    assert_eq!(
        feedback_read_scope(requested, None, 1),
        FeedbackRead::Missing
    );
    assert_eq!(
        feedback_read_scope(requested, Some(row), 1),
        FeedbackRead::Accept
    );
    for mismatched in [
        StoredFeedbackSubject {
            owner: "tenant-b",
            ..row
        },
        StoredFeedbackSubject {
            key: "row-b",
            ..row
        },
        StoredFeedbackSubject {
            agent: "agt-two",
            ..row
        },
        StoredFeedbackSubject {
            sequence: -1,
            ..row
        },
        StoredFeedbackSubject { sequence: 1, ..row },
        StoredFeedbackSubject { schema: 2, ..row },
    ] {
        assert_eq!(
            feedback_read_scope(requested, Some(mismatched), 1),
            FeedbackRead::Corrupt
        );
    }
}

#[test]
fn feedback_list_preserves_exclusive_after_and_inclusive_through() {
    let owner = SubjectId::new("tenant");
    let agent = AgentId("agt-one".into());
    let (filter, sort, limit) = list_query(&owner, &agent, 3, 7, 20);
    let expected = doc! {"owner":"tenant", "agent_id":"agt-one", "sequence":{"$gt":3_i64,"$lte":7_i64}, "vote":{"$in":["up","down"]}};
    assert_eq!(filter.to_vec().unwrap(), expected.to_vec().unwrap());
    assert_eq!(sort, doc! {"sequence": 1_i32});
    assert_eq!(limit, 20);

    let (filter, _, limit) = list_query(&owner, &agent, u64::MAX, u64::MAX, 0);
    assert_eq!(
        filter.get_document("sequence").unwrap(),
        &doc! {"$gt":i64::MAX, "$lte":i64::MAX}
    );
    assert_eq!(limit, 0);
}

#[test]
fn feedback_list_requires_positive_sequence_and_matching_scope() {
    let row = StoredFeedbackSubject {
        key: "key",
        owner: "tenant",
        agent: "agt-one",
        sequence: 7,
        schema: 1,
    };
    assert_eq!(
        feedback_list_sequence("tenant", "agt-one", 1, &row),
        Some(7)
    );
    for wrong in [
        StoredFeedbackSubject { sequence: 0, ..row },
        StoredFeedbackSubject {
            sequence: -1,
            ..row
        },
        StoredFeedbackSubject {
            owner: "other-tenant",
            ..row
        },
        StoredFeedbackSubject {
            agent: "agt-other",
            ..row
        },
        StoredFeedbackSubject { schema: 2, ..row },
    ] {
        assert_eq!(feedback_list_sequence("tenant", "agt-one", 1, &wrong), None);
    }
}

#[test]
fn feedback_list_item_requires_the_reconstructed_key_and_original_vote() {
    assert_eq!(
        feedback_list_item("key-a", "key-b", Some(MessageVote::Up)),
        None
    );
    assert_eq!(
        feedback_list_item("key-a", "key-a", None::<MessageVote>),
        None
    );
    assert_eq!(
        feedback_list_item("key-a", "key-a", Some(MessageVote::Down)),
        Some(MessageVote::Down)
    );
}

#[test]
fn unchanged_votes_skip_writer_admission() {
    assert_eq!(
        feedback_vote_attempt(None, None),
        FeedbackVoteAttempt::Unchanged
    );
    assert_eq!(
        feedback_vote_attempt(Some(StoredVote::Up), Some(StoredVote::Up)),
        FeedbackVoteAttempt::Unchanged
    );
    assert_eq!(
        feedback_vote_attempt(Some(StoredVote::Down), Some(StoredVote::Up)),
        FeedbackVoteAttempt::ObserveAdmission
    );
    assert_eq!(
        feedback_vote_attempt(Some(StoredVote::Down), None),
        FeedbackVoteAttempt::ObserveAdmission
    );
}

#[test]
fn closed_admission_only_allows_nonempty_legacy_votes() {
    assert!(!feedback_vote_replacement(None, false, None));
    assert!(!feedback_vote_replacement(
        Some(StoredVote::Up),
        false,
        Some(true)
    ));
    assert!(feedback_vote_replacement(
        Some(StoredVote::Down),
        false,
        Some(false)
    ));
    assert!(feedback_vote_replacement(Some(StoredVote::Up), false, None));
    assert!(feedback_vote_replacement(None, true, Some(true)));
}

#[test]
fn contention_stops_after_the_thirty_second_attempt() {
    let mut completed = 0;
    while let Some(attempt) = feedback_vote_retry(completed) {
        assert_eq!(attempt, completed + 1);
        completed = attempt;
    }
    assert_eq!(completed, 32);
    assert_eq!(feedback_vote_retry(32), None);
    assert_eq!(feedback_vote_retry(u8::MAX), None);
}

#[test]
fn reason_replay_requires_the_accepted_version() {
    let current = FeedbackDetails {
        vote: Some(MessageVote::Down),
        version: 7,
        ..FeedbackDetails::default()
    };
    let request = FeedbackReasonRequest {
        expected_version: 7,
        request_id: "reason-1".into(),
        reasons: vec![FeedbackReason::Incomplete],
        comment: "Add the result".into(),
    };
    let changed = current.with_reasons(&request).unwrap();
    assert_eq!(changed.version, 8);
    assert_eq!(
        feedback_reason_attempt(current.version, changed.version),
        FeedbackReasonAttempt::Changed
    );
    let replay = changed.with_reasons(&request).unwrap();
    assert_eq!(replay, changed);
    assert_eq!(
        feedback_reason_attempt(changed.version, replay.version),
        FeedbackReasonAttempt::Replay
    );
    let reused = FeedbackReasonRequest {
        comment: "Different payload".into(),
        ..request
    };
    assert!(matches!(
        changed.with_reasons(&reused),
        Err(FeedbackReasonError::Conflict)
    ));
}

#[test]
fn new_reason_publication_requires_writer_admission() {
    assert_eq!(
        feedback_reason_admission(false),
        FeedbackReasonAdmission::Forbidden
    );
    assert_eq!(
        feedback_reason_admission(true),
        FeedbackReasonAdmission::Write
    );
}

#[test]
fn lost_reason_replacement_requires_one_readback() {
    assert_eq!(
        feedback_reason_write(false),
        FeedbackReasonWrite::ReadStored
    );
    assert_eq!(
        feedback_reason_write(true),
        FeedbackReasonWrite::ReturnProposed
    );
}

#[test]
fn lost_reason_replacement_only_accepts_the_durable_replay() {
    assert_eq!(
        feedback_reason_readback(7, 8),
        FeedbackReasonReadback::Conflict
    );
    assert_eq!(
        feedback_reason_readback(8, 8),
        FeedbackReasonReadback::ReturnStored
    );
}

#[test]
fn detail_fields_keep_the_existing_storage_order() {
    assert_eq!(
        feedback_detail_fields(),
        [
            "version",
            "reasons",
            "comment",
            "updated_at",
            "last_request"
        ]
    );
}

#[test]
fn any_single_detail_field_indicates_expanded_storage() {
    assert!(!feedback_detail_presence([false; 5]));
    for index in 0..5 {
        let mut present = [false; 5];
        present[index] = true;
        assert!(feedback_detail_presence(present));
    }
    assert!(feedback_detail_presence([true; 5]));
}

#[test]
fn only_legacy_encoding_removes_the_five_detail_fields() {
    assert_eq!(feedback_legacy_encoding(true), None);
    assert_eq!(
        feedback_legacy_encoding(false),
        Some(feedback_detail_fields())
    );
}

#[test]
fn feedback_identity_preserves_owner_agent_and_sequence() {
    let owner = SubjectId("owner-a".into());
    let agent = AgentId("agent-a".into());
    let input = feedback_identity_parts(&owner, &agent, 17);
    assert_eq!(input, (&owner, &agent, 17));
}

#[test]
fn each_domain_vote_keeps_its_direction() {
    use layer2_core::sandbox::message_feedback::MessageVote;
    assert_eq!(StoredVote::from(MessageVote::Up), StoredVote::Up);
    assert_eq!(StoredVote::from(MessageVote::Down), StoredVote::Down);
}

#[tokio::test]
async fn the_feedback_port_forwards_each_request_unchanged() {
    use super::scripted_peer::{batch, Peer};
    use cma_core_store::message_feedback::{MongoMessageFeedbackStore, COLLECTION};
    use layer2_core::sandbox::{message_feedback::MessageFeedbackStore, AgentReadError};

    let owner = SubjectId("owner".into());
    let agent = AgentId("agt_fixture".into());
    let peer = Peer::start([batch(COLLECTION, []), batch(COLLECTION, [])]).await;
    let store = MongoMessageFeedbackStore::handles(&peer.client.database("peer"));
    let port: &dyn MessageFeedbackStore = &store;

    // The key of the read names this owner, Agent and sequence.
    let expected = feedback_identity_parts(&owner, &agent, 7);
    let key = layer2_core::profiles::content_digest(&expected).unwrap();
    assert_eq!(
        port.get(&owner, &agent, 7).await.unwrap(),
        FeedbackDetails::default()
    );
    assert!(port.list(&owner, &agent, 3, 9, 5).await.unwrap().is_empty());
    let commands = peer.commands();
    assert_eq!(
        commands[0].get_document("filter").unwrap(),
        &doc! {"_id": &key}
    );
    let (filter, sort, limit) = list_query(&owner, &agent, 3, 9, 5);
    assert_eq!(commands[1].get_document("filter").unwrap(), &filter);
    assert_eq!(commands[1].get_document("sort").unwrap(), &sort);
    assert_eq!(commands[1].get_i64("limit").unwrap(), limit);

    // The default policy admits a first vote, but no reasons.
    peer.plan([batch(COLLECTION, []), doc! {"ok": 1, "n": 1}]);
    port.set(&owner, &agent, 7, Some(MessageVote::Down))
        .await
        .unwrap();
    let commands = peer.commands();
    let row = commands[1].get_array("documents").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(row.get_str("_id").unwrap(), key);
    assert_eq!(row.get_i64("sequence").unwrap(), 7);
    assert_eq!(row.get_str("vote").unwrap(), "down");

    peer.plan([batch(
        COLLECTION,
        [doc! {
            "_id": &key, "document_schema_version": cma_core_store::DOCUMENT_SCHEMA_VERSION,
            "owner": "owner", "agent_id": "agt_fixture", "sequence": 7_i64, "vote": "down",
        }],
    )]);
    let request = FeedbackReasonRequest {
        expected_version: 0,
        request_id: "93111111-1111-4111-8111-111111111112".into(),
        reasons: vec![FeedbackReason::Unclear],
        comment: String::new(),
    };
    assert!(matches!(
        port.set_reasons(&owner, &agent, 7, &request).await,
        Err(FeedbackReasonError::Read(AgentReadError::Forbidden))
    ));
    assert_eq!(peer.commands().len(), 1);
}
