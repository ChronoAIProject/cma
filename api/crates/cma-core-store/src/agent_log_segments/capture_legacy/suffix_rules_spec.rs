verus! {

pub open spec fn legacy_suffix_limit_rule(max: usize, proof_reads: usize, result: usize) -> bool {
    let remaining = max as int - 1 - proof_reads as int;
    result as int == if remaining > 0 { remaining } else { 0 }
}

pub open spec fn is_idle_boundary(position: u64, event: SuffixEvent<'_>) -> bool {
    match event {
        SuffixEvent::Terminal(source) => 0 < source < position,
        SuffixEvent::Opened { conversation, generation } => conversation@.len() != 0 && generation != 0,
        _ => false,
    }
}

pub open spec fn legacy_suffix_step_rule(
    position: u64, turn: Option<u64>, verified_start: bool, event: SuffixEvent<'_>, result: SuffixStep,
) -> bool {
    let boundary = verified_start && is_idle_boundary(position, event);
    match result {
        SuffixStep::Boundary => boundary,
        SuffixStep::Enter(source) => !boundary && event == SuffixEvent::Terminal(source)
            && 0 < source < position && turn is None,
        SuffixStep::Message(source) => event is Message && turn == Some(source) && source < position,
        SuffixStep::ValidateStart => event == SuffixEvent::Start(position) && turn == Some(position),
        SuffixStep::Keep => !boundary && (event is Other || (turn is None && (event is Opened || event is Lifecycle))),
        SuffixStep::Corrupt => !boundary && match event {
            SuffixEvent::Terminal(source) => source == 0 || source >= position || turn is Some,
            SuffixEvent::Message => match turn {
                Some(source) => position <= source,
                None => true,
            },
            SuffixEvent::Start(source) => source != position || turn != Some(position),
            SuffixEvent::Opened { .. } | SuffixEvent::Lifecycle => turn is Some,
            SuffixEvent::Created => true,
            SuffixEvent::Other => false,
        },
    }
}

pub open spec fn legacy_suffix_membership_rule(
    event: &SuffixEvent<'_>, turn: Option<u64>, recorded: u64, result: bool,
) -> bool {
    result <==> (event == &SuffixEvent::Terminal(recorded)
        || (!(event is Terminal) && turn == Some(recorded)))
}

pub open spec fn legacy_suffix_row_rule(
    agent: &str, stored: &str, expected: u64, sequence: u64, timestamp: bool, result: bool,
) -> bool {
    result <==> (agent@ == stored@ && expected as int - sequence as int == 0 && timestamp)
}

pub open spec fn legacy_suffix_reply_action_rule<Reply>(
    previous: Option<Reply>, result: ReplyAction<Reply>,
) -> bool {
    match result {
        ReplyAction::Retain(reply) => previous == Some(reply),
        ReplyAction::Normalize => previous is None,
    }
}

pub open spec fn legacy_suffix_replay_row_rule<Row>(
    turn: Option<u64>, row: Row, result: Option<Row>,
) -> bool {
    match result {
        Some(selected) => turn is Some && selected == row,
        None => turn is None,
    }
}

pub open spec fn legacy_suffix_row_membership_rule(
    ordinal: StoredOrdinal, event: &SuffixEvent<'_>, turn: Option<u64>, recorded: Option<u64>, result: bool,
) -> bool {
    if ordinal is Missing || ordinal is Null {
        result
    } else {
        match recorded {
            Some(recorded) => legacy_suffix_membership_rule(event, turn, recorded, result),
            None => !result,
        }
    }
}

}
