//! Exercise the retained choice policy compiled into the adapter.

#[path = "../../src/hosted/acp_choice_refusal.rs"]
mod acp_choice_refusal;

use acp_choice_refusal::classify_choice_refusal;
use vstd::prelude::*;

verus! {

fn answered_error_gets_at_most_one_retry() {
    let first = classify_choice_refusal(true, true);
    let second = classify_choice_refusal(true, false);
    assert(first is RetryOnce && second is KeepCurrent); // checks retained_choice_refusal with acp_choice_refusal::answered_error_gets_at_most_one_retry in hosted::live::acp_loaded_choices::tests::one_retry_is_spent_across_model_effort_and_reload
}

fn absent_error_never_allows_fallback(retry: bool) {
    let result = classify_choice_refusal(false, retry);
    assert(result is AwaitConfirmation);
}

}
