use cma_core_store::agent_commands::interrupting_message::{
    row_of_scope,
    rules::{pair_answer, pair_message, stored_pair, PairAnswer, PairMessage, StoredPair},
};
use mongodb::bson::{doc, Bson};

#[test]
fn half_a_pair_belongs_to_another_request() {
    for unused_key in [false, true] {
        assert_eq!(stored_pair(true, true, unused_key), StoredPair::Repeat);
        assert_eq!(stored_pair(true, false, unused_key), StoredPair::Conflict);
        assert_eq!(stored_pair(false, true, unused_key), StoredPair::Conflict);
    }
    assert_eq!(stored_pair(false, false, true), StoredPair::New);
    assert_eq!(stored_pair(false, false, false), StoredPair::Conflict);
}

#[test]
fn a_repeated_pair_reads_its_stored_message() {
    assert_eq!(pair_message(false, true), PairMessage::Reserved);
    assert_eq!(pair_message(true, false), PairMessage::Repeat);
    assert_eq!(pair_message(false, false), PairMessage::Conflict);
    assert_eq!(pair_message(true, true), PairMessage::Conflict);
}

#[test]
fn only_a_new_pair_asks_the_clock() {
    assert_eq!(
        pair_answer(PairMessage::Reserved, None),
        PairAnswer::AskClock
    );
    assert_eq!(
        pair_answer(PairMessage::Reserved, Some(true)),
        PairAnswer::Return
    );
    assert_eq!(
        pair_answer(PairMessage::Reserved, Some(false)),
        PairAnswer::Conflict
    );
    for live in [None, Some(true), Some(false)] {
        assert_eq!(pair_answer(PairMessage::Repeat, live), PairAnswer::Return);
        assert_eq!(
            pair_answer(PairMessage::Conflict, live),
            PairAnswer::Conflict
        );
    }
}

#[test]
fn a_row_is_found_as_the_query_matched_it() {
    let rows = [
        doc! {"_id": 1, "scope": "control"},
        doc! {"_id": 2, "scope": Bson::Symbol("message".into())},
        doc! {"_id": 3, "scope": ["other", "array"]},
        doc! {"_id": 4, "scope": 7},
        doc! {"_id": 5},
    ];
    let found = |scope| row_of_scope(&rows, scope).map(|row| row.get_i32("_id").unwrap());
    assert_eq!(found("control"), Some(1));
    assert_eq!(found("message"), Some(2));
    assert_eq!(found("array"), Some(3));
    assert_eq!(found("7"), None);
    assert_eq!(found("absent"), None);
}
