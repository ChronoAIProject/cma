
#[doc(hidden)]
#[macro_export]
macro_rules! hosted_memory_process_binding {
    () => {
use super::state::{require_credential, runtime_home, safe_identity};
use super::{MemoryAgent, MemoryRuntime};
use crate::wire::v4::{
    AgentProcessPlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, PreparedAgentResources,
    PurgeAgentSlotPayload, PurgeAgentSlotReceipt, ReopenAgent, Reopened,
};
use crate::{AdapterError, AgentSlot, ConversationId};
use uuid::Uuid;

pub(super) fn open(
    runtime: &mut MemoryRuntime,
    request: &OpenAgentCompletePayload,
    fence: u64,
) -> crate::Result<OpenAgentCompleteReceipt> {
    if !cma_sandbox_adapter::memory_preparation::prepared_agent_without_credential(
        runtime.installation_ready,
        runtime.prepared_install.is_some(),
    ) {
        require_credential(runtime)?;
    }
    let resources =
        super::mutations::plan_resources(runtime, &request.resources, &request.rt_op_id)?;
    let conversation_name = format!(
        "conversation\0{}\0{}\0{}",
        runtime.boot_id,
        request.rt_op_id,
        resources.agent_id.as_str()
    );
    let conversation_id = ConversationId::new(
        Uuid::new_v5(&Uuid::NAMESPACE_OID, conversation_name.as_bytes()).to_string(),
    );
    super::mutations::publish_resources(runtime, &request.rt_op_id, &request.resources, &resources);
    publish_process(
        runtime,
        &request.rt_op_id,
        &resources,
        &conversation_id,
        &request.launch,
        fence,
    );
    Ok(OpenAgentCompleteReceipt {
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id,
    })
}

pub(super) fn adopt_prepared(
    runtime: &mut MemoryRuntime,
    request: &PrepareAgentResourcesPayload,
    fence: u64,
) -> crate::Result<PrepareAgentResourcesReceipt> {
    super::bootstrap::validate_replacement(runtime, &request.credential)?;
    validate_launch(runtime, &request.launch)?;
    validate_conversation(&request.conversation_id)?;
    let target = &request.resources.worktree;
    let mismatch = || {
        AdapterError::OperationIdentityConflict(
            "prepared agent resources or conversation differ from the retained identity".into(),
        )
    };
    let stored = runtime
        .worktrees
        .get(&(target.workspace.clone(), target.name.clone()))
        .ok_or_else(mismatch)?;
    let worktree_operation =
        super::super::agent_resources::worktree_branch_operation(&target.name, &stored.branch)
            .ok_or_else(mismatch)?;
    let resources =
        super::mutations::expected_resources(runtime, &request.resources, worktree_operation)?;
    let home = runtime
        .homes
        .get(&resources.agent_id)
        .ok_or_else(mismatch)?;
    if !runtime.installation_ready
        || stored != &resources
        || runtime.restored_conversations.get(&resources.agent_id) != Some(&request.conversation_id)
    {
        return Err(mismatch());
    }
    let requested_home = super::mutations::agent_home_plan(&request.rt_op_id, &request.resources);
    let home_matches = home.payload_sha256() == requested_home.request_sha256;
    let output_stream_id = if let Some(agent) =
        runtime.agents.get_mut(&resources.agent_id).filter(|agent| {
            agent.running
                && agent.boot_id == runtime.boot_id
                && agent.launch == request.launch
                && home_matches
        }) {
        agent.rt_op_id.clone_from(&request.rt_op_id);
        agent.accepted_fence = fence;
        agent.output_stream_id
    } else {
        publish_process(
            runtime,
            &request.rt_op_id,
            &resources,
            &request.conversation_id,
            &request.launch,
            fence,
        )
    };
    runtime
        .homes
        .insert(resources.agent_id.clone(), requested_home);
    super::bootstrap::publish_credential(runtime, &request.credential);
    Ok(PrepareAgentResourcesReceipt {
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id: request.conversation_id.clone(),
        output_stream_id,
    })
}

pub(super) fn reopen(
    runtime: &mut MemoryRuntime,
    rt_op_id: &str,
    agent: &ReopenAgent,
    fence: u64,
) -> crate::Result<Reopened> {
    super::state::require_credential(runtime)?;
    validate_launch(runtime, &agent.launch)?;
    validate_conversation(&agent.conversation_id)?;
    let resource = runtime.worktrees.values().find(|resource| {
        resource.agent_id == agent.agent_id
            && resource.worktree_path == agent.cwd
            && resource.home == agent.home
    });
    let Some(resource) = resource.cloned() else {
        return Err(AdapterError::Rejected(
            "retained agent paths do not match".into(),
        ));
    };
    if !runtime.homes.contains_key(&agent.agent_id)
        || runtime.restored_conversations.get(&agent.agent_id) != Some(&agent.conversation_id)
    {
        return Err(AdapterError::Rejected(
            "retained agent conversation does not match".into(),
        ));
    }
    if runtime
        .agents
        .get(&agent.agent_id)
        .is_some_and(|agent| agent.running)
    {
        return Err(AdapterError::OperationIdentityConflict(
            "agent slot is already live".into(),
        ));
    }
    publish_process(
        runtime,
        rt_op_id,
        &resource,
        &agent.conversation_id,
        &agent.launch,
        fence,
    );
    Ok(Reopened {
        agent_id: agent.agent_id.clone(),
        conversation_id: agent.conversation_id.clone(),
    })
}

fn publish_process(
    runtime: &mut MemoryRuntime,
    rt_op_id: &str,
    resources: &PreparedAgentResources,
    conversation: &ConversationId,
    launch: &AgentProcessPlan,
    fence: u64,
) -> Uuid {
    let stream_name = format!(
        "{}\0{}\0{}",
        runtime.boot_id,
        rt_op_id,
        resources.agent_id.as_str()
    );
    let output_stream_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, stream_name.as_bytes());
    runtime
        .restored_conversations
        .insert(resources.agent_id.clone(), conversation.clone());
    runtime.agents.insert(
        resources.agent_id.clone(),
        MemoryAgent {
            conversation_id: conversation.clone(),
            rt_op_id: rt_op_id.to_owned(),
            boot_id: runtime.boot_id.clone(),
            accepted_fence: fence,
            prepared_probe_fence: 0,
            launch: launch.clone(),
            output_stream_id,
            running: true,
            connection_fence: 0,
            observed_attachment: None,
            updates: tokio::sync::mpsc::channel(1).0,
        },
    );
    output_stream_id
}

pub(super) fn purge_request(
    runtime: &mut MemoryRuntime,
    request: &PurgeAgentSlotPayload,
    workspace_id: &str,
) -> crate::Result<PurgeAgentSlotReceipt> {
    use cma_sandbox_adapter::memory_authority_policy::{memory_purge_admission, MemoryPurgeAdmission, MemoryPurgeBinding};
    use MemoryPurgeAdmission::*;
    use MemoryPurgeBinding::*;
    let target = request.worktree.as_ref().map(|worktree| (worktree.workspace.as_str(), worktree.name.as_str()));
    let slot = request.slot.as_str();
    let mut binding = NotObserved;
    let mut target_exists = None;
    loop {
        match memory_purge_admission(slot, target, binding, target_exists) {
            InvalidSlot => return Err(AdapterError::Rejected("invalid agent slot".into())),
            InvalidWorktree => return Err(AdapterError::Rejected("invalid agent worktree target".into())),
            ReadBinding => {
                binding = match runtime.worktree_bindings.get(&request.slot) {
                    Some(recorded) => Found(recorded.worktree.workspace.as_str(), recorded.worktree.name.as_str()),
                    None => Missing,
                };
            }
            ReadTarget => {
                let worktree = request.worktree.as_ref().expect("checked target for worktree observation");
                target_exists = Some(runtime.worktrees.contains_key(&(worktree.workspace.clone(), worktree.name.clone())));
            }
            Conflict => return Err(AdapterError::OperationIdentityConflict(
                "purge target differs from the recorded agent worktree".into(),
            )),
            Purge => break,
        }
    }
    purge(runtime, &request.slot, workspace_id);
    Ok(PurgeAgentSlotReceipt {
        rt_op_id: request.rt_op_id.clone(),
        slot: request.slot.clone(),
    })
}

pub(super) fn purge(runtime: &mut MemoryRuntime, slot: &AgentSlot, workspace_id: &str) {
    runtime.agents.remove(slot);
    runtime
        .worktrees
        .retain(|_, resource| &resource.agent_id != slot);
    runtime.homes.remove(slot);
    runtime.worktree_bindings.remove(slot);
    runtime.restored_conversations.remove(slot);
    runtime
        .purged_slots
        .insert(slot.clone(), workspace_id.to_owned());
}

pub(super) fn validate_launch(
    runtime: &MemoryRuntime,
    launch: &AgentProcessPlan,
) -> crate::Result<()> {
    if launch.program.is_empty()
        || launch.program.contains('\0')
        || launch.args.iter().any(|arg| arg.contains('\0'))
    {
        return Err(AdapterError::Rejected("invalid agent process plan".into()));
    }
    let env = &runtime.request.env;
    let github_proxy = env
        .get("CHRONO_PLATFORM_BASE_URL")
        .is_some_and(|url| !url.trim().is_empty());
    let mut github_config = None;
    for (name, value) in &launch.env {
        if name.is_empty()
            || value.contains('\0')
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err(AdapterError::Rejected("invalid agent environment".into()));
        }
        let configured = env.get(name).map(String::as_str);
        let expected = match name.as_str() {
            "HOME" => Some(runtime_home(runtime)),
            "PATH" => configured.or(Some("/home/cma/.local/bin:/usr/local/bin:/usr/bin:/bin")),
            "GH_HOST" if github_proxy => Some("github.com"),
            "GH_TOKEN" if github_proxy => Some("local-proxy-no-credential-needed"),
            "GH_PROMPT_DISABLED" if github_proxy => Some("1"),
            "GH_CONFIG_DIR" if github_proxy => Some(
                github_config
                    .get_or_insert_with(|| {
                        env.get("CHRONO_RUNTIME_STATE_ROOT").map_or_else(
                            || format!("/var/lib/cma-runtime/{}/gh", env["CHRONO_SANDBOX_ID"]),
                            |state| format!("{state}/gh"),
                        )
                    })
                    .as_str(),
            ),
            _ => configured,
        };
        let reserved = matches!(name.as_str(), "HOME" | "PATH")
            || name.starts_with("CHRONO_")
            || name.starts_with("NYXID_")
            || github_proxy
                && matches!(
                    name.as_str(),
                    "GH_CONFIG_DIR"
                        | "GH_HOST"
                        | "GH_TOKEN"
                        | "GH_PROMPT_DISABLED"
                        | "CMA_GITHUB_ACCESS_PATH"
                );
        if reserved && expected != Some(value.as_str()) {
            return Err(AdapterError::Rejected(
                "agent environment conflicts with a reserved variable".into(),
            ));
        }
    }
    Ok(())
}

// formal: core — Apply the original 512-byte identifier policy to the actual conversation. | cma_runtime_wire::provider_finality::identifier
pub(super) fn validate_conversation(conversation: &ConversationId) -> crate::Result<()> {
    let id: &str = conversation.0.as_ref();
    if !cma_runtime_wire::provider_finality::identifier(id) {
        return Err(AdapterError::Rejected(
            "invalid agent conversation identity".into(),
        ));
    }
    Ok(())
}

pub(super) fn expected_home(runtime: &MemoryRuntime, slot: &AgentSlot) -> String {
    format!(
        "{}/.cma/agents/{}/home",
        runtime_home(runtime),
        slot.as_str()
    )
}

pub(super) fn stop(runtime: &mut MemoryRuntime, slot: &AgentSlot) -> crate::Result<()> {
    if !safe_identity(slot.as_str()) {
        return Err(AdapterError::Rejected("invalid agent slot".into()));
    }
    if let Some(agent) = runtime.agents.get_mut(slot) {
        agent.running = false;
    }
    Ok(())
}

#[cfg(test)]
#[path = "memory_process_attachment_tests.rs"]
mod attachment_tests;
    };
}
