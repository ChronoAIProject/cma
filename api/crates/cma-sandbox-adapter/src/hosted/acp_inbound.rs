//! Observe inbound ACP message headers and preserve the original retained permission.
use super::acp_inbound_policy::{
    inbound_method, inbound_response, inbound_terminal, locator_allowed, locator_identity,
    locator_scope, InboundMethod, legacy_permission_preferences, legacy_permission_answer,
    LegacyPermissionDecision, LegacyPermissionKind, legacy_first_matching,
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

// formal: blocked — Select the first original option of the preferred kind before considering the fallback. | ACP schema option projection and Serde JSON | Apply the checked first-match rule to the original unbounded slice for each checked kind in order; preserve the first match, no copies or extra option allocation. | acp_inbound_policy::legacy_permission_reply_preserves_first_preferred_original_option
pub fn outcome_for(decision: PermissionDecision, options: &[PermissionOption]) -> Value {
    let decision = match decision {
        PermissionDecision::Allow => LegacyPermissionDecision::Allow,
        PermissionDecision::Deny => LegacyPermissionDecision::Deny,
        PermissionDecision::Abort => LegacyPermissionDecision::Abort,
    };
    let first_and_second = legacy_permission_preferences(decision);
    let original_kind = |kind| match kind {
        LegacyPermissionKind::AllowOnce => PermissionOptionKind::AllowOnce,
        LegacyPermissionKind::AllowAlways => PermissionOptionKind::AllowAlways,
        LegacyPermissionKind::RejectOnce => PermissionOptionKind::RejectOnce,
        LegacyPermissionKind::RejectAlways => PermissionOptionKind::RejectAlways,
    };
    let selected = first_and_second.and_then(|(first, second)| {
        let first = legacy_first_matching(options, |option| option.kind == original_kind(first))
            .map(|index| &options[index]);
        let second = if first.is_none() {
            legacy_first_matching(options, |option| option.kind == original_kind(second))
                .map(|index| &options[index])
        } else {
            None
        };
        legacy_permission_answer(first, second)
    });
    match selected {
        Some(option) => serde_json::json!({
            "outcome": "selected",
            "optionId": option.option_id.0.to_string(),
        }),
        None => serde_json::json!({ "outcome": "cancelled" }),
    }
}
