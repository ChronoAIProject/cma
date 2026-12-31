use cma_sandbox_ops::sandbox::reconciliation_platform_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_platform_spend_probe_rule() {
    let cached = platform_spend_probe(Some((true, Some(14_999_999_999))));
    assert(cached == SpendProbe::Cached(true));
    let at_boundary = platform_spend_probe(Some((true, Some(15_000_000_000))));
    assert(at_boundary == SpendProbe::Evaluate); // checks platform_spend_probe_rule with reconciliation_platform_client::check_platform_spend_probe_rule in reconciliation_platform::records_exact_calls_and_retries_a_failed_evaluation
    let rollback = platform_spend_probe(Some((false, None)));
    assert(rollback == SpendProbe::Evaluate);
    let first = platform_spend_probe(None);
    assert(first == SpendProbe::Evaluate);
}

pub fn check_platform_spend_evaluation_rule() {
    let no_policy = platform_spend_evaluation::<u32>(Some(true), Ok(None));
    assert(no_policy == SpendCompletion::Record(false));
    let error = platform_spend_evaluation(Some(true), Err(17u32));
    assert(error == (SpendCompletion::Retry { stop: true, error: 17u32 })); // checks platform_spend_evaluation_rule with reconciliation_platform_client::check_platform_spend_evaluation_rule in reconciliation_platform::records_exact_calls_and_retries_a_failed_evaluation
    let nothing_known = platform_spend_evaluation(None, Err(19u32));
    assert(nothing_known == (SpendCompletion::Retry { stop: false, error: 19u32 }));
    let fresh = platform_spend_evaluation::<u32>(Some(false), Ok(Some(true)));
    assert(fresh == SpendCompletion::Record(true));
}

} // verus!
