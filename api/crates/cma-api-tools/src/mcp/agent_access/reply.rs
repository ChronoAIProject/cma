use crate::request_rules::{proposal_reply, ProposalStatus};
use layer2_core::sandbox::agent_access::{AgentAccessRequest, AgentAccessStatus};
use serde_json::{json, Value};

// formal: core — JSON rendering uses the exact approval status, guidance and original request ID from proposal_reply. | request_rules::proposal_reply
pub(super) fn admitted(request: AgentAccessRequest) -> Value {
    let status = match request.status {
        AgentAccessStatus::Pending => ProposalStatus::Pending,
        AgentAccessStatus::Connecting => ProposalStatus::Connecting,
        AgentAccessStatus::Applying => ProposalStatus::Applying,
        AgentAccessStatus::Succeeded => ProposalStatus::Succeeded,
        AgentAccessStatus::Denied => ProposalStatus::Denied,
        AgentAccessStatus::Failed => ProposalStatus::Failed,
    };
    let reply = proposal_reply(status, &request.id);
    let mut value = json!({
        "request_id":request.id,"agent_id":request.agent_id,"status":request.status,
        "services":request.services,"message":reply.guidance,
    });
    if let Some(error) = &request.error {
        value["error"] = error.clone().into();
    }
    if let Some(retry_of) = &request.retry_of {
        value["retry_of"] = retry_of.clone().into();
    }
    if let Some(id) = reply.successor {
        // The deterministic successor key lets uncertain retries converge on
        // one new attempt without reopening or reapproving the failed record.
        value["next_request"] = json!({
            "request_key":format!("retry:{id}"),
            "services":request.services,"reason":request.reason,
        });
        value["next_request_retry_of"] = id.clone().into();
        value["requires_owner_approval"] = true.into();
    }
    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,
        "isError":reply.is_error})
}
