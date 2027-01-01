use cma_sandbox_ops::lifecycle_profile_refusal_rules::{
    lifecycle_profile_refusal, LifecycleProfileFailure as Input, LifecycleProfileRefusal as Output,
    LifecycleProfileStoreFailure,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_profile_refusal_rule(cause: &str) {
    let invalid = lifecycle_profile_refusal(Input::Store(LifecycleProfileStoreFailure::Conflict, cause));
    let conflict = lifecycle_profile_refusal(Input::Conflict(cause));
    let unavailable = lifecycle_profile_refusal(Input::Store(LifecycleProfileStoreFailure::Unavailable, cause));
    let forbidden = lifecycle_profile_refusal(Input::<&str>::Forbidden);
    assert(invalid == Output::Invalid(cause) && conflict == Output::Conflict(cause) && unavailable is Unavailable && forbidden is Forbidden); // checks lifecycle_profile_refusal_rule with lifecycle_profile_refusal_client::check_lifecycle_profile_refusal_rule in lifecycle_validation::profile_refusal_keeps_only_the_existing_details
}

}
