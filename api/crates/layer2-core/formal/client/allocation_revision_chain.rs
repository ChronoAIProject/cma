#![feature(proc_macro_hygiene)]

#[path = "../../src/sandbox_metrics/allocation/revision_chain.rs"]
mod revision_chain;
use revision_chain::RevisionChain;
use vstd::prelude::*;

verus! {
pub fn check_empty_chain() {
    let start = RevisionChain::new();
    assert(start.last.is_none() && start.contiguous); // checks empty_chain as allocation_revision_empty with check_empty_chain in sandbox_metrics::allocation::tests::consecutive_zero_duration_revisions_preserve_coverage
}

pub fn check_observation() {
    let chain = RevisionChain::new().observe(10, 20, 10, 12, 5);
    let chain = chain.observe(10, 20, 12, 12, 6);
    assert(chain.last == Some(6) && chain.contiguous);
    let chain = chain.observe(10, 20, 12, 12, 7);
    let chain = chain.observe(10, 20, 12, 15, 8);
    assert(chain.last == Some(8) && chain.contiguous);

    let prefix = RevisionChain::new().observe(10, 20, 10, 12, 5);
    let no_six = prefix.observe(10, 20, 12, 12, 7).observe(10, 20, 12, 15, 8);
    assert(no_six.last == Some(8) && !no_six.contiguous);
    let no_seven = prefix.observe(10, 20, 12, 12, 6).observe(10, 20, 12, 15, 8);
    assert(no_seven.last == Some(8) && !no_seven.contiguous);

    let edge = prefix.observe(10, 20, 20, 20, 99);
    assert(edge.last == Some(5) && edge.contiguous); // checks observed_revision as allocation_revision_observe with check_observation in sandbox_metrics::allocation::tests::consecutive_zero_duration_revisions_preserve_coverage
    let max = RevisionChain::new().observe(10, 20, 12, 12, u64::MAX);
    let next = max.observe(10, 20, 12, 12, 0);
    assert(!next.contiguous);
}

pub fn check_complete() {
    let good = RevisionChain::new().observe(10, 20, 12, 12, 6);
    let complete = good.complete(0);
    assert(complete);
    let unknown = good.complete(5);
    assert(!unknown); // checks complete_coverage as allocation_revision_complete with check_complete in sandbox_metrics::allocation::tests::missing_interior_revisions_refuse_completeness_even_with_zero_unknown_seconds
    let bad = good.observe(10, 20, 12, 15, 8);
    let complete = bad.complete(0);
    assert(!complete);
}

pub fn check_general_transition(previous: RevisionChain, from: u64, to: u64, at: u64, revision: u64)
    requires from < at < to,
{
    let next = previous.observe(from, to, at, at, revision);
    assert(next.last == Some(revision));
    assert(next.contiguous == (previous.contiguous && (previous.last.is_none() || revision as int == previous.last.unwrap() as int + 1)));
}
}
