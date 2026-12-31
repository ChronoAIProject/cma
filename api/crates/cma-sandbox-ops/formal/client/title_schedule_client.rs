use cma_sandbox_ops::operation_rules::{binding_alias_member, binding_alias_subset};
use cma_sandbox_ops::title_schedule_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_title_watch_allows_work_rule() {
    let closed = title_watch_allows_work(None);
    assert(!closed); // checks title_watch_allows_work_rule with title_schedule_client::check_title_watch_allows_work_rule in title_schedule::scheduler::scheduler_drains_started_titles_when_shutdown_sender_closes
    let stopped = title_watch_allows_work(Some(true));
    assert(!stopped);
    let running = title_watch_allows_work(Some(false));
    assert(running);
}

pub fn check_title_discovery_allowed_rule(querying: bool, empty: bool, active: usize, limit: usize) {
    let allowed = title_discovery_allowed(querying, empty, active, limit);
    assert(allowed ==> !querying && empty && active < limit);
    let free = title_discovery_allowed(false, true, 3, 4);
    assert(free);
    let full = title_discovery_allowed(false, true, 4, 4);
    assert(!full); // checks title_discovery_allowed_rule with title_schedule_client::check_title_discovery_allowed_rule in title_schedule::title_schedule_gates
}

pub fn check_title_start_allowed_rule(active: usize, capacity: usize, due: bool) {
    let allowed = title_start_allowed(active, capacity, due);
    assert(allowed ==> active < capacity && due);
    let started = title_start_allowed(0, 4, true);
    assert(started);
    let early = title_start_allowed(0, 4, false);
    assert(!early); // checks title_start_allowed_rule with title_schedule_client::check_title_start_allowed_rule in title_schedule::title_schedule_gates
}

pub fn check_title_queue_prefix_rule(rows: usize) {
    let prefix = title_queue_prefix(rows);
    assert(prefix <= rows && prefix <= 20);
    let short = title_queue_prefix(19);
    assert(short == 19);
    let long = title_queue_prefix(21);
    assert(long == 20); // checks title_queue_prefix_rule with title_schedule_client::check_title_queue_prefix_rule in title_schedule::title_schedule_gates
}

pub fn check_title_queue_indices_rule(rows: &[&str], in_flight: &[&str]) {
    let selected = title_queue_indices(rows, in_flight);
    assert forall|position: int| 0 <= position < selected@.len() implies
        (#[trigger] selected@[position] < 20 && selected@[position] < rows@.len()) by {};
    let empty = title_queue_indices(&[], &[]);
    proof {
        if empty@.len() > 0 {
            assert(empty@[0] < 0);
        }
    }
    assert(empty.len() == 0);
    let duplicate = title_queue_indices(&["a", "b", "a"], &["b"]);
    assert(duplicate@.contains(0usize));
    assert(duplicate@.contains(2usize));
    assert(!duplicate@.contains(1usize)); // checks title_queue_indices_rule with title_schedule_client::check_title_queue_indices_rule in title_schedule::title_queue_keeps_original_order_and_duplicates_inside_the_prefix
}

pub fn check_title_failure_label_rule() {
    let invalid_holder = title_failure_label(TitleFailure::InvalidHolder);
    assert(invalid_holder@ == "title work failed: invalid holder"@);
    let inconsistent_evidence = title_failure_label(TitleFailure::InconsistentEvidence);
    assert(inconsistent_evidence@ == "title work failed: inconsistent evidence"@);
    let generation_unavailable = title_failure_label(TitleFailure::GenerationUnavailable);
    assert(generation_unavailable@ == "title work failed: generation unavailable"@);
    let effect_unknown = title_failure_label(TitleFailure::EffectUnknown);
    assert(effect_unknown@ == "title work failed: provider effect unresolved"@);
    let budget = title_failure_label(TitleFailure::Budget);
    assert(budget@ == "title work failed: budget refused"@);
    let store = title_failure_label(TitleFailure::Store);
    assert(store@ == "title work failed: store unavailable"@); // checks title_failure_label_rule with title_schedule_client::check_title_failure_label_rule in title_schedule::title_failure_labels_are_stable_and_content_free
}
}

verus! {
pub fn check_binding_alias_member_rule() {
    proof { reveal_strlit("target"); reveal_strlit("other"); }
    let aliases = &["target"];
    assert(aliases@[0]@ == "target"@);
    let present = binding_alias_member(aliases, "target");
    assert(present);
    let absent = binding_alias_member(&[], "other");
    assert(!absent); // checks binding_alias_member_rule with title_schedule_client::check_binding_alias_member_rule in title_schedule::title_queue_keeps_original_order_and_duplicates_inside_the_prefix
}

pub fn check_binding_alias_subset_rule() {
    proof { reveal_strlit("target"); reveal_strlit("other"); }
    let held = &["target", "other"];
    assert(held@[0]@ == "target"@ && held@[1]@ == "other"@);
    let current = &["target"];
    assert(current@[0]@ == "target"@);
    let accepted = binding_alias_subset(current, current);
    assert(accepted);
    let refused = binding_alias_subset(held, current);
    assert(!refused); // checks binding_alias_subset_rule with title_schedule_client::check_binding_alias_subset_rule in lifecycle_provision::lifecycle_inherited_scope_rule
}
}
