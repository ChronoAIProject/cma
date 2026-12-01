use super::state::{runtime_home, safe_identity};
use super::{MemoryAgent, MemoryRuntime};
use crate::wire::v4::{
    AgentProcessPlan, OpenAgentCompletePayload, OpenAgentCompleteReceipt,
    PrepareAgentResourcesPayload, PrepareAgentResourcesReceipt, PreparedAgentResources,
    PurgeAgentSlotPayload, PurgeAgentSlotReceipt, ReopenAgent, Reopened,
};
use crate::{AdapterError, AgentSlot, ConversationId};

pub(super) fn open(
    runtime: &mut MemoryRuntime,
    request: &OpenAgentCompletePayload,
) -> crate::Result<OpenAgentCompleteReceipt> {
    super::state::require_credential(runtime)?;
    validate_launch(&request.launch)?;
    let resources = super::mutations::plan_resources(runtime, &request.resources)?;
    let conversation_id =
        ConversationId::new(format!("conversation-{}", resources.agent_id.as_str()));
    super::mutations::publish_resources(runtime, &request.rt_op_id, &request.resources, &resources);
    publish_process(runtime, &resources, &conversation_id);
    Ok(OpenAgentCompleteReceipt {
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id,
    })
}

pub(super) fn adopt_prepared(
    runtime: &mut MemoryRuntime,
    request: &PrepareAgentResourcesPayload,
) -> crate::Result<PrepareAgentResourcesReceipt> {
    super::bootstrap::validate_replacement(runtime, &request.credential)?;
    validate_launch(&request.launch)?;
    validate_conversation(&request.conversation_id)?;
    let resources = super::mutations::expected_resources(runtime, &request.resources)?;
    let target = &request.resources.worktree;
    if !runtime.installation_ready
        || runtime
            .worktrees
            .get(&(target.workspace.clone(), target.name.clone()))
            != Some(&resources)
        || !runtime.homes.contains_key(&resources.agent_id)
        || runtime.restored_conversations.get(&resources.agent_id) != Some(&request.conversation_id)
    {
        return Err(AdapterError::OperationIdentityConflict(
            "prepared agent resources or conversation differ from the retained identity".into(),
        ));
    }
    super::mutations::publish_resources(runtime, &request.rt_op_id, &request.resources, &resources);
    if runtime
        .agents
        .get(&resources.agent_id)
        .is_none_or(|agent| !agent.running)
    {
        publish_process(runtime, &resources, &request.conversation_id);
    }
    super::bootstrap::publish_credential(runtime, &request.credential);
    Ok(PrepareAgentResourcesReceipt {
        rt_op_id: request.rt_op_id.clone(),
        resources,
        conversation_id: request.conversation_id.clone(),
    })
}

pub(super) fn reopen(runtime: &mut MemoryRuntime, agent: &ReopenAgent) -> crate::Result<Reopened> {
    super::state::require_credential(runtime)?;
    validate_launch(&agent.launch)?;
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
    publish_process(runtime, &resource, &agent.conversation_id);
    Ok(Reopened {
        agent_id: agent.agent_id.clone(),
        conversation_id: agent.conversation_id.clone(),
    })
}

fn publish_process(
    runtime: &mut MemoryRuntime,
    resources: &PreparedAgentResources,
    conversation: &ConversationId,
) {
    runtime
        .restored_conversations
        .insert(resources.agent_id.clone(), conversation.clone());
    runtime.agents.insert(
        resources.agent_id.clone(),
        MemoryAgent {
            conversation_id: conversation.clone(),
            running: true,
            connection_fence: 0,
            updates: tokio::sync::mpsc::channel(1).0,
        },
    );
}

pub(super) fn purge_request(
    runtime: &mut MemoryRuntime,
    request: &PurgeAgentSlotPayload,
) -> crate::Result<PurgeAgentSlotReceipt> {
    if !safe_identity(request.slot.as_str()) {
        return Err(AdapterError::Rejected("invalid agent slot".into()));
    }
    if let Some(worktree) = &request.worktree {
        if !safe_identity(&worktree.workspace) || !safe_identity(&worktree.name) {
            return Err(AdapterError::Rejected(
                "invalid agent worktree target".into(),
            ));
        }
        if runtime
            .worktrees
            .get(&(worktree.workspace.clone(), worktree.name.clone()))
            .is_some_and(|resource| resource.agent_id != request.slot)
        {
            return Err(AdapterError::OperationIdentityConflict(
                "agent worktree belongs to another slot".into(),
            ));
        }
    }
    purge(runtime, &request.slot);
    Ok(PurgeAgentSlotReceipt {
        rt_op_id: request.rt_op_id.clone(),
        slot: request.slot.clone(),
    })
}

pub(super) fn purge(runtime: &mut MemoryRuntime, slot: &AgentSlot) {
    runtime.agents.remove(slot);
    runtime
        .worktrees
        .retain(|_, resource| &resource.agent_id != slot);
    runtime.worktree_incarnations.remove(slot);
    runtime.homes.remove(slot);
    runtime.restored_conversations.remove(slot);
    runtime.purged_slots.insert(slot.clone());
}

pub(super) fn validate_launch(launch: &AgentProcessPlan) -> crate::Result<()> {
    if launch.program.trim().is_empty()
        || launch.program.contains('\0')
        || launch.args.iter().any(|arg| arg.contains('\0'))
        || launch.env.iter().any(|(name, value)| {
            name.is_empty() || name.contains(['=', '\0']) || value.contains('\0')
        })
    {
        return Err(AdapterError::Rejected("invalid agent process plan".into()));
    }
    Ok(())
}

pub(super) fn validate_conversation(conversation: &ConversationId) -> crate::Result<()> {
    let id: &str = conversation.0.as_ref();
    if id.is_empty() || id.len() > 512 || id.trim() != id || id.chars().any(char::is_control) {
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
