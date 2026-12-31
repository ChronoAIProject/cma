use cma_sandbox_adapter::acp_correlation_plan::{
    call_validation_plan, permission_call_plan, CallValidation, CallValue, PermissionCallPlan,
};

#[test]
fn permission_call_keeps_the_original_id_and_effect_order() {
    let id = "rpc-request";
    assert_eq!(
        permission_call_plan(Some(id), true),
        PermissionCallPlan::ValidateThenClone(id)
    );
    assert_eq!(
        permission_call_plan(Some(id), false),
        PermissionCallPlan::CloneThenValidate(id)
    );
    for bounded in [true, false] {
        assert_eq!(
            permission_call_plan(None::<&str>, bounded),
            PermissionCallPlan::Missing
        );
    }
}

#[test]
fn bounded_validation_serializes_only_original_scalar_ids() {
    assert_eq!(
        call_validation_plan(CallValue::StringOrNumber("original"), true),
        CallValidation::Bounded("original")
    );
    assert_eq!(
        call_validation_plan(CallValue::Other("container"), true),
        CallValidation::Refuse
    );
    for value in [CallValue::StringOrNumber("id"), CallValue::Other("id")] {
        assert_eq!(
            call_validation_plan(value, false),
            CallValidation::Legacy("id")
        );
    }
}
