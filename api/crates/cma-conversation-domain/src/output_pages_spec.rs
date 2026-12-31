verus! {

pub open spec fn output_page_bound_rule(kind: OutputPageKind, limit: u16, valid: bool) -> bool {
    valid <==> limit > 0 && (kind is Changes ==> limit <= OUTPUT_PAGE_CHANGES)
        && (kind is Source ==> limit <= OUTPUT_PAGE_POINTS)
}

pub open spec fn output_change_coverage_rule(changes: u64, from: u64, limit: u16, returned: usize, valid: bool) -> bool {
    let end = from as int + returned as int;
    valid <==> from <= changes && end <= changes && returned <= limit
        && (end == changes || returned == limit)
}

pub open spec fn output_source_coverage_rule(turn: u64, through: u64, after: u64, limit: u16, returned: usize, valid: bool) -> bool {
    let end = after as int + returned as int;
    valid <==> turn as int - 1 <= after <= through && end <= through && returned <= limit
        && (end == through || returned == limit)
}

pub open spec fn output_point_references_rule(sequences: Seq<u64>, valid: bool) -> bool {
    valid <==> 0 < sequences.len() <= OUTPUT_PAGE_POINTS
        && (forall |i: int| 0 < i < sequences.len() ==> sequences[i - 1] < #[trigger] sequences[i])
}

pub open spec fn output_points_rule(
    requested: Seq<u64>, returned: Seq<u64>, same_agent: bool, through: u64, matched: bool,
) -> bool {
    matched <==> same_agent && returned =~= requested
        && (forall |i: int| 0 <= i < returned.len() ==> #[trigger] returned[i] <= through)
}

pub open spec fn output_source_row_rule(after: u64, offset: u64, sequence: u64, same_agent: bool, valid: bool) -> bool {
    valid <==> same_agent && sequence as int == after + offset + 1
}

pub open spec fn output_change_row_rule(from: u64, offset: u64, ordinal: u64, same_turn: bool, valid: bool) -> bool {
    valid <==> same_turn && ordinal as int == from + offset
}

}
