use serde_json::{json, Value};

use crate::jsonrpc::{RpcError, RpcPeer};

pub use cma_codex_acp::ModePreset;

pub fn modes_state(current: ModePreset) -> Value {
    json!({
        "currentModeId": current.id(),
        "availableModes": [
            {
                "id": "read-only",
                "name": "Read Only",
                "description": "Read-only sandbox with approval required for actions"
            },
            {
                "id": "auto",
                "name": "Auto",
                "description": "Workspace write sandbox with approval on request"
            },
            {
                "id": "full-access",
                "name": "Full Access",
                "description": "Full access sandbox with approval on failure"
            },
            {
                "id": "agent-full-access",
                "name": "Agent Full Access",
                "description": "Autonomous execution without approval prompts"
            }
        ]
    })
}

pub fn default_mode_from_thread(thread_response: &Value) -> ModePreset {
    let approval = thread_response
        .get("approvalPolicy")
        .and_then(Value::as_str)
        .unwrap_or("");
    let sandbox = thread_response
        .pointer("/sandbox/type")
        .and_then(Value::as_str)
        .or_else(|| thread_response.get("sandbox").and_then(Value::as_str))
        .unwrap_or("");
    match (approval, sandbox) {
        ("never", "dangerFullAccess" | "danger-full-access") => ModePreset::AgentFullAccess,
        (_, "readOnly" | "read-only") => ModePreset::ReadOnly,
        ("on-failure", "dangerFullAccess" | "danger-full-access") => ModePreset::FullAccess,
        _ => ModePreset::Auto,
    }
}

pub fn emit_current_mode_update(client: &RpcPeer, session_id: &str, mode: ModePreset) {
    let _ = client.send_notification(
        "session/update",
        json!({
            "sessionId": session_id,
            "update": {
                "sessionUpdate": "current_mode_update",
                "currentModeId": mode.id()
            }
        }),
    );
}

pub async fn handle_approval_request(
    client: &RpcPeer,
    method: &str,
    params: &Value,
) -> Result<Value, RpcError> {
    let session_id = params
        .get("threadId")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::invalid_params("Approval request missing threadId"))?;
    let item_id = params
        .get("itemId")
        .and_then(Value::as_str)
        .unwrap_or("approval");

    let (kind, title, raw_input) = match method {
        "item/commandExecution/requestApproval" => {
            let command = params
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("Run command");
            (
                "execute",
                command.to_owned(),
                json!({
                    "command": params.get("command").cloned().unwrap_or(Value::Null),
                    "cwd": params.get("cwd").cloned().unwrap_or(Value::Null),
                    "reason": params.get("reason").cloned().unwrap_or(Value::Null),
                }),
            )
        }
        "item/fileChange/requestApproval" => {
            let reason = params
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("Apply file changes");
            (
                "edit",
                reason.to_owned(),
                json!({
                    "reason": params.get("reason").cloned().unwrap_or(Value::Null),
                    "grantRoot": params.get("grantRoot").cloned().unwrap_or(Value::Null),
                }),
            )
        }
        _ => ("other", "Approval requested".to_owned(), params.clone()),
    };

    let options = json!([
        { "optionId": "approved", "name": "Allow once", "kind": "allow_once" },
        { "optionId": "approved_for_session", "name": "Allow for session", "kind": "allow_always" },
        { "optionId": "abort", "name": "Deny", "kind": "reject_once" }
    ]);

    let req = json!({
        "sessionId": session_id,
        "toolCall": {
            "toolCallId": item_id,
            "title": title,
            "kind": kind,
            "status": "pending",
            "rawInput": raw_input
        },
        "options": options
    });

    let response = match client.send_request("session/request_permission", req).await {
        Ok(res) => res,
        Err(_) => return Ok(json!({ "decision": "cancel" })),
    };

    let decision = translate_permission_outcome(&response);
    Ok(json!({ "decision": decision }))
}

// formal: blocked — Decode the nested or flat permission response before translating the selection. | permission_selections_keep_exact_native_decisions
pub fn translate_permission_outcome(response: &Value) -> &'static str {
    let outcome = response.get("outcome").unwrap_or(response);
    cma_codex_acp::translate_permission_selection(
        outcome.get("outcome").and_then(Value::as_str) == Some("selected"),
        outcome.get("optionId").and_then(Value::as_str),
    )
}
