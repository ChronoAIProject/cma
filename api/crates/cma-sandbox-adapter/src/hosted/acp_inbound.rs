//! Observe inbound ACP message headers and preserve the original retained permission.
use super::acp_inbound_policy::{
    inbound_method, inbound_response, inbound_terminal, locator_allowed, locator_identity,
    locator_scope, InboundMethod,
};
use agent_client_protocol_schema::v1::{PermissionOption, PermissionOptionKind};
use cma_runtime_wire::hosted::acp_inbound::{
    permission_id, valid_call, HostedPermissionLocator, PERMISSION_LOCATOR_VERSION,
};
use cma_runtime_wire::PermissionLocator;
use cma_sandbox_contract::conversation::PermissionDecision;
use serde_json::Value;

// formal: core — Classify the actual optional JSON method. | hosted::acp_inbound_policy::inbound_method
pub fn method(frame: &Value) -> InboundMethod {
    inbound_method(frame.get("method").and_then(Value::as_str))
}

// formal: core — A present ID with no method key is the response path. | hosted::acp_inbound_policy::inbound_response
pub fn response_id(frame: &Value) -> Option<&Value> {
    let id = frame.get("id");
    let method = id.is_some() && frame.get("method").is_some();
    if inbound_response(id.is_some(), method) { id } else { None }
}

// formal: core — Check the actual reply shape, inspecting a result only when error is absent. | hosted::acp_inbound_policy::inbound_terminal
pub fn is_prompt_outcome(frame: &Value) -> bool {
    let error = frame.get("error").is_some();
    let stopped = (!error).then(|| {
        frame.get("result").and_then(Value::as_object)
            .is_some_and(|result| result.contains_key("stopReason"))
    });
    inbound_terminal(error, stopped)
}

#[derive(Debug, PartialEq, Eq)]
pub enum LocatorRefusal {
    Request,
    Encoding,
    Scope,
}

pub struct RestoredPermission {
    pub call: Value,
    pub options: Vec<PermissionOption>,
}

// formal: blocked — Restore an identity-checked retained permission. | Wire permission identity and Serde JSON | Compare the observed ID before decoding; validate exact version/session before reading the original call. | acp_inbound_policy::retained_locator_keeps_exact_original_refusals
pub fn restore_locator(id: &str, locator: &PermissionLocator, session: &str) -> Result<RestoredPermission, LocatorRefusal> {
    if !locator_identity(&permission_id(locator), id) {
        return Err(LocatorRefusal::Request);
    }
    let stored: HostedPermissionLocator = serde_json::from_str(locator.as_str())
        .map_err(|_| LocatorRefusal::Encoding)?;
    let scope = locator_scope(stored.version, PERMISSION_LOCATOR_VERSION, &stored.session, session);
    let call = scope.then(|| valid_call(&stored.call));
    if !locator_allowed(scope, call) {
        return Err(LocatorRefusal::Scope);
    }
    Ok(RestoredPermission {
        call: stored.call,
        options: stored.options.into_iter().map(|option| {
            PermissionOption::new(
                agent_client_protocol_schema::v1::PermissionOptionId::new(option.id),
                String::new(),
                option.kind.into(),
            )
        }).collect(),
    })
}

// formal: open — Qualify first preferred matching choice over the full original option slice.
pub fn outcome_for(
    decision: PermissionDecision,
    options: &[PermissionOption],
) -> Value {
    let wanted: &[PermissionOptionKind] = match decision {
        PermissionDecision::Allow => &[
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
        ],
        PermissionDecision::Deny => &[
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ],
        PermissionDecision::Abort => &[],
    };
    for kind in wanted {
        if let Some(option) = options.iter().find(|option| &option.kind == kind) {
            return serde_json::json!({
                "outcome": "selected",
                "optionId": option.option_id.0.to_string(),
            });
        }
    }
    serde_json::json!({ "outcome": "cancelled" })
}
