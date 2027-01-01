use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn answer_in_snapshot(sequence: u64, through: u64, accepted: bool) -> bool {
    accepted <==> 1 <= sequence <= through
}

pub open spec fn answer_message_owner(requested: u64, evidence: Option<MessageEvidence>, turn: Option<u64>) -> bool {
    match evidence {
        Some(message) => {
            &&& (turn is Some) <==> (message.role is Agent && message.sequence == requested && message.turn < requested)
            &&& (turn matches Some(found) ==> found == message.turn)
        },
        None => turn is None,
    }
}

pub open spec fn answer_points_rule(
    requested: u64, turn: u64, last_answer: Option<u64>,
    end: Option<u64>, result: AnswerPoints,
) -> bool {
    &&& (result is NotFound) <==> (last_answer != Some(requested))
    &&& (result is Read) <==> (last_answer == Some(requested) && end is Some)
    &&& (result is Corrupt) <==> (last_answer == Some(requested) && end is None)
    &&& (result matches AnswerPoints::Read(points) ==> points@[0] == turn && end == Some(points@[1]))
}

pub open spec fn answer_terminal_rule(
    turn: u64, completed_at: Option<&str>, observed: Option<(u64, &str)>, accepted: bool,
) -> bool {
    accepted <==> (completed_at matches Some(at) && observed matches Some((sequence, time))
        && turn == sequence && at@ == time@)
}

pub open spec fn answer_text_rule(trimmed: &[u8], present: bool) -> bool {
    present <==> trimmed@.len() > 0
}

}
