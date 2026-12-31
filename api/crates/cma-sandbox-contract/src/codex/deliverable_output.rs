use agent_client_protocol_schema::v1::ToolCallStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_output_spec.rs");
use serde_json::Value;
use std::borrow::Cow;

const PROJECTION_UNAVAILABLE: &str = "Deliverable result unavailable (result_projection_unavailable). Retryable: unknown. Check the operation history and runtime readiness before verifying the same resource again.";
const TRANSPORT_ERROR: &str = "MCP call failed before a typed deliverable reply (mcp_transport_error). Retryable: unknown. Check the runtime and MCP connection before retrying the same resource.";

// formal: core — Select the exact failed Access deliverable route. | ACP and JSON boundary | Read the status variant and original JSON strings, then let the rule compare both route names. | codex::deliverable_output::deliverable_route
pub fn is_failed_deliverable(status: Option<&ToolCallStatus>, input: Option<&Value>) -> bool {
    deliverable_route(
        matches!(status, Some(ToolCallStatus::Failed)),
        input
            .and_then(|input| input.get("server"))
            .and_then(Value::as_str),
        input
            .and_then(|input| input.get("tool"))
            .and_then(Value::as_str),
    )
}

// formal: core — Render only the selected local deliverable diagnostic. | JSON and formatting boundary | Read the transport error presence and the typed business fields, then render the proved plan without formatting remote diagnostic text. | codex::deliverable_output::deliverable_disposition
pub fn failure_summary(
    status: Option<&ToolCallStatus>,
    input: Option<&Value>,
    output: Option<&Value>,
) -> Option<Cow<'static, str>> {
    let transport_error = output
        .and_then(|output| output.get("error"))
        .is_some_and(|error| !error.is_null());
    let error = output.and_then(|output| output.pointer("/result/structuredContent/error"));
    let code = error
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str);
    let retryable = error
        .and_then(|error| error.get("retryable"))
        .and_then(Value::as_bool);
    Some(
        match deliverable_disposition(
            matches!(status, Some(ToolCallStatus::Failed)),
            input
                .and_then(|input| input.get("server"))
                .and_then(Value::as_str),
            input
                .and_then(|input| input.get("tool"))
                .and_then(Value::as_str),
            transport_error,
            code,
            retryable,
        )? {
            DeliverableDisposition::Transport => Cow::Borrowed(TRANSPORT_ERROR),
            DeliverableDisposition::Unavailable => Cow::Borrowed(PROJECTION_UNAVAILABLE),
            DeliverableDisposition::Business {
                code,
                retryable,
                guidance,
            } => Cow::Owned(format!(
            "This deliverable could not be verified ({code}). Retryable: {retryable}. {guidance}"
        )),
        },
    )
}

// Rule — Match only failed Access deliverable descriptions with both original route names.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures deliverable_route_rule(failed, server, tool, selected),
))]
pub fn deliverable_route(failed: bool, server: Option<&str>, tool: Option<&str>) -> bool {
    failed
        && matches!(server, Some(server) if server == "cma_access")
        && matches!(tool, Some(tool) if tool == "describe_deliverable")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum DeliverableDisposition<'a> {
    Transport,
    Unavailable,
    Business {
        code: &'a str,
        retryable: bool,
        guidance: &'static str,
    },
}

// Rule — Transport refusal wins, otherwise retain only allowlisted business evidence and local guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(disposition =>
    ensures deliverable_disposition_rule(failed, server, tool, transport_error, code, retryable, disposition),
))]
pub fn deliverable_disposition<'a>(
    failed: bool,
    server: Option<&str>,
    tool: Option<&str>,
    transport_error: bool,
    code: Option<&'a str>,
    retryable: Option<bool>,
) -> Option<DeliverableDisposition<'a>> {
    if !deliverable_route(failed, server, tool) {
        return None;
    }
    if transport_error {
        return Some(DeliverableDisposition::Transport);
    }
    if let (Some(code), Some(retryable)) = (code, retryable) {
        if let Some(guidance) = deliverable_guidance(code, retryable) {
            return Some(DeliverableDisposition::Business {
                code,
                retryable,
                guidance,
            });
        }
    }
    Some(DeliverableDisposition::Unavailable)
}

// Rule — Retain only an allowlisted code and its original retryability, with fixed local guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(guide =>
    ensures deliverable_guidance_rule(code, retryable, guide),
))]
pub fn deliverable_guidance(code: &str, retryable: bool) -> Option<&'static str> {
    if retryable {
        if code == "runtime_not_ready" {
            Some("Wait until this Agent's runtime is ready before retrying.")
        } else if code == "runtime_unavailable"
            || code == "runtime_busy"
            || code == "verification_unavailable"
        {
            Some("Wait before retrying the same resource with current authority.")
        } else {
            None
        }
    } else if code == "invalid_resource" {
        Some("Check the resource kind and exact path or artifact ID.")
    } else if code == "not_accessible" {
        Some("Check the exact resource and the current Agent authority.")
    } else if code == "too_large" {
        Some("Produce a smaller file and verify its exact path.")
    } else if code == "resource_changed" {
        Some("Wait until the resource is stable, then verify it again.")
    } else if code == "runtime_unsupported" {
        Some("Use a runtime that supports the required file operation.")
    } else if code == "verification_unavailable" {
        Some("Check service availability and configuration before trying again.")
    } else if code == "verification_failed" {
        Some("Use the error code when contacting support.")
    } else {
        None
    }
}
