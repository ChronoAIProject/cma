use cma_sandbox_adapter::provider_model_policy::*;
use vstd::prelude::*;

verus! {

pub fn check_provider_running_status() {
    let lowercase = [b'r', b'u', b'n', b'n', b'i', b'n', b'g'];
    let mixed = [b'R', b'u', b'N', b'n', b'I', b'n', b'G'];
    let longer = [b'r', b'u', b'n', b'n', b'i', b'n', b'g', b' '];
    let shorter = [b'r', b'u', b'n', b'n', b'i', b'n'];
    let lower = provider_status_is_running(Some(&lowercase));
    let upper_final = provider_status_is_running(Some(&mixed));
    let extra = provider_status_is_running(Some(&longer));
    let missing = provider_status_is_running(Some(&shorter));
    let absent = provider_status_is_running(None);
    assert(lower && upper_final && !extra && !missing && !absent); // checks provider_status_is_running_rule with provider_model::check_provider_running_status in provider_model::provider_running_uses_exact_ascii_word_and_optional_status
}

pub fn check_provider_http_rejection(status: u16) {
    let actual = provider_http_rejection(status);
    let not_found = provider_http_rejection(404);
    let rate_limited = provider_http_rejection(429);
    let neighbor = provider_http_rejection(430);
    assert(not_found == ProviderHttpRejection::Unavailable // checks provider_http_rejection_rule with provider_model::check_provider_http_rejection in provider_model::provider_http_rejection_accepts_only_the_exact_exception_statuses
        && rate_limited == ProviderHttpRejection::AtCapacity
        && neighbor == ProviderHttpRejection::Rejected
        && actual == (if status == 404 { ProviderHttpRejection::Unavailable }
            else if status == 429 { ProviderHttpRejection::AtCapacity }
            else { ProviderHttpRejection::Rejected }));
}

}
