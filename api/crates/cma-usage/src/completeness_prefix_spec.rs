verus! {

pub open spec fn projected_frontier_rule(projected: Option<u64>, captured: u64, sequence: u64, result: ProjectedFrontier) -> bool {
    let present = projected is Some;
    let valid = present && 0 < projected.unwrap() <= captured;
    match result {
        ProjectedFrontier::Wait => !present || (valid && sequence == 0),
        ProjectedFrontier::Invalid => present && !valid,
        ProjectedFrontier::AtHead(revision) => valid && sequence > 0 && revision == projected.unwrap() == captured,
        ProjectedFrontier::ReadCapture(revision) => valid && sequence > 0 && revision == projected.unwrap() < captured,
    }
}

pub open spec fn completed_capture_rule(
    capture: CompletedCapture<'_>, expected: CaptureLink<'_>, bounds: (u64, u64), result: Option<u64>,
) -> bool {
    let actual = capture.link;
    let owns_revision = actual.stream@ == expected.stream@ && actual.owner@ == expected.owner@
        && actual.sandbox@ == expected.sandbox@ && actual.revision == expected.revision;
    let finished = capture.complete && !capture.held && !capture.gap
        && capture.next_second == Some(capture.end);
    let in_source = bounds.0 <= capture.start <= capture.end <= bounds.1;
    (result == Some(capture.end) <==> owns_revision && finished && in_source)
        && (result is Some ==> result.unwrap() == capture.end)
}

pub open spec fn multipart_predecessor_rule(
    current: u64, first: u64, previous: u64, declared_digest: Option<&str>, actual_digest: &str, result: bool,
) -> bool {
    result <==> (2 <= previous < first <= current && previous as int + 1 == first
        && declared_digest is Some && declared_digest.unwrap()@ == actual_digest@)
}

pub open spec fn closed_minute_rule(minute: u64, capture: u64, through: u64, caught_up: bool, result: ClosedMinute) -> bool {
    let next = minute as int + 60;
    let valid = minute % 60 == 0 && minute >= capture - (capture as int) % 60 && next <= u64::MAX;
    match result {
        ClosedMinute::Invalid => !valid,
        ClosedMinute::Wait => valid && through < next && (!caught_up || through <= minute),
        ClosedMinute::Full { end } => valid && end == next <= through,
        ClosedMinute::CheckRetirement { end, next_minute } => valid && caught_up && minute < through < next
            && end == through && next_minute == next,
    }
}

pub open spec fn closes_retirement_rule(e: RetirementEvidence<'_>, through: u64, result: bool) -> bool {
    result <==> (e.complete == Some(true) && !e.projection_hold && !e.source_gap
        && e.ended_at == through && e.status@ == "retired"@
        && e.terminated && !e.running && e.disk_gib == 0)
}

}
