use cma_conversation_domain::log_replay::{
    log_origin, queued_row_agrees, turn_start, LogOrigin, TurnStart,
};

#[test]
fn a_log_begins_with_its_agent() {
    assert_eq!(log_origin(Some(true)), LogOrigin::Accept);
    assert_eq!(log_origin(Some(false)), LogOrigin::Foreign);
    assert_eq!(log_origin(None), LogOrigin::Missing);
}

#[test]
fn a_turn_start_names_its_first_problem() {
    for bits in 0..16u8 {
        let [opened, placed, free, model] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let named = if placed { 4 } else { 5 };
        let expected = match (opened, placed, free, model) {
            (false, _, _, _) => TurnStart::NoConversation,
            (_, false, _, _) => TurnStart::Misplaced,
            (_, _, false, _) => TurnStart::Nested,
            (_, _, _, false) => TurnStart::InvalidModel,
            _ => TurnStart::Accept,
        };
        assert_eq!(turn_start(opened, named, 4, !free, model), expected);
    }
}

#[test]
fn the_log_and_the_queue_hold_the_same_messages() {
    for consumed in [false, true] {
        assert!(queued_row_agrees(Some(consumed), Some(true)));
        assert!(!queued_row_agrees(Some(consumed), Some(false)));
        assert_eq!(queued_row_agrees(Some(consumed), None), consumed);
        assert!(!queued_row_agrees(None, Some(consumed)));
    }
    assert!(queued_row_agrees(None, None));
}
