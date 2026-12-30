//! Preserve durable lane order when selecting the next claimable command.

use std::future::Future;

use layer2_core::sandbox::{
    agent_io::{command_ready_for_claim, AdmittedAgentCommand, AgentCommand},
    Agent,
};

pub mod rules;

use rules::{candidate, parent_fence, Candidate, Parent};

// formal: core — Read parent presence only after an unmatched guarded write. | command_worker_claim::rules::parent_fence
pub async fn check_parent<P, E, Write, Read>(
    port: P,
    write: impl FnOnce(P) -> Write,
    read_missing: impl FnOnce(P) -> Read,
) -> Result<bool, E>
where
    Write: Future<Output = Result<(P, bool), E>>,
    Read: Future<Output = Result<bool, E>>,
{
    let (port, matched) = write(port).await?;
    match parent_fence(matched) {
        Parent::Current => Ok(true),
        Parent::ReadPresence => read_missing(port).await,
    }
}

// formal: core — Scan durable queue priority and preserve the first eligible row with its original payload. | command_worker_claim::rules::candidate
pub fn select_ready<T>(
    mut ordered: Vec<(AdmittedAgentCommand, T)>,
    agent: Option<&Agent>,
    now: &str,
) -> Option<(AdmittedAgentCommand, T)> {
    // The priority key already includes the durable agent order.
    ordered.sort_by_key(|(command, _)| command.queue_priority());
    let mut message_held = false;
    for (command, row) in ordered {
        let stale = agent.is_some_and(|agent| command.predates_owner_restart(agent));
        let before = message_held;
        match candidate(
            before,
            stale,
            !stale && command.holds_message_order(now),
            matches!(
                command.receipt.envelope.command,
                AgentCommand::Message { .. }
            ),
        ) {
            Candidate::Skip {
                message_held: retained,
            } => message_held = retained,
            Candidate::Check {
                message_held: retained,
            } => {
                message_held = retained;
                if command_ready_for_claim(&command, agent, now) {
                    return Some((command, row));
                }
            }
        }
    }
    None
}
