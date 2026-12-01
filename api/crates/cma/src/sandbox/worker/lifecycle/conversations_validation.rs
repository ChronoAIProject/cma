use std::collections::BTreeMap;

use layer2_core::sandbox::{Agent, AgentStatus, Sandbox};

use super::{super::checkpoint::require_quiet_agent, WorkerFailure};

pub(super) fn validate_reopen_set<'a>(
    sandbox: &Sandbox,
    agents: &'a [Agent],
    checkpoint: Option<&layer2_core::sandbox::SandboxCheckpointRef>,
) -> Result<Vec<&'a Agent>, WorkerFailure> {
    let by_id = checkpoint
        .into_iter()
        .flat_map(|checkpoint| &checkpoint.conversations)
        .map(|conversation| {
            (
                &conversation.agent_id,
                conversation.conversation_id.as_str(),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let live = agents
        .iter()
        .filter(|agent| sandbox.restores_agent(agent))
        .collect::<Vec<_>>();
    let matches = live.iter().all(|agent| {
        agent.status == AgentStatus::Paused
            && require_quiet_agent(agent).is_ok()
            && agent
                .conversation
                .conversation_id
                .as_deref()
                .is_some_and(|current| {
                    sandbox.retained_home_recovery().is_some()
                        || by_id.get(&agent.id).copied() == Some(current)
                })
    });
    if matches {
        Ok(live)
    } else {
        Err(WorkerFailure::terminal_security(
            "restored live agents do not match the pinned checkpoint conversations",
        ))
    }
}
