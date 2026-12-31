verus! {

pub open spec fn evidence_row_rule(sealed: bool, same_agent: bool, dated: bool, cursor: u64, sequence: u64, next: bool) -> bool {
    next <==> !sealed && same_agent && dated && sequence == cursor + 1
}

pub open spec fn evidence_prefix_rule(ordinary: bool, operation: u64, turn: u64, start: Result<u64, PrefixRefusal>) -> bool {
    let adjacent = ordinary && turn == operation + 1;
    match start {
        Ok(before) => adjacent && before + 1 == operation,
        Err(PrefixRefusal::NotAnOrdinaryMessage) => !adjacent,
        Err(PrefixRefusal::NoEarlierRow) => adjacent && operation == 0,
    }
}

pub open spec fn command_rows_rule(rows: CommandRows, operation: u64, facts: IndexedTurn, matched: bool) -> bool {
    let named = rows.start == facts.turn && rows.fence == operation && rows.terminal == facts.end
        && rows.approval == facts.approval && rows.prewrite == (if rows.message { facts.prewrite } else { None });
    let placed = if rows.message {
        rows.fence + 1 == rows.start
    } else {
        rows.start < rows.fence && (facts.end matches Some(end) ==> rows.fence < end)
    };
    matched <==> named && placed && rows.fence <= rows.delivery
}

pub open spec fn approval_close_rule(ended: bool, pending: bool, rows: CommandRows, close: u64, closes: bool) -> bool {
    closes <==> ended && !pending && rows.message && rows.terminal is None
        && close > vstd::math::max(rows.delivery as int, rows.start as int)
        && (rows.approval matches Some(approval) ==> close > approval)
}

pub open spec fn pending_approval_rule(facts: IndexedTurn, requested: bool, sequence: u64, valid: bool) -> bool {
    valid <==> requested && facts.end is None && facts.approval is Some
        && facts.turn < sequence <= facts.approval->Some_0
}

pub open spec fn prewrite_end_rule(sequence: u64, end: Option<u64>, is_delivery: bool, same_time: bool, valid: bool) -> bool {
    valid <==> is_delivery && same_time && end is Some && sequence + 1 == end->Some_0
}

pub open spec fn certified_row_rule(sequence: u64, through: u64, same_agent: bool, dated: bool, valid: bool) -> bool {
    valid <==> same_agent && dated && 1 <= sequence <= through
}

pub open spec fn certified_end_rule(
    turn: u64, row: Option<TurnEndPoint>, outcome: CertifiedOutcome,
    source_completed: bool, lost_frames: u64, same_time: bool, matched: bool,
) -> bool {
    let ended = match row {
        Some(TurnEndPoint::Completed { turn: named }) => named == turn && source_completed
            && (outcome is Completed || (outcome is Failed && lost_frames > 0)),
        Some(TurnEndPoint::Failed { turn: named, certified }) =>
            named == turn && outcome is Failed && certified && !source_completed,
        Some(TurnEndPoint::Interrupted { turn: named, .. }) => named == turn && outcome is Interrupted,
        _ => false,
    };
    matched <==> (row is None && outcome is Active) || (same_time && ended)
}

pub open spec fn settled_head_rule(same_command: bool, seen: bool, cursor: u64, head: u64, observed: Option<u64>, settles: bool) -> bool {
    settles <==> same_command && seen && head == cursor && (observed matches Some(later) ==> later <= cursor)
}

}
