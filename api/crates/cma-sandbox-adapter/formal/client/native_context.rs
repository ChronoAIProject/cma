use cma_sandbox_adapter::native_context_policy::*;
use vstd::prelude::*;

verus! {

pub fn context_observation_preserves_state_priority() {
    proof {
        reveal_strlit("Suspended"); reveal_strlit("terminating"); reveal_strlit("suspended");
        reveal_strlit("running"); reveal_strlit("pending"); reveal_strlit("Other");
    }
    let deleting = native_context_state(true, Some("Suspended"), true);
    let suspended = native_context_state(false, Some("Suspended"), true);
    let running = native_context_state(false, Some("Other"), true);
    let pending = native_context_state(false, None, false);
    assert(deleting@ == "terminating"@ && suspended@ == "suspended"@ && running@ == "running"@ && pending@ == "pending"@); // checks native_context_state_rule with native_context::context_observation_preserves_state_priority in native_context::context_checks_fresh_runtime_and_publication
}

pub fn pending_observation_keeps_the_original_attempts_and_delays() {
    let first = native_context_refresh_delay(0, 0);
    let fast = native_context_refresh_delay(1, 29_999_999_999);
    let slow = native_context_refresh_delay(1, 30_000_000_000);
    let last = native_context_refresh_delay(2, 0);
    assert(first == Some(250) && fast == Some(250) && slow == Some(500) && last == None); // checks native_context_refresh_rule with native_context::pending_observation_keeps_the_original_attempts_and_delays in native_context::context_checks_fresh_runtime_and_publication
}

pub fn hydration_needs_the_original_live_receiver() {
    proof { reveal_strlit("container"); reveal_strlit(""); }
    let ready = native_context_hydration_matches(true, true, Some("container"), Some(0));
    let moved = native_context_hydration_matches(false, true, Some("container"), Some(0));
    let stopped = native_context_hydration_matches(true, false, Some("container"), Some(0));
    let absent = native_context_hydration_matches(true, true, None, Some(0));
    let empty = native_context_hydration_matches(true, true, Some(""), Some(0));
    let previous = native_context_hydration_matches(true, true, Some("container"), Some(-1));
    let unknown = native_context_hydration_matches(true, true, Some("container"), None);
    assert(ready && !moved && !stopped && !absent && !empty && !previous && !unknown); // checks native_context_hydration_rule with native_context::hydration_needs_the_original_live_receiver in native_context::context_checks_fresh_runtime_and_publication
}

pub fn context_publication_reuses_only_the_same_complete_assignment() {
    let existing = native_context_publication(Some((true, true)), false, 2, 2);
    let changed_home = native_context_publication(Some((true, false)), false, 2, 2);
    let changed_assignment = native_context_publication(Some((false, true)), false, 2, 2);
    let replace = native_context_publication(Some((false, false)), true, 2, 2);
    let new = native_context_publication(None, true, 1, 2);
    let evict = native_context_publication(None, true, 2, 2);
    let invalidated = native_context_publication(None, false, 2, 2);
    assert(existing is Reuse && changed_home is Changed && changed_assignment is Changed && replace is Publish && new is Publish && evict is EvictAndPublish && invalidated is Changed); // checks native_context_publication_rule with native_context::context_publication_reuses_only_the_same_complete_assignment in native_context::context_checks_fresh_runtime_and_publication
}

}
