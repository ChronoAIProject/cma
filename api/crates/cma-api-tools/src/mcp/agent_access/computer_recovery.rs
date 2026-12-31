use super::*;
use crate::request_rules::{recovery_call, show_recovery_action, RecoveryActionKind, RecoveryCall};
use layer2_core::sandbox::{
    agent_access_tool::AgentAccessRequester,
    agent_environment::computer_recovery::ComputerRecoveryOwnerAuthority,
    agent_filesystem::AgentFileService,
};

pub(super) const NAME: &str = crate::request_rules::RECOVERY_TOOL;

pub struct ComputerRecoveryTools {
    pub service: Arc<AgentFileService>,
    pub owner_authority: Arc<dyn ComputerRecoveryOwnerAuthority>,
}

// formal: no decision — Return the fixed computer recovery tool schema and annotations.
pub(super) fn tool() -> Value {
    json!({
        "name":NAME,
        "title":"Check Computer recovery",
        "description":"Read the current Agent's Screen, control, and owner recovery options before reporting a Browser capability gap. Browser viewing does not indicate Agent Browser tool availability. The plan conveys no control or sending authority.",
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
    })
}

// formal: core — The recovery plan selects an installed service and empty arguments before the asynchronous capability read. | request_rules::recovery_call
pub(super) async fn invoke(
    state: &AccessState,
    capability: &str,
    requester: &AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let recovery = match recovery_call(
        state.computer_recovery.as_ref(),
        arguments.as_object().map(serde_json::Map::len),
    ) {
        RecoveryCall::Unknown => return rpc_error(id, -32602, "Unknown tool"),
        RecoveryCall::InvalidArguments => return rpc_error(id, -32602, "Invalid tool arguments"),
        RecoveryCall::Check(service) => service,
    };
    match recovery
        .service
        .describe_computer_for_agent(
            state.auth.as_ref(),
            capability,
            requester,
            recovery.owner_authority.as_ref(),
        )
        .await
    {
        Ok(plan) => result(
            id,
            json!({
                "content":[{"type":"text","text":plan_text(&plan)}],
                "structuredContent":plan,
                "isError":false,
            }),
        ),
        Err(_) => result(
            id,
            json!({
                "content":[{"type":"text","text":"Current Computer recovery could not be confirmed. Report the unknown state and avoid suggesting unverified actions."}],
                "isError":true,
            }),
        ),
    }
}

// formal: core — Render the existing ordered service actions, excluding only the recheck instruction. | request_rules::show_recovery_action
fn plan_text(
    plan: &layer2_core::sandbox::agent_environment::computer_recovery::ComputerRecoveryPlan,
) -> String {
    let mut text = String::from(
        "This plan is scoped to the Agent owner. Browser Screen and Agent Browser tools are independent. The owner's current tab and permissions should agree with the action before use.\n",
    );
    for action in &plan.actions {
        use layer2_core::sandbox::agent_environment::computer_recovery::Action;
        let kind = match action.kind {
            Action::OpenScreen => RecoveryActionKind::OpenScreen,
            Action::EnableBrowser => RecoveryActionKind::EnableBrowser,
            Action::TakeControl => RecoveryActionKind::TakeControl,
            Action::Recheck => RecoveryActionKind::Recheck,
            Action::ManualReview => RecoveryActionKind::ManualReview,
        };
        if !show_recovery_action(kind) {
            continue;
        }
        text.push_str(&format!(
            "{} — {}. {}. Verify: {}.\n",
            action.entry.join(" → "),
            action.required_authority,
            action.effects,
            action.completion_check
        ));
    }
    text
}
