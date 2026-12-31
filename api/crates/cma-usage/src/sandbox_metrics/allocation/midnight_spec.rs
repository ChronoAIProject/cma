verus! {

pub open spec fn midnight_join_rule(previous: RevisionEdge, next: RevisionEdge, cut: u64, joins: bool) -> bool {
    joins == (
        next.revision as int == previous.revision as int + 1
        || (next.revision == previous.revision
            && previous.start < cut < previous.end
            && next.start == previous.start && next.end == previous.end)
    )
}

pub open spec fn start_event_rule(from: u64, to: u64, created_at: u64, start: u64, end: u64, selected: bool) -> bool {
    selected == (created_at < from < to && start == from && end == from)
}

pub open spec fn appended_span(before: RevisionSpan, next: RevisionSpan, cut: Option<u64>, after: RevisionSpan) -> bool {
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

pub open spec fn tail_anchor_rule(last: Option<RevisionEdge>, revision: u64, allowed: bool) -> bool {
    allowed == (last is None || last->0.revision == revision)
}

pub open spec fn pushed_edge(before: RevisionSpan, edge: RevisionEdge, after: RevisionSpan) -> bool {
    &&& after.first == if before.last is None { Some(edge) } else { before.first }
    &&& after.last == Some(edge)
    &&& after.broken == (before.broken || (before.last is Some
        && edge.revision as int != before.last->0.revision as int + 1))
}

pub open spec fn joined_continuity(before: Continuity, right: Continuity, after: Continuity, complete: bool) -> bool {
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

pub open spec fn prepended_evidence(before: Continuity, prepared: Continuity, after: Continuity) -> bool {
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

pub open spec fn observed_edge(
    before: Continuity, created_at: u64, edge: RevisionEdge,
    expected: EventScope<'_>, actual: EventScope<'_>, covered_to: u64, kind: UsageEventKind,
    after: Continuity, scope_valid: bool,
) -> bool {
    let owned = actual.sandbox@ == expected.sandbox@ && actual.owner@ == expected.owner@;
    observed_edge_ownership(before, created_at, edge, owned, covered_to, kind, after, scope_valid)
}

pub open spec fn observed_edge_ownership(
    before: Continuity, created_at: u64, edge: RevisionEdge, owned: bool,
    covered_to: u64, kind: UsageEventKind, after: Continuity, scope_valid: bool,
) -> bool {
    let at_boundary = edge.start == before.boundary && edge.end == before.boundary;
    let from = if before.from >= created_at { before.from } else { created_at };
    let selected = from < before.to && edge.start <= edge.end
        && from < edge.end && edge.start < before.to;
    let start = if from >= edge.start { from } else { edge.start };
    let end = if before.to <= edge.end { before.to } else { edge.end };
    let rejected = start < end && (start < covered_to || kind is Baseline);
    &&& after.from == before.from
    &&& after.to == before.to
    &&& after.boundary == before.boundary
    &&& after.with_start == before.with_start
    &&& after.tail_revision == before.tail_revision
    &&& scope_valid == (at_boundary || (owned && !rejected))
    &&& if at_boundary && created_at < before.boundary && before.boundary < before.to {
        if owned {
            pushed_edge(before.at_start, edge, after.at_start)
        } else {
            after.at_start.broken && after.at_start.first == before.at_start.first
                && after.at_start.last == before.at_start.last
        }
    } else {
        after.at_start == before.at_start
    }
    &&& if !at_boundary && owned && !rejected && selected {
        pushed_edge(before.observed, edge, after.observed)
    } else {
        after.observed == before.observed
    }
}

pub open spec fn finalized_evidence(before: Continuity, after: Continuity) -> bool {
    &&& after.from == before.from
    &&& after.to == before.to
    &&& after.boundary == before.boundary
    &&& after.at_start == before.at_start
    &&& after.observed == before.observed
    &&& after.tail_revision == before.tail_revision
    &&& appended_span(before.at_start, before.observed, None, after.with_start)
}

pub open spec fn merged_slice(
    before: Continuity, right: Continuity, left_complete: bool, right_complete: bool,
    after: Continuity, decision: CoverageDecision,
) -> bool {
    let continuous = before.to == right.from && right.boundary == right.from && !after.observed.broken;
    &&& joined_continuity(before, right, after, continuous)
    &&& decision.keep_tail == match right.tail_revision {
        Some(revision) => tail_anchor_rule(after.observed.last, revision, true),
        None => true,
    }
    &&& decision.complete == (left_complete && right_complete && continuous && decision.keep_tail)
}

} // verus!
