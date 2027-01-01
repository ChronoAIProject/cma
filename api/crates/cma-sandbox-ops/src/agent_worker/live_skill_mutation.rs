//! Prepare the fenced write for the admitted Agent Skill.

use super::{
    skill_publication::current_skill_fence,
    skill_publication_rules::{
        live_skill_mutation_counters, live_skill_terminal, LiveSkillTerminal,
    },
};
use layer2_core::{
    rfc3339_at,
    sandbox::{
        store::{AgentWorkMutation, SandboxStoreError},
        Agent, AgentLogKind, AgentSkillInstallStatus,
    },
};
use std::time::SystemTime;

// formal: blocked — Preserve the admitted Skill and holder while preparing the terminal write. | Layer 2 Agent and RFC3339 | live_skill_terminal classifies the error and prepare_live_skill_mutation binds the original counters and fence. | skill_publication::live_skill_terminal_keeps_error_and_write_identity
pub fn prepare_live_skill_result(
    current: &Agent,
    holder: &str,
    error: Option<&str>,
    now: SystemTime,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    let mut next = current.clone();
    let installation = next
        .work
        .live_skills
        .last_mut()
        .expect("durable skill intent");
    let (status, error) = match live_skill_terminal(error) {
        LiveSkillTerminal::Installed => (AgentSkillInstallStatus::Installed, None),
        LiveSkillTerminal::Failed(reason) => {
            (AgentSkillInstallStatus::Failed, Some(reason.to_owned()))
        }
    };
    installation.status = status;
    installation.error = error;
    let log = AgentLogKind::SkillInstallationChanged {
        skill_id: installation.reference.id.as_str().into(),
        status,
    };
    next.work.lease = None;
    next.work.ready_at = rfc3339_at(now);
    next.work.attempts = 0;
    next.work.cleanup_not_before = None;
    prepare_live_skill_mutation(current, next, vec![log], holder, now)
}

// formal: blocked — Date the typed mutation and forward the exact result of the counter and custody checks. | Layer 2 AgentWorkMutation and RFC3339 | live_skill_mutation_counters and current_skill_fence bind the revision, sequence and fence. | skill_publication::live_skill_terminal_keeps_error_and_write_identity
pub fn prepare_live_skill_mutation(
    current: &Agent,
    mut next: Agent,
    logs: Vec<AgentLogKind>,
    holder: &str,
    now: SystemTime,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    let stamp = rfc3339_at(now);
    next.updated_at = stamp.clone();
    let (revision, sequence) = live_skill_mutation_counters(
        current.revision,
        current.conversation.last_seq,
        logs.len() as u64,
    )
    .ok_or(SandboxStoreError::Conflict)?;
    next.revision = revision;
    next.conversation.last_seq = sequence;
    Ok(AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: holder.to_owned(),
        fence: current_skill_fence(current, holder, now).ok_or(SandboxStoreError::Conflict)?,
        agent: next,
        worktree: None,
        appended_at: stamp,
        sandbox_event: None,
        agent_logs: logs,
    })
}

// formal: blocked — Apply the supplied Skill preparation counter and original fenced retry. | Layer 2 AgentWorkState::retry and RFC3339 | current_skill_fence and prepare_live_skill_mutation bind the original custody and counters. | skill_publication::live_skill_retry_applies_the_proved_counter_and_original_fence
pub fn prepare_live_skill_retry(
    current: &Agent,
    holder: &str,
    now: SystemTime,
    ready_at: SystemTime,
    preparation_retries: Option<u32>,
) -> Result<AgentWorkMutation, SandboxStoreError> {
    let mut next = current.clone();
    if let Some(attempts) = preparation_retries {
        next.work
            .live_skills
            .last_mut()
            .expect("present")
            .preparation_retries = attempts;
    }
    let fence = current_skill_fence(current, holder, now).ok_or(SandboxStoreError::Conflict)?;
    next.work
        .retry(holder, fence, rfc3339_at(ready_at))
        .map_err(|_| SandboxStoreError::Conflict)?;
    prepare_live_skill_mutation(current, next, Vec::new(), holder, now)
}
