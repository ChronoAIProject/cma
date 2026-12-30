verus! {

pub(crate) open spec fn midnight_join_rule(previous: RevisionEdge, next: RevisionEdge, cut: u64, joins: bool) -> bool {
    joins == (
        next.revision as int == previous.revision as int + 1
        || (next.revision == previous.revision
            && previous.start < cut < previous.end
            && next.start == previous.start && next.end == previous.end)
    )
}

pub(crate) open spec fn start_event_rule(from: u64, to: u64, created_at: u64, start: u64, end: u64, selected: bool) -> bool {
    selected == (created_at < from < to && start == from && end == from)
}

pub(crate) open spec fn appended_span(before: RevisionSpan, next: RevisionSpan, cut: Option<u64>, after: RevisionSpan) -> bool {
    let connected = match (before.last, next.first) {
        (Some(left), Some(right)) => match cut {
            Some(at) => midnight_join_rule(left, right, at, true),
            None => right.revision as int == left.revision as int + 1,
        },
        _ => true,
    };
    &&& after.first == if before.last is None && next.first is Some { next.first } else { before.first }
    &&& after.last == if next.first is Some { next.last } else { before.last }
    &&& after.broken == (before.broken || next.broken || !connected)
}

pub(crate) open spec fn tail_anchor_rule(last: Option<RevisionEdge>, revision: u64, allowed: bool) -> bool {
    allowed == (last is None || last->0.revision == revision)
}

pub(crate) open spec fn pushed_edge(before: RevisionSpan, edge: RevisionEdge, after: RevisionSpan) -> bool {
    &&& after.first == if before.last is None { Some(edge) } else { before.first }
    &&& after.last == Some(edge)
    &&& after.broken == (before.broken || (before.last is Some
        && edge.revision as int != before.last->0.revision as int + 1))
}

pub(crate) open spec fn joined_continuity(before: Continuity, right: Continuity, after: Continuity, complete: bool) -> bool {
    &&& after.from == before.from
    &&& after.boundary == before.boundary
    &&& after.with_start == before.with_start
    &&& after.at_start == before.at_start
    &&& after.tail_revision == before.tail_revision
    &&& if before.to == right.from && right.boundary == right.from {
        &&& appended_span(before.observed, right.with_start, Some(right.from), after.observed)
        &&& after.to == right.to
        &&& complete == !after.observed.broken
    } else {
        &&& !complete
        &&& after.observed == before.observed
        &&& after.to == before.to
    }
}

pub(crate) open spec fn prepended_evidence(before: Continuity, prepared: Continuity, after: Continuity) -> bool {
    &&& after.boundary == before.boundary
    &&& after.from == before.from
    &&& after.to == before.to
    &&& after.observed == before.observed
    &&& after.tail_revision == before.tail_revision
    &&& if before.boundary == prepared.boundary {
        &&& appended_span(prepared.at_start, before.at_start, None, after.at_start)
        &&& appended_span(after.at_start, before.observed, None, after.with_start)
    } else {
        &&& after.at_start == before.at_start
        &&& after.with_start == before.with_start
    }
}

} // verus!
