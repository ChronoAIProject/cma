#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claims_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeClaimPlan<Observed, Post> {
    Reuse(Observed),
    Observe(Observed, Post),
    Create(Option<Post>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_plan_rule(observed, post, result)))]
pub fn native_claim_plan<Observed, Post>(
    observed: Option<Observed>,
    post: Option<Post>,
) -> NativeClaimPlan<Observed, Post> {
    match (observed, post) {
        (Some(actual), Some(post)) => NativeClaimPlan::Observe(actual, post),
        (Some(actual), None) => NativeClaimPlan::Reuse(actual),
        (None, post) => NativeClaimPlan::Create(post),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_matches_receipt_rule(recorded_name, desired_name, uid_valid, result)))]
pub fn native_claim_matches_receipt(
    recorded_name: &str,
    desired_name: &str,
    uid_valid: bool,
) -> bool {
    recorded_name == desired_name && uid_valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_assignment_rule(recorded, observed, result)))]
pub fn native_claim_assignment_matches(recorded: Option<&str>, observed: Option<&str>) -> bool {
    match recorded {
        None => true,
        Some(expected) => matches!(observed, Some(actual) if actual == expected),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_no_overrides_rule(env, volume_templates, lifecycle, pod_metadata, result)))]
pub fn native_claim_no_overrides(
    env: NativeClaimOverrideShape,
    volume_templates: NativeClaimOverrideShape,
    lifecycle: NativeClaimOverrideShape,
    pod_metadata: NativeClaimOverrideShape,
) -> bool {
    use NativeClaimOverrideShape::{Array, Missing, Object};
    matches!(env, Missing | Array(0))
        && matches!(volume_templates, Missing | Array(0))
        && matches!(lifecycle, Missing | Object(0))
        && matches!(pod_metadata, Missing | Object(0))
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeClaimOverrideShape {
    Missing,
    Array(usize),
    Object(usize),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NativeClaimJournal<J, S> {
    Ordinary,
    MissingKey,
    MissingScope,
    Journaled(J, S),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_journal_rule(journal, key, scope, result)))]
pub fn native_claim_journal<J, S>(
    journal: Option<J>,
    key: Option<&str>,
    scope: Option<S>,
) -> NativeClaimJournal<J, S> {
    match (journal, key, scope) {
        (None, _, _) => NativeClaimJournal::Ordinary,
        (Some(_), None, _) => NativeClaimJournal::MissingKey,
        (Some(_), Some(_), None) => NativeClaimJournal::MissingScope,
        (Some(journal), Some(_), Some(scope)) => NativeClaimJournal::Journaled(journal, scope),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_claim_delete_absence_rule(code, result)))]
pub fn native_claim_delete_was_absent(code: u16) -> bool {
    code == 404
}
