use cma_core_store::conversation_terminal_text::rules::{
    closing_turn, first_terminal, last_message, message_change, next_sequence, Event, MessageChange,
};

#[test]
fn only_a_closing_turn_uses_checkpoint_text() {
    assert_eq!(closing_turn(Some(5), Some(5)), None);
    assert_eq!(closing_turn(None, Some(5)), None);
    assert_eq!(closing_turn(Some(5), None), Some(5));
    assert_eq!(closing_turn(Some(5), Some(9)), Some(5));
}

#[test]
fn terminal_is_the_earliest_event_for_the_closing_turn() {
    let rows = [
        Event::Terminal(4),
        Event::Message,
        Event::Terminal(5),
        Event::Terminal(5),
    ];
    assert_eq!(first_terminal(&rows, 5), Some(2));
    assert_eq!(first_terminal(&rows, 4), Some(0));
    assert_eq!(first_terminal(&rows, 6), None);
    assert_eq!(first_terminal(&[], 5), None);
}

#[test]
fn only_the_last_message_before_terminal_is_compared() {
    let rows = [
        Event::Message,
        Event::Other,
        Event::Message,
        Event::Terminal(5),
        Event::Message,
    ];
    let terminal = first_terminal(&rows, 5).unwrap();
    assert_eq!(last_message(&rows[..terminal]), Some(2));
    assert_eq!(last_message(&rows[1..2]), None);
    assert_eq!(last_message(&[]), None);
}

#[test]
fn checkpoint_text_is_never_duplicated_or_replaced() {
    let text = "retained answer";
    assert_eq!(message_change(text, None), MessageChange::Insert);
    assert_eq!(message_change(text, Some(text)), MessageChange::Retain);
    assert_eq!(
        message_change(text, Some("different answer")),
        MessageChange::Conflict
    );
}

#[test]
fn insertion_advances_exactly_once_and_rejects_overflow() {
    assert_eq!(next_sequence(0), Some(1));
    assert_eq!(next_sequence(u64::MAX - 1), Some(u64::MAX));
    assert_eq!(next_sequence(u64::MAX), None);
}
