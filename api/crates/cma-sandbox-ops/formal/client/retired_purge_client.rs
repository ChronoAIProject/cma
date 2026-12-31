use cma_sandbox_ops::retired_purge_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_retired_purge_count_rule(outcome: RetiredPurgeOutcome) {
    let count = retired_purge_count(outcome);
    assert(count <= 1);
    let completed = retired_purge_count(RetiredPurgeOutcome::Purged);
    assert(completed == 1);
    let deferred = retired_purge_count(RetiredPurgeOutcome::Deferred);
    assert(deferred == 0); // checks retired_purge_count_rule with retired_purge_client::check_retired_purge_count_rule in retired_purge::retired_purge_count_rule
}

pub fn check_remember_purge_failure_rule(failure: PurgeFailure, saw_error: bool) {
    let selected = remember_purge_failure(failure, saw_error);
    assert(saw_error ==> !selected);
    let first = remember_purge_failure(PurgeFailure::Other, false);
    assert(first);
    let later = remember_purge_failure(PurgeFailure::Other, true);
    assert(!later);
    let missing = remember_purge_failure(PurgeFailure::NotFound, false);
    assert(!missing);
    let conflict = remember_purge_failure(PurgeFailure::Conflict, false);
    assert(!conflict); // checks remember_purge_failure_rule with retired_purge_client::check_remember_purge_failure_rule in retired_purge::remember_purge_failure_rule
}
}
