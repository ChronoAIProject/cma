verus! {
    pub open spec fn closing_turn_rule(current: Option<u64>, next: Option<u64>, result: Option<u64>) -> bool {
        match result {
            Some(turn) => current == Some(turn) && next != Some(turn),
            None => current.is_none() || current == next,
        }
    }

    pub open spec fn first_terminal_rule(events: Seq<Event>, turn: u64, result: Option<usize>) -> bool {
        match result {
            Some(index) => index < events.len() && events[index as int] == Event::Terminal(turn)
                && (forall |i: int| 0 <= i < index ==> events[i] != Event::Terminal(turn)),
            None => forall |i: int| 0 <= i < events.len() ==> events[i] != Event::Terminal(turn),
        }
    }

    pub open spec fn last_message_rule(prefix: Seq<Event>, result: Option<usize>) -> bool {
        match result {
            Some(index) => index < prefix.len() && prefix[index as int] == Event::Message
                && (forall |i: int| index < i < prefix.len() ==> prefix[i] != Event::Message),
            None => forall |i: int| 0 <= i < prefix.len() ==> prefix[i] != Event::Message,
        }
    }

    pub open spec fn terminal_message_rule(text: &str, existing: Option<&str>, result: MessageChange) -> bool {
        &&& ((result == MessageChange::Insert) <==> existing.is_none())
        &&& ((result == MessageChange::Retain) <==> (existing.is_some() && existing.unwrap()@ == text@))
    }

    pub open spec fn terminal_seq_rule(sequence: u64, result: Option<u64>) -> bool {
        match result {
            Some(next) => next as int == sequence as int + 1,
            None => sequence == u64::MAX,
        }
    }
}
