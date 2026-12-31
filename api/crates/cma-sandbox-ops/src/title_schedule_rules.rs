//! Local title discovery and scheduling bounds.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("title_schedule_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u16 = 20;

// Rule — Scheduling may continue only when the observed shutdown signal is false.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_watch_allows_work_rule(signal, result)))]
pub fn title_watch_allows_work(signal: Option<bool>) -> bool {
    matches!(signal, Some(false))
}

// Rule — Only an idle discovery lane with an empty queue and one free work slot may request another page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_discovery_allowed_rule(querying, queue_empty, inflight, capacity, result)))]
pub fn title_discovery_allowed(
    querying: bool,
    queue_empty: bool,
    inflight: usize,
    capacity: usize,
) -> bool {
    !querying && queue_empty && inflight < capacity
}

// Rule — Only a free slot at or after the next scheduled start may dispatch title work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_start_allowed_rule(inflight, capacity, due, result)))]
pub fn title_start_allowed(inflight: usize, capacity: usize, due: bool) -> bool {
    inflight < capacity && due
}

// Rule — Accept no more than the first twenty rows of the returned title page before filtering in-flight Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_queue_prefix_rule(rows, result)))]
pub fn title_queue_prefix(rows: usize) -> usize {
    if rows < PAGE_SIZE as usize {
        rows
    } else {
        PAGE_SIZE as usize
    }
}

// Rule — Preserve the order and duplicates of the first twenty original page rows that do not name an in-flight Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_queue_indices_rule(rows, in_flight, result@)))]
pub fn title_queue_indices(rows: &[&str], in_flight: &[&str]) -> Vec<usize> {
    let limit = title_queue_prefix(rows.len());
    let mut indices = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        title_queue_prefix_rule(rows.len(), limit),
        0 <= index <= limit,
        title_queue_selection(rows@, in_flight@, index as int, indices@),
        decreases limit - index,
    ))]
    while index < limit {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost previous = indices@; }
        if !crate::operation_rules::binding_alias_member(in_flight, rows[index]) {
            indices.push(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let rows = rows@;
            let live = in_flight@;
            let selected = indices@;
            assert forall|position: int| 0 <= position < selected.len() implies
                (#[trigger] selected[position] <= index && title_queue_eligible(rows, live, selected[position])) by {
                if position < previous.len() {
                    assert(selected[position] == previous[position]);
                } else {
                    assert(selected[position] == index);
                }
            };
            assert forall|i: usize| (i as int) <= index implies
                (#[trigger] selected.contains(i) <==> title_queue_eligible(rows, live, i)) by {
                if selected.contains(i) {
                    let position = choose|position: int| 0 <= position < selected.len() && selected[position] == i;
                    assert(title_queue_eligible(rows, live, selected[position]));
                }
                if title_queue_eligible(rows, live, i) {
                    let position = if i == index {
                        previous.len() as int
                    } else {
                        assert(previous.contains(i));
                        choose|position: int| 0 <= position < previous.len() && previous[position] == i
                    };
                    assert(0 <= position < selected.len() && selected[position] == i);
                }
            };
            assert forall|i: int| 0 < i < selected.len() implies
                selected[i - 1] < #[trigger] selected[i] by {
                if i < previous.len() {
                    assert(selected[i - 1] == previous[i - 1]);
                    assert(selected[i] == previous[i]);
                } else {
                    assert(selected[i - 1] == previous.last());
                    assert(selected[i] == index);
                }
            };
        }
        index += 1;
    }
    indices
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleFailure {
    InvalidHolder,
    InconsistentEvidence,
    GenerationUnavailable,
    EffectUnknown,
    Budget,
    Store,
}

// Rule — Each closed error tag emits its stable redacted diagnostic without data from the original error payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures title_failure_label_rule(failure, result)))]
pub fn title_failure_label(failure: TitleFailure) -> &'static str {
    match failure {
        TitleFailure::InvalidHolder => "title work failed: invalid holder",
        TitleFailure::InconsistentEvidence => "title work failed: inconsistent evidence",
        TitleFailure::GenerationUnavailable => "title work failed: generation unavailable",
        TitleFailure::EffectUnknown => "title work failed: provider effect unresolved",
        TitleFailure::Budget => "title work failed: budget refused",
        TitleFailure::Store => "title work failed: store unavailable",
    }
}
