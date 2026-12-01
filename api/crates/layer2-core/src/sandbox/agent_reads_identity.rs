use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::{Agent, AgentLogEntry, AgentStatus};
use crate::seconds_from_rfc3339;

pub(super) fn validate(
    agent: &Agent,
    latest: Option<&(String, u64)>,
    entries: &[AgentLogEntry],
) -> Result<(), String> {
    match (
        agent.conversation.conversation_id.as_deref(),
        agent.conversation.runtime_generation,
        latest,
    ) {
        (None, None, None) => Ok(()),
        (Some(id), Some(generation), Some((logged_id, logged_generation)))
            if id == logged_id && generation == *logged_generation =>
        {
            Ok(())
        }
        // Retained data can contain a native Open receipt written before the
        // matching ConversationOpened event was committed.
        // It authorizes no turn and fabricates no conversation-available event.
        (Some(id), Some(1), None) if !id.trim().is_empty() && unpublished_open(agent, entries) => {
            Ok(())
        }
        _ => Err("agent conversation identity disagrees with its log".into()),
    }
}

fn unpublished_open(agent: &Agent, entries: &[AgentLogEntry]) -> bool {
    if agent.ready_at.is_some()
        || agent.conversation.active_turn.is_some()
        || agent.conversation.operation.is_some()
        || !matches!(
            agent.status,
            AgentStatus::Starting
                | AgentStatus::Failed
                | AgentStatus::Stopped
                | AgentStatus::Deleted
        )
        || (agent.status == AgentStatus::Starting
            && agent
                .operation_lease()
                .is_some_and(|lease| lease.op_kind != MajorOpKind::StartAgent))
    {
        return false;
    }
    let Some(receipt) = &agent.work.original_open else {
        return false;
    };
    if receipt.operation_id != format!("agent:{}:open:v1", agent.id)
        || receipt.request_sha256.len() != 64
        || !receipt
            .request_sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || seconds_from_rfc3339(&receipt.completed_at).is_none()
    {
        return false;
    }
    let mut completed = entries.iter().filter(|entry| {
        crate::sandbox::agent_log_projection::retained_work_event(
            &entry.kind,
            "work_step_completed",
            "open_conversation",
        )
    });
    completed
        .next()
        .is_some_and(|entry| entry.appended_at == receipt.completed_at)
        && completed.next().is_none()
}
