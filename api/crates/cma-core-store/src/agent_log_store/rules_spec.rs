use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn log_visit_span_rule(after: u64, through: u64, limit: u16, predecessor: bool, head: Option<u64>, span: Option<(u64, u64)>) -> bool {
    let last = if head is Some { head->0 } else { 0 };
    &&& (span is Some) == (after <= through <= last)
    &&& span matches Some((start, end)) ==> {
        &&& end == vstd::math::min(through as int, after + limit)
        &&& start == if predecessor { vstd::math::max(after - 1, 0) } else { after as int }
    }
}

pub open spec fn requested_position_rule(sequence: u64, head: u64, inside: bool) -> bool {
    inside == (0 < sequence <= head)
}

pub open spec fn log_command_row_rule<T>(agent: &str, owner: &str, sequence: u64, operation: (u64, Option<&T>), turn: (u64, Option<&T>), row: CommandRow) -> bool {
    let first = owner@ == agent@ && sequence == operation.0 && operation.1 is None;
    match row {
        CommandRow::Operation => first,
        CommandRow::Turn => !first && owner@ == agent@ && sequence == turn.0 && turn.1 is None,
        CommandRow::Other => !first && !(owner@ == agent@ && sequence == turn.0 && turn.1 is None),
    }
}

}
