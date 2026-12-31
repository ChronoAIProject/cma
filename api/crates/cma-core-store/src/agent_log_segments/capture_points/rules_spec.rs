verus! {

pub open spec fn captured_sequence_rule(
    agent: &str, stored: &str, requested: &[u64], index: usize, sequence: u64, result: bool,
) -> bool {
    result <==> (agent@ == stored@ && index < requested@.len()
        && requested@[index as int] == sequence)
}

pub open spec fn captured_sequence_count_rule(requested: usize, observed: usize, result: bool) -> bool {
    result <==> (observed as int - requested as int == 0)
}

pub open spec fn capture_point_source_rule<Budget, Cursor>(
    budget: Option<Budget>, cursor: Option<Cursor>, source: CaptureSource<Budget, Cursor>,
) -> bool {
    match source {
        CaptureSource::Preview(selected) => budget == Some(selected),
        CaptureSource::Cursor(selected) => budget is None && cursor == Some(selected),
        CaptureSource::Missing => budget is None && cursor is None,
    }
}

}
