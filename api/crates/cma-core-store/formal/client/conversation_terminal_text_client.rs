use cma_core_store::conversation_terminal_text::rules::{
    closing_turn, first_terminal, last_message, message_change, next_sequence, Event, MessageChange,
};
use vstd::prelude::*;

verus! {
    fn check_closing(current: Option<u64>, next: Option<u64>) {
        let continuing = closing_turn(Some(5), Some(5));
        assert(continuing.is_none()); // checks closing_turn_rule with conversation_terminal_text_client::check_closing in conversation_terminal_text::only_a_closing_turn_uses_checkpoint_text
        let changed = closing_turn(Some(5), Some(9));
        assert(changed == Some(5u64));
        if let Some(turn) = closing_turn(current, next) {
            assert(current == Some(turn) && next != Some(turn));
        }
    }

    fn check_terminal(events: &[Event], turn: u64) {
        let sample = [Event::Terminal(4), Event::Terminal(5), Event::Terminal(5)];
        let earliest = first_terminal(&sample, 5);
        assert(earliest == Some(1usize)); // checks first_terminal_rule with conversation_terminal_text_client::check_terminal in conversation_terminal_text::terminal_is_the_earliest_event_for_the_closing_turn
        let foreign = first_terminal(&[Event::Terminal(4)], 5);
        assert(foreign.is_none());
        if let Some(position) = first_terminal(events, turn) {
            assert(position < events.len());
            assert(events@[position as int] == Event::Terminal(turn));
            assert(forall |i: int| 0 <= i < position ==> events@[i] != Event::Terminal(turn));
        }
    }

    fn check_prior_message(prefix: &[Event]) {
        let sample = [Event::Message, Event::Other, Event::Message, Event::Terminal(5)];
        let last = last_message(&sample);
        assert(last == Some(2usize)); // checks last_message_rule with conversation_terminal_text_client::check_prior_message in conversation_terminal_text::only_the_last_message_before_terminal_is_compared
        let absent = last_message(&[Event::Terminal(5)]);
        assert(absent.is_none());
        if let Some(position) = last_message(prefix) {
            assert(position < prefix.len());
            assert(prefix@[position as int] == Event::Message);
            assert(forall |i: int| position < i < prefix.len() ==> prefix@[i] != Event::Message);
        }
    }

    fn check_message(text: &str, existing: Option<&str>) {
        proof! { reveal_strlit("acknowledged"); reveal_strlit("different"); }
        let different = message_change("acknowledged", Some("different"));
        assert(different == MessageChange::Conflict); // checks terminal_message_rule with conversation_terminal_text_client::check_message in conversation_terminal_text::checkpoint_text_is_never_duplicated_or_replaced
        let exact = message_change("acknowledged", Some("acknowledged"));
        assert(exact == MessageChange::Retain);
        let result = message_change(text, existing);
        if matches!(result, MessageChange::Retain) {
            assert(existing.is_some() && existing.unwrap()@ == text@);
        }
    }

    fn check_sequence(sequence: u64) {
        let next = next_sequence(7);
        assert(next == Some(8u64)); // checks terminal_seq_rule with conversation_terminal_text_client::check_sequence in conversation_terminal_text::insertion_advances_exactly_once_and_rejects_overflow
        let overflow = next_sequence(u64::MAX);
        assert(overflow.is_none());
        if let Some(next) = next_sequence(sequence) {
            assert(next as int == sequence as int + 1);
        }
    }
}
