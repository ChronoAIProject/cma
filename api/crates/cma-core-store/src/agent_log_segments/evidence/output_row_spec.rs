verus! {

pub open spec fn seeks(seek: (Option<i64>, Option<i64>), turn: u64, ordinal: u64) -> bool {
    seek.0 is Some && seek.1 is Some && seek.0->0 as int == turn && seek.1->0 as int == ordinal
}

pub open spec fn output_row_sound(row: OutputRow, through: u64, stored: (&str, &str), seek: (Option<i64>, Option<i64>)) -> bool {
    match row {
        OutputRow::Index { valid, agent, last, key } => valid && agent.0@ == agent.1@ && last <= through
            && seek == (None::<i64>, None::<i64>) && stored.0@ == "turn_output"@ && stored.1@ == key@,
        OutputRow::Change { valid, turn, ordinal, source, key } => valid && source <= through
            && seeks(seek, turn, ordinal) && stored.0@ == "output_change"@ && stored.1@ == key@,
        OutputRow::Tool { valid, key } => valid
            && seek == (None::<i64>, None::<i64>) && stored.0@ == "tool_output"@ && stored.1@ == key@,
        OutputRow::Other => seek == (None::<i64>, None::<i64>),
    }
}

pub open spec fn output_evidence_row_rule(row: OutputRow, through: u64, stored: (&str, &str), seek: (Option<i64>, Option<i64>), verdict: OutputRowVerdict) -> bool {
    let sound = output_row_sound(row, through, stored, seek);
    match verdict {
        OutputRowVerdict::Checked => sound && !(row is Other),
        OutputRowVerdict::NoOutput => sound && row is Other,
        OutputRowVerdict::Refused => !sound,
    }
}

}
