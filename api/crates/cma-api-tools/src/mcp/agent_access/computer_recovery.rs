use super::*;
use layer2_core::sandbox::{
    agent_access_tool::AgentAccessRequester,
    agent_environment::computer_recovery::{ComputerRecoveryBrowserProbe, ComputerRecoveryOwnerAuthority},
    agent_filesystem::AgentFileService,
};

pub(super) const NAME: &str = crate::request_rules::RECOVERY_TOOL;

pub struct ComputerRecoveryTools {
    pub service: Arc<AgentFileService>,
    pub browser: Arc<dyn ComputerRecoveryBrowserProbe>,
    pub owner_authority: Arc<dyn ComputerRecoveryOwnerAuthority>,
}

pub(super) fn tool() -> Value {
    json!({
        "name":NAME,
        "title":"Check Computer recovery",
        "description":"Read the current Agent's Screen, control, and owner recovery options before reporting a Browser capability gap. Browser viewing does not indicate Agent Browser tool availability. The plan conveys no control or sending authority.",
        "inputSchema":{"type":"object","properties":{},"additionalProperties":false},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},
    })
}

pub(super) async fn invoke(
    state: &AccessState,
    capability: &str,
    requester: &AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let Some(recovery) = state.computer_recovery.as_ref() else {
        return rpc_error(id, -32602, "Unknown tool");
    };
    if !arguments.as_object().is_some_and(serde_json::Map::is_empty) {
        return rpc_error(id, -32602, "Invalid tool arguments");
    }
    match recovery
        .service
        .describe_computer_for_agent(
            state.auth.as_ref(),
            capability,
            requester,
            recovery.owner_authority.as_ref(),
            recovery.browser.as_ref(),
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

fn plan_text(
    plan: &layer2_core::sandbox::agent_environment::computer_recovery::ComputerRecoveryPlan,
) -> String {
    let mut text = String::from(
        "This plan is scoped to the Agent owner. Browser Screen and Agent Browser tools are independent. The owner's current tab and permissions should agree with the action before use.\n",
    );
    for action in &plan.actions {
        if matches!(
            action.kind,
            layer2_core::sandbox::agent_environment::computer_recovery::Action::Recheck
        ) {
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
