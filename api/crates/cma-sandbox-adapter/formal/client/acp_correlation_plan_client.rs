use cma_sandbox_adapter::acp_correlation_plan::{
    call_validation_plan, permission_call_plan, CallValidation, CallValue, PermissionCallPlan,
};
use vstd::prelude::*;

verus! {

pub fn check_permission_call_plan(observed: Option<u64>, bounded: bool) {
    let plan = permission_call_plan(observed, bounded);
    let ghost exact = match observed {
        None => plan is Missing,
        Some(id) if bounded => plan == PermissionCallPlan::ValidateThenClone(id),
        Some(id) => plan == PermissionCallPlan::CloneThenValidate(id),
    };
    assert(exact); // checks permission_call_plan_rule with acp_correlation_plan_client::check_permission_call_plan in acp_correlation_plan::permission_call_keeps_the_original_id_and_effect_order
    let missing = permission_call_plan(None::<u64>, true);
    let legacy = permission_call_plan(Some(41u64), false);
    assert(missing is Missing);
    assert(legacy == PermissionCallPlan::CloneThenValidate(41));
}

pub fn check_call_validation_plan(id: u64, bounded: bool) {
    let scalar = call_validation_plan(CallValue::StringOrNumber(id), bounded);
    let other = call_validation_plan(CallValue::Other(id), bounded);
    let ghost exact = if bounded {
        scalar == CallValidation::Bounded(id) && other is Refuse
    } else {
        scalar == CallValidation::Legacy(id) && other == CallValidation::Legacy(id)
    };
    assert(exact); // checks call_validation_rule with acp_correlation_plan_client::check_call_validation_plan in acp_correlation_plan::bounded_validation_serializes_only_original_scalar_ids
    let legacy_other = call_validation_plan(CallValue::Other(42u64), false);
    let bounded_other = call_validation_plan(CallValue::Other(42u64), true);
    assert(legacy_other == CallValidation::Legacy(42) && bounded_other is Refuse);
}

}
