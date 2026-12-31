//! Bound inbound ID validation before cloning or encoding rejected values.

use std::io::Cursor;

use serde_json::Value;

use crate::acp_correlation_plan::{
    call_validation_plan, permission_call_plan, CallValidation, CallValue, PermissionCallPlan,
};

use cma_runtime_wire::hosted::acp_inbound::{valid_call, MAX_CALL_BYTES};

// formal: core — Project the original JSON tag and apply the checked plan using Wire validation or serde_json::to_writer with the fixed-capacity Cursor. | acp_correlation_plan::call_validation_plan
pub fn valid_call_with_policy(call: &Value, bounded: bool) -> bool {
    let observed = match call {
        Value::String(_) | Value::Number(_) => CallValue::StringOrNumber(call),
        _ => CallValue::Other(call),
    };
    match call_validation_plan(observed, bounded) {
        CallValidation::Legacy(call) => valid_call(call),
        CallValidation::Bounded(call) => {
            // Use the same serializer as the legacy check so quotes, escapes and
            // numeric formatting count exactly. Cursor cannot grow this stack buffer.
            let mut encoded = [0; MAX_CALL_BYTES];
            serde_json::to_writer(Cursor::new(&mut encoded[..]), call).is_ok()
        }
        CallValidation::Refuse => false,
    }
}

// formal: core — Borrow the original JSON ID and perform validation and cloning in the checked order. | acp_correlation_plan::permission_call_plan
pub fn permission_call(frame: &Value, bounded: bool) -> Option<Value> {
    match permission_call_plan(frame.get("id"), bounded) {
        PermissionCallPlan::Missing => None,
        PermissionCallPlan::ValidateThenClone(call) => {
            valid_call_with_policy(call, true).then(|| call.clone())
        }
        PermissionCallPlan::CloneThenValidate(call) => {
            let call = call.clone();
            valid_call(&call).then_some(call)
        }
    }
}
