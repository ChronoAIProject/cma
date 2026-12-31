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

#[test]
fn native_correlation_respects_json_encoding_and_keeps_the_original_id() {
    use cma_sandbox_adapter::acp_correlation::{permission_call, valid_call_with_policy};
    use serde_json::json;

    for (id, accepted) in [
        (json!("x".repeat(254)), true),
        (json!("x".repeat(255)), false),
        (json!("\n".repeat(127)), true),
        (json!("\n".repeat(128)), false),
        (json!(42), true),
        (json!({"id": "nested"}), false),
    ] {
        for bounded in [true, false] {
            assert_eq!(valid_call_with_policy(&id, bounded), accepted);
            assert_eq!(
                permission_call(&json!({ "id": &id }), bounded),
                accepted.then(|| id.clone()),
            );
        }
    }
    assert_eq!(permission_call(&json!({}), true), None);
    assert_eq!(permission_call(&json!({}), false), None);
}
