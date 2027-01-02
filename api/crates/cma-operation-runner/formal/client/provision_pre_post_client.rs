use cma_operation_runner::fenced_timeout::provision_pre_post_rules::{
    provision_pre_post, PrePostAction, PrePostObservation,
};
use vstd::prelude::*;

verus! {

pub fn check_provision_pre_post(observed: PrePostObservation<u64, u64>, attempt: u32) {
    let action = provision_pre_post(observed, attempt);
    assert(forall|result: Result<u64, u64>| action == PrePostAction::Returned(result) <==> observed == PrePostObservation::Provider(result)); // checks provision_pre_post_result with provision_pre_post_client::check_provision_pre_post in fenced_timeout::provision_pre_post::pre_post_keeps_the_provider_result_and_the_retry_ties
}

}
