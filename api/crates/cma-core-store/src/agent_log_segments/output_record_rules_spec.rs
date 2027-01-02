verus! {

pub open spec fn output_record_row_rule(
    record: RecordCase<u64, (u64, u64), (u64, &str)>, row: Option<OutputRecordRow<'_>>,
) -> bool {
    match record {
        RecordCase::TurnOutput(turn) => (row matches Some(row) && row.kind@ == "turn_output"@
            && row.key == OutputKey::Turn(turn) && row.position is None),
        RecordCase::OutputChange((turn, ordinal)) => {
            &&& (row is Some <==> turn <= i64::MAX && ordinal <= i64::MAX)
            &&& (row matches Some(row) ==> row.kind@ == "output_change"@
                && row.key == OutputKey::Change { turn, ordinal }
                && (row.position matches Some(position) && position.0 as int == turn && position.1 as int == ordinal))
        },
        RecordCase::ToolOutput((turn, call)) => (row matches Some(row) && row.kind@ == "tool_output"@
            && row.key == OutputKey::Tool { turn, call } && row.position is None),
        _ => row is None,
    }
}

pub open spec fn output_record_budget_rule(bytes: usize, fits: bool) -> bool {
    fits <==> bytes <= 262_144
}

pub open spec fn output_fold_step_rule<I>(event: LogEvent, index: Option<I>, step: FoldStep<I>) -> bool {
    &&& (step is Start <==> event is TurnStarted)
    &&& (step is Skip <==> !(event is TurnStarted) && index is None)
    &&& (step matches FoldStep::Advance(open) ==> index == Some(open))
}

pub open spec fn output_rows_rule<T>(index: T, change: Option<T>, tool: Option<T>, rows: Seq<T>) -> bool {
    &&& rows.len() == 1 + (if change is Some { 1int } else { 0 }) + (if tool is Some { 1int } else { 0 })
    &&& rows[0] == index
    &&& (change matches Some(row) ==> rows[1] == row)
    &&& (tool matches Some(row) ==> rows[rows.len() - 1] == row)
}

pub open spec fn stored_tool_row_rule<I, C, T>(row: Option<RecordCase<I, C, T>>, stored: ToolRow<T>) -> bool {
    &&& (stored is Absent <==> row is None)
    &&& (stored is Stored <==> (row matches Some(record) && record is ToolOutput))
    &&& (stored matches ToolRow::Stored(tool) ==> row == Some(RecordCase::<I, C, T>::ToolOutput(tool)))
}

}
