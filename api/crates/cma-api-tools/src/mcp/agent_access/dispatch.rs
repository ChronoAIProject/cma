use super::*;
use crate::request_rules::{
    admit_authenticated, checked_proposal, setup_rpc, tool_discovery_sections, tool_request_id,
    tool_target, AdmissionRefusal, SetupRpc, ToolSection, ToolTarget, CATALOG_TOOL, PROPOSAL_TOOL,
};
use layer2_core::sandbox::agent_access_tool::AgentAccessProposal;

const TOOL: &str = PROPOSAL_TOOL;

// formal: blocked — Execute the checked MCP decisions through async Layer 2 ports and serde_json decoding. | rpc_refusals_preserve_null_and_echoed_ids_inside_http_success
pub(super) async fn invoke(state: &AccessState, capability: &str, rpc: Rpc) -> Response {
    let authentication = if crate::request_rules::uses_tool_authentication(&rpc.method) {
        state.auth.authenticate(capability).await.map(Some)
    } else {
        state
            .auth
            .authenticate_setup(capability)
            .await
            .map(|()| None)
    };
    let requester = match admit_authenticated(authentication, || state.rate.charge(capability)) {
        Ok(requester) => requester,
        Err(AdmissionRefusal::Authentication(error)) => return auth_error(state.problems, error),
        Err(AdmissionRefusal::RateLimit) => return busy(),
    };
    if let Some(requester) = requester {
        let Ok(id) = tool_request_id(rpc.id) else {
            return rpc_error(Value::Null, -32600, "Tool calls require a request ID");
        };
        let call: Call = match serde_json::from_value(rpc.params) {
            Ok(value) => value,
            Err(_) => return rpc_error(id, -32602, "Invalid tool arguments"),
        };
        let catalog_enabled =
            call.name == CATALOG_TOOL && state.admission.supports_catalog_lookup();
        match tool_target(&call.name, catalog_enabled) {
            // Setup RPCs share this future, so avoid embedding tool execution state.
            ToolTarget::Document => {
                return Box::pin(super::documents::invoke(
                    state,
                    capability,
                    id,
                    &call.name,
                    call.arguments,
                ))
                .await
            }
            ToolTarget::Deliverable => {
                return Box::pin(super::deliverables::invoke(
                    state,
                    capability,
                    id,
                    call.arguments,
                ))
                .await
            }
            ToolTarget::Recovery => {
                return Box::pin(super::computer_recovery::invoke(
                    state,
                    capability,
                    &requester,
                    id,
                    call.arguments,
                ))
                .await
            }
            ToolTarget::Catalog => {
                return Box::pin(super::catalog::invoke(state, requester, id, call.arguments)).await
            }
            ToolTarget::Unknown if call.name == super::guild::NAME => {
                return Box::pin(super::guild::invoke(state, requester, id, call.arguments)).await
            }
            ToolTarget::Unknown => return rpc_error(id, -32602, "Unknown tool"),
            ToolTarget::Proposal => {}
        }
        let decoded = serde_json::from_value::<AgentAccessProposal>(call.arguments);
        let Some(proposal) = checked_proposal(decoded, |proposal| proposal.validate().is_ok())
        else {
            return rpc_error(id, -32602, "Invalid tool arguments");
        };
        return match state.admission.request(requester, proposal).await {
            Ok(request) => result(id, super::reply::admitted(request)),
            Err(error) => {
                let message = match error {
                    AgentAccessError::AccountDeletionInProgress => return auth_error(state.problems, error),
                    AgentAccessError::Conflict => {
                        "This request key or retry predecessor is already bound to another attempt. Reuse the exact original proposal to observe it. After a failed result, use its next_request with a new request_key and retry_of; never change an existing key's services or reason."
                    }
                    AgentAccessError::Invalid => "The access request is invalid",
                    AgentAccessError::NotFound | AgentAccessError::Forbidden => {
                        "This Agent can no longer request access"
                    }
                    AgentAccessError::OwnerAuthorityRequired | AgentAccessError::ServiceConnectionRequired | AgentAccessError::StaleGithubApproval => {
                        "The owner must authorize the requested service and backing resources"
                    }
                    AgentAccessError::CatalogChanged => "The service listing changed. Verify the listing before requesting access.",
                    AgentAccessError::CatalogSlugCollision => {
                        return result(id, super::catalog::reply(json!({
                            "status":"unavailable","retryable":false,"reason":error.to_string()
                        })));
                    }
                    AgentAccessError::CatalogUnlisted => {
                        return result(id, super::catalog::reply(json!({"status":"unlisted"})));
                    }
                    AgentAccessError::CatalogUnavailable => {
                        return result(id, super::catalog::reply(json!({"status":"unavailable","retryable":true})));
                    }
                    AgentAccessError::Unavailable => {
                        "Access request could not be confirmed; retry with the same request_key"
                    }
                };
                result(
                    id,
                    json!({"content":[{"type":"text","text":message}],"isError":true}),
                )
            }
        };
    }
    match setup_rpc(
        &rpc.method,
        rpc.id,
        rpc.params.is_null() || rpc.params.is_object(),
        rpc.params.get("cursor").is_some(),
    ) {
        SetupRpc::Accepted => StatusCode::ACCEPTED.into_response(),
        SetupRpc::InvalidNotification(id) => {
            rpc_error(id.unwrap_or(Value::Null), -32600, "Invalid notification")
        }
        SetupRpc::Initialize(id) => {
            let valid = crate::request_rules::valid_initialize_params(
                rpc.params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .map(str::len),
                rpc.params.get("capabilities").is_some_and(Value::is_object),
                rpc.params
                    .get("clientInfo")
                    .and_then(|value| value.get("name"))
                    .and_then(Value::as_str)
                    .map(str::len),
            );
            if !valid {
                return rpc_error(id, -32602, "Invalid initialize parameters");
            }
            result(id, state.initialize_result.clone())
        }
        SetupRpc::Ping(id) => result(id, json!({})),
        SetupRpc::List(id) => result(id, state.tools_list.clone()),
        SetupRpc::InvalidListCursor(id) => {
            rpc_error(id, -32602, "This tool list has no continuation cursor")
        }
        SetupRpc::UnknownMethod(id) => rpc_error(id, -32601, "Method not found"),
    }
}

pub(super) fn initialize_result(has_documents: bool) -> Value {
    json!({
        "protocolVersion": VERSION,
        "serverInfo": {"name": "cma-agent-access", "version": "1"},
        "capabilities": {"tools": {"listChanged": false}},
        "instructions": format!(
            "Use agent_key_scope_revision when a required NyxID service lacks permission. Reuse request_key only to recover or observe the same attempt. When status is failed and the owner asks to retry, submit the returned next_request as a new attempt; keep that new key on transport retries. Failed attempts retain their history and do not grant consent to a new attempt. Wait for owner approval and CMA confirmation before retrying the service. {}",
            if has_documents { super::documents::INSTRUCTIONS } else { "" }
        ),
    })
}

pub(super) fn tools_list(
    has_documents: bool,
    has_deliverables: bool,
    has_computer_recovery: bool,
    has_catalog: bool,
    has_questions: bool,
) -> Value {
    let mut tools = list();
    let entries = tools["tools"].as_array_mut().expect("static tool list");
    let sections = tool_discovery_sections(
        has_documents,
        has_deliverables,
        has_computer_recovery,
        has_catalog,
    );
    for section in sections.into_iter().flatten() {
        match section {
            ToolSection::Documents => entries.extend(super::documents::list()),
            ToolSection::Deliverable => entries.push(super::deliverables::tool()),
            ToolSection::Recovery => entries.push(super::computer_recovery::tool()),
            ToolSection::Catalog => entries.push(super::catalog::tool()),
        }
    }
    if has_questions {
        entries.push(super::guild::tool());
    }
    tools
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    name: String,
    arguments: Value,
    #[serde(default, rename = "_meta")]
    _meta: Option<Value>,
}

fn list() -> Value {
    json!({"tools":[{
        "name":TOOL,
        "title":"Request owner approval for service access",
        "description":"Ask the Agent owner to connect and authorize required NyxID services. This does not grant access. Keep the same request_key when retrying the same request. CMA notifies the original Agent after the authorized key update is confirmed.",
        "inputSchema":{
            "type":"object","additionalProperties":false,
            "required":["request_key","services","reason"],
            "properties":{
                "request_key":{"type":"string","minLength":1,"maxLength":128,"pattern":"^[A-Za-z0-9_.:-]+$","description":"Stable idempotency key for this exact attempt. Reuse for transport retries or observation. A failed result is permanent for this key; an owner-requested new attempt uses next_request's fresh key and retry_of."},
                "retry_of":{"type":"string","pattern":"^aar_[a-f0-9]{64}$","description":"Failed request ID being retried. Use the fresh request_key from next_request. The failed record remains unchanged and the new attempt requires fresh owner approval. Active, denied or succeeded requests cannot be retried this way."},
                "services":{"type":"array","minItems":1,"maxItems":32,"uniqueItems":true,"description":"Canonical NyxID service slugs, not display names. Request only the missing service slugs. The owner's approval must retain all required and currently granted services. This runtime's genuine gh CLI routes GitHub API requests through api-github (GitHub OAuth); request api-github for that access, not the unregistered slug github. Other services remain independent capabilities: granting api-github-pat does not configure this gh route. This API connection does not authenticate native git clone/fetch/push.","items":{"type":"string","minLength":1,"maxLength":128,"pattern":"^[A-Za-z0-9_-]+$"}},
                "reason":{"type":"string","minLength":1,"maxLength":2048,"description":"Explain to the owner why the Agent needs these services."},
            },
        },
        "annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
    }]})
}
