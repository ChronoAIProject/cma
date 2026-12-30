//! Exercise the retained choice policy compiled into the adapter.

#[path = "../../src/hosted/acp_choice_refusal.rs"]
mod acp_choice_refusal;

use acp_choice_refusal::{classify_choice_refusal, ChoiceCall, RefusalDetail, RefusalAction};
use vstd::prelude::*;

verus! {

fn model_catalogue_gets_at_most_one_retry() {
    let first = classify_choice_refusal(ChoiceCall::Model, Some(-32603), RefusalDetail::UnknownModel, true);
    let second = classify_choice_refusal(ChoiceCall::Model, Some(-32603), RefusalDetail::UnknownModel, false);
    assert(first is RetryOnce);
    assert(second is KeepCurrent);
}

fn refusal_labels_are_specific_to_their_rpc() {
    let model = classify_choice_refusal(ChoiceCall::Model, Some(-32602), RefusalDetail::UnsupportedModelEffort, true);
    let config = classify_choice_refusal(ChoiceCall::Effort, Some(-32602), RefusalDetail::UnsupportedConfigEffort, false);
    let wrong = classify_choice_refusal(ChoiceCall::Model, Some(-32602), RefusalDetail::UnsupportedConfigEffort, true);
    assert(model is KeepCurrent);
    assert(config is KeepCurrent);
    assert(wrong is AwaitConfirmation);
}

fn absent_error_code_never_allows_fallback(method: ChoiceCall, detail: RefusalDetail, retry: bool) {
    let result = classify_choice_refusal(method, None, detail, retry);
    assert(result is AwaitConfirmation);
}

}
