use cma_core_store::sandbox_storage::reopen_history::{indexes, rules::*};
use mongodb::bson::{doc, Document};

const FIRST: HistoryPosition<'static> = HistoryPosition {
    key: "a",
    expected: 4,
    accepted: 5,
};
const LAST: HistoryPosition<'static> = HistoryPosition {
    key: "c",
    expected: 9,
    accepted: 10,
};
const OLD_IDLE: ReceiptSource = ReceiptSource::Idle { numbered: None };
const SUSPENDED: ReceiptSource = ReceiptSource::Suspended { event: 7 };

#[test]
fn the_last_sequence_is_a_stored_int64() {
    assert_eq!(reopen_last_sequence(StoredSequence::Long(0)), Some(0));
    assert_eq!(
        reopen_last_sequence(StoredSequence::Long(i64::MAX)),
        Some(i64::MAX as u64)
    );
    for refused in [
        StoredSequence::Long(-1),
        StoredSequence::Absent,
        StoredSequence::Other,
    ] {
        assert_eq!(reopen_last_sequence(refused), None);
    }
}

#[test]
fn a_receipt_names_the_event_that_holds_it() {
    assert_eq!(reopen_event_sequence(StoredSequence::Long(7), 7), Some(7));
    for (stored, event) in [
        (StoredSequence::Long(8), 7),
        (StoredSequence::Long(-1), u64::MAX),
        (StoredSequence::Absent, 7),
        (StoredSequence::Other, 7),
    ] {
        assert_eq!(reopen_event_sequence(stored, event), None);
    }
}

#[test]
fn a_stored_suspended_receipt_is_read_first() {
    use mongodb::bson::Bson;
    // A stored null still selects the suspended reader, which then decides about it.
    for stored in [Bson::Null, Bson::Document(doc! {"version": 2})] {
        assert_eq!(
            reopen_original_reader(Some(&stored)),
            OriginalReader::Suspended
        );
    }
    assert_eq!(reopen_original_reader::<Bson>(None), OriginalReader::Idle);
}

#[test]
fn an_older_original_follows_its_positive_pointer() {
    for pointer in [
        StoredSequence::Absent,
        StoredSequence::Long(0),
        StoredSequence::Other,
    ] {
        assert_eq!(
            reopen_original_check(Some(4), pointer),
            OriginalCheck::Complete
        );
    }
    assert_eq!(
        reopen_original_check(None, StoredSequence::Absent),
        OriginalCheck::Complete
    );
    assert_eq!(
        reopen_original_check(None, StoredSequence::Long(7)),
        OriginalCheck::Later(7)
    );
    for pointer in [
        StoredSequence::Long(0),
        StoredSequence::Long(-7),
        StoredSequence::Other,
    ] {
        assert_eq!(reopen_original_check(None, pointer), OriginalCheck::Invalid);
    }
}

#[test]
fn the_idle_pointer_never_leads_to_a_suspended_receipt() {
    assert!(reopen_later_idle_receipt(FIRST, OLD_IDLE, LAST));
    assert!(!reopen_later_idle_receipt(FIRST, SUSPENDED, LAST));
    assert!(!reopen_later_idle_receipt(LAST, OLD_IDLE, FIRST));
}

#[test]
fn a_suspended_receipt_waits_for_the_personal_policy() {
    // The key lies between the original and the newest receipt, so only the index finds it.
    let plan = reopen_replay_plan(Some(FIRST), Some(LAST), Some("b")).unwrap();
    assert!(matches!(plan.route, ReplayRoute::Indexed { .. }));
    assert_eq!(
        reopen_replay_release(Some((SUSPENDED, "receipt"))),
        ReplayRelease::AfterPersonalPolicy("receipt")
    );
    assert_eq!(
        reopen_replay_release(Some((OLD_IDLE, "receipt"))),
        ReplayRelease::Ready("receipt")
    );
    assert_eq!(reopen_replay_release::<&str>(None), ReplayRelease::Nothing);
}

#[test]
fn only_the_equal_stored_receipt_confirms_a_reopening() {
    let expected = doc! {"mode": "idle", "lifecycle_event_seq": 7_i64};
    assert!(reopen_event_receipt_exact(
        Some(&expected.clone()),
        &expected,
        Document::eq
    ));
    for stored in [
        doc! {"mode": "idle", "lifecycle_event_seq": 7_i32},
        doc! {"mode": "idle", "lifecycle_event_seq": 8_i64},
        doc! {"mode": "idle", "lifecycle_event_seq": 7_i64, "extra": true},
        doc! {"mode": "idle"},
    ] {
        assert!(!reopen_event_receipt_exact(
            Some(&stored),
            &expected,
            Document::eq
        ));
    }
    assert!(!reopen_event_receipt_exact(None, &expected, Document::eq));
}

#[test]
fn receipt_indexes_are_unique_and_partial() {
    let [key, revision] = indexes();
    assert_eq!(
        key.keys,
        doc! { "sandbox_id":1, "retained_reopen_receipt.key_sha256":1 }
    );
    assert_eq!(
        revision.keys,
        doc! { "sandbox_id":1, "retained_reopen_receipt.accepted.revision":-1 }
    );
    for (index, name) in [
        (key, "sandbox_reopen_key_v1"),
        (revision, "sandbox_reopen_revision_v1"),
    ] {
        let options = index.options.unwrap();
        assert_eq!(options.name.as_deref(), Some(name));
        assert_eq!(options.unique, Some(true));
        assert_eq!(
            options.partial_filter_expression,
            Some(doc! {"retained_reopen_receipt":{"$exists":true}})
        );
    }
}

#[test]
fn repeat_requires_a_distinct_key_and_later_revision() {
    assert!(reopen_history_after(FIRST, LAST));
    assert!(!reopen_history_after(
        FIRST,
        HistoryPosition { key: "a", ..LAST }
    ));
    assert!(!reopen_history_after(
        FIRST,
        HistoryPosition {
            expected: 5,
            ..LAST
        }
    ));
}

#[test]
fn replay_prefers_original_then_latest_then_index() {
    let plan = reopen_replay_plan(Some(FIRST), Some(LAST), Some("a")).unwrap();
    assert!(matches!(plan.route, ReplayRoute::Original));
    assert_eq!(plan.latest_revision, Some(10));
    assert!(matches!(
        reopen_replay_plan(Some(FIRST), Some(LAST), Some("c"))
            .unwrap()
            .route,
        ReplayRoute::Latest
    ));
    assert!(matches!(
        reopen_replay_plan(Some(FIRST), Some(LAST), Some("b"))
            .unwrap()
            .route,
        ReplayRoute::Indexed {
            key: "b",
            after: 5,
            before: 10
        }
    ));
    assert!(matches!(
        reopen_replay_plan(Some(FIRST), None, Some("b"))
            .unwrap()
            .route,
        ReplayRoute::NoMatch
    ));
    assert!(reopen_replay_plan(Some(FIRST), Some(FIRST), Some("a")).is_err());
    for key in [None, Some("b"), Some("c")] {
        assert!(reopen_replay_plan(None, Some(LAST), key).is_err());
        let empty = reopen_replay_plan(None, None, key).unwrap();
        assert!(matches!(empty.route, ReplayRoute::NoMatch));
        assert_eq!(empty.latest_revision, None);
    }
}

#[test]
fn intermediate_receipts_exclude_both_endpoints() {
    let row = HistoryPosition {
        key: "b",
        expected: 6,
        accepted: 7,
    };
    assert!(reopen_intermediate_receipt("b", row, 5, 8));
    assert!(!reopen_intermediate_receipt("a", row, 5, 8));
    assert!(!reopen_intermediate_receipt("b", row, 6, 8));
    assert!(!reopen_intermediate_receipt("b", row, 5, 7));
}

#[test]
fn receipt_transition_stays_inside_parent_history() {
    let event = HistoryEvent {
        sandbox: "sbx-fixture",
        sequence: 1,
        appended_at: "stamp",
        transition: Some(("failed", "reviving")),
    };
    assert!(reopen_history_event(
        event,
        OLD_IDLE,
        "sbx-fixture",
        1,
        "stamp"
    ));
    assert!(!reopen_history_event(
        event,
        OLD_IDLE,
        "sbx-fixture",
        0,
        "stamp"
    ));
    assert!(!reopen_history_event(event, OLD_IDLE, "other", 1, "stamp"));
    assert!(!reopen_history_event(
        HistoryEvent {
            transition: None,
            ..event
        },
        OLD_IDLE,
        "sbx-fixture",
        1,
        "stamp"
    ));
    for (named, allowed) in [(1, true), (2, false)] {
        let source = ReceiptSource::Suspended { event: named };
        assert_eq!(
            reopen_history_event(event, source, "sbx-fixture", 2, "stamp"),
            allowed
        );
    }
}

#[test]
fn idle_pointer_and_suspended_receipt_have_distinct_fences() {
    let numbered = ReceiptSource::Idle { numbered: Some(4) };
    let at = StoredSequence::Long;
    assert!(reopen_history_fence(OLD_IDLE, 7, at(8), None));
    assert!(!reopen_history_fence(OLD_IDLE, 7, at(7), None));
    assert!(reopen_history_fence(numbered, 7, at(7), Some(4)));
    assert!(reopen_history_fence(SUSPENDED, 7, at(7), None));
    for pointer in [StoredSequence::Absent, at(7)] {
        assert!(!reopen_history_fence(SUSPENDED, 7, pointer, Some(4)));
    }
}

#[test]
fn the_kind_of_a_receipt_decides_its_evidence() {
    let idle = |fence| {
        reopen_receipt_source(
            &Receipt::<Option<u64>, u64>::Idle(fence),
            |held| *held,
            |_| panic!("an idle receipt names no event"),
        )
    };
    assert_eq!(idle(Some(3)), ReceiptSource::Idle { numbered: Some(3) });
    assert_eq!(idle(None), OLD_IDLE);
    let suspended = reopen_receipt_source(
        &Receipt::<Option<u64>, u64>::Suspended(7),
        |_| panic!("a suspended receipt has no numbered fence"),
        |held| *held,
    );
    assert_eq!(suspended, SUSPENDED);
}

#[test]
fn a_receipt_is_released_by_its_own_kind() {
    let idle = reopen_sourced_receipt(
        Receipt::<&str, &str>::Idle("a"),
        |_| Some(3),
        |_| panic!("an idle receipt names no event"),
        |held| ("idle", held),
        |_| panic!("an idle receipt is not suspended"),
    );
    assert_eq!(
        idle,
        (ReceiptSource::Idle { numbered: Some(3) }, ("idle", "a"))
    );
    let suspended = reopen_sourced_receipt(
        Receipt::<&str, &str>::Suspended("b"),
        |_| panic!("a suspended receipt has no numbered fence"),
        |_| 7,
        |_| panic!("a suspended receipt is not idle"),
        |held| ("suspended", held),
    );
    assert_eq!(suspended, (SUSPENDED, ("suspended", "b")));
}

#[tokio::test]
async fn a_stored_sequence_must_be_present_and_int64() {
    use super::played_server::{self, page};
    use cma_core_store::sandbox_storage::reopen_history::{read, ReopenHistoryStore};
    use cma_core_store::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::store::SandboxStoreError;
    use mongodb::bson::Bson;

    let (client, server) = played_server::start().await;
    let db = client.database(played_server::DATABASE);
    let store = ReopenHistoryStore {
        events: &db.collection("events"),
        resource_policies: &db.collection("policies"),
        read_sandbox: |_| Ok(super::legacy_receipts::sandbox("sbx_reopen_sequence")),
        read_suspended: |_| panic!("no suspended receipt"),
        validate_suspended: |_, _, _| panic!("no suspended history"),
        require_personal: |_, _| panic!("no policy read"),
    };
    let mut session = client.start_session().await.unwrap();
    for value in [
        None,
        Some(Bson::Null),
        Some(Bson::Int32(7)),
        Some(Bson::String("7".into())),
        Some(Bson::Int64(-1)),
    ] {
        let mut row = Document::new();
        if let Some(value) = value {
            row.insert("last_seq", value);
        }
        assert!(matches!(
            read(&store, &row, None, &mut session, None).await,
            Err(ApplyError::Domain(SandboxStoreError::Corrupt(_)))
        ));
        assert!(played_server::take(&server).is_empty());
    }
    server.lock().unwrap().find("events", page(vec![]));
    let answer = read(&store, &doc! {"last_seq": 7_i64}, None, &mut session, None)
        .await
        .unwrap();
    assert_eq!(
        answer.observed_parent,
        Some((layer2_core::SubjectId("owner".into()), 1))
    );
    assert_eq!(answer.latest_revision, None);
    assert!(answer.replay.is_none());
    assert_eq!(played_server::sent(&server), ["find events"]);
}
