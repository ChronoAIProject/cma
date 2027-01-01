use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn decoded_source_row_rule(
    agent: &str, row: DecodedSource<'_>, expected: i64, end: i64, result: SourceRow,
) -> bool {
    let addressed = row.agent@ == agent@ && row.sequence as int == expected as int && expected <= end;
    &&& (result is SequenceConflict) == !addressed
    &&& (result is Accepted) == (addressed && ((row.event is Created) <==> expected == 1))
}

pub open spec fn retained_turn_witness_rule(
    agent: &str, turn: u64, row: Option<DecodedSource<'_>>, result: bool,
) -> bool {
    result == (row matches Some(row) && row.agent@ == agent@ && row.sequence == turn
        && (row.event matches SourceEvent::TurnStarted(start) && start == turn))
}

}
