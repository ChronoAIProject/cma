use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::{Agent, AgentLogEntry, AgentStatus};
use cma_conversation_domain::dispatch_evidence::{may_hold_unpublished_open, OpeningStage};
use cma_conversation_domain::transcript_rows::transcript_matches_conversation;

pub(super) fn validate(
    agent: &Agent,
    latest: Option<&(String, u64)>,
    entries: &[AgentLogEntry],
) -> Result<(), String> {
    let held = agent.conversation.conversation_id.as_deref();
    let generation = agent.conversation.runtime_generation;
    let logged = latest.map(|(id, generation)| (id.as_str(), *generation));
    if transcript_matches_conversation(held, generation, logged) {
        return Ok(());
    }
    match (held, logged) {
        (Some(id), None) if !id.trim().is_empty() && unpublished_open(agent, id, entries) => Ok(()),
        _ => Err("agent conversation identity disagrees with its log".into()),
    }
}

fn unpublished_open(agent: &Agent, id: &str, entries: &[AgentLogEntry]) -> bool {
    let stage = match agent.status {
        AgentStatus::Starting => OpeningStage::Starting,
        AgentStatus::Failed | AgentStatus::Stopped | AgentStatus::Deleted => OpeningStage::Ended,
        _ => OpeningStage::Other,
    };
    let other_lease = agent
        .operation_lease()
        .is_some_and(|lease| lease.op_kind != MajorOpKind::StartAgent);
    if !may_hold_unpublished_open(
        agent.conversation.runtime_generation,
        agent.ready_at.is_some(),
        agent.conversation.active_turn.is_some() || agent.conversation.operation.is_some(),
        stage,
        other_lease,
    ) {
        return false;
    }
    let Some(receipt) = &agent.work.original_open else {
        return false;
    };
    if !receipt.matches(&agent.id, id) {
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
