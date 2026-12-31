verus! {

pub open spec fn transcript_row_rule(same_agent: bool, dated: bool, previous: u64, sequence: u64, through: Option<u64>, valid: bool) -> bool {
    valid <==> same_agent && dated && previous < sequence && (through matches Some(head) ==> sequence <= head)
}

pub open spec fn transcript_creation_rule(sequence: u64, same_lineage: bool, seen: bool, creation: TranscriptCreation) -> bool {
    match creation {
        TranscriptCreation::Accept => sequence == 1 && same_lineage && !seen,
        TranscriptCreation::Duplicate => sequence == 1 && same_lineage && seen,
        TranscriptCreation::Foreign => !(sequence == 1 && same_lineage),
    }
}

pub open spec fn transcript_turn_rule(open: bool, last: Option<u64>, turn: u64, valid: bool) -> bool {
    valid <==> !open && 0 < turn && (last matches Some(previous) ==> previous < turn)
}

pub open spec fn transcript_owner_rule(steering: bool, owner: bool, answered: bool, valid: bool) -> bool {
    valid <==> (owner || answered ==> steering)
}

pub open spec fn transcript_conversation_rule(
    held: Option<&str>, generation: Option<u64>, logged: Option<(&str, u64)>, matched: bool,
) -> bool {
    matched <==> match logged {
        None => held is None && generation is None,
        Some((id, number)) => generation == Some(number) && held is Some && held->Some_0@ == id@,
    }
}

pub open spec fn window_owner_rule(turn: u64, owner: u64, queued: Option<u64>, valid: bool) -> bool {
    valid <==> (queued == Some(owner) && owner < turn) || (queued is None && turn < owner)
}

pub open spec fn window_end_rule(turn: u64, owner: u64, terminal: Option<u64>, through: u64, end: Option<u64>) -> bool {
    let last = match terminal {
        Some(sequence) => sequence as int,
        None => vstd::math::min(through + 1, u64::MAX as int),
    };
    match end {
        Some(end) => end == last && turn < end && owner < end,
        None => last <= turn || last <= owner,
    }
}

pub open spec fn window_row_rule(previous: u64, sequence: u64, end: u64, inside: bool) -> bool {
    inside <==> previous < sequence < end
}

pub open spec fn window_active_rule(turn: u64, through: u64, last_seq: u64, active: Option<u64>, valid: bool) -> bool {
    valid <==> (through == last_seq ==> active == Some(turn))
}

}
