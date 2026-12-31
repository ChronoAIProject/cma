//! Settle the commands that waited for a published Revive.

use super::revive_command_settlement_rules::{revived_agent_commands, RevivedAgentCommands};
use super::ApplyError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::agent_io::{CommandFailure, CommandFailureCode};
use layer2_core::sandbox::store::{SandboxLifecycleMutation, SandboxStoreError};
use layer2_core::{AgentId, SandboxId};
use mongodb::{bson::Document, ClientSession};

/// The field that names the command which started a Revive.
pub const REVIVE_TRIGGER_COMMAND: &str = "op_revive_trigger_command_id";

/// The Revive that the settled commands were admitted under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishedRevive<'a> {
    pub sandbox_id: &'a SandboxId,
    pub op_id: &'a str,
    pub op_fence: u64,
}

/// Command writes on the transaction that publishes the Revive.
pub trait RevivedCommandWrites: Sync {
    /// Settle the command that started this Revive, if the parent row names one.
    fn settle_trigger<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        parent: &'a Document,
        published_at: &'a str,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;

    /// Settle the commands of one Agent. Without a failure they may run.
    fn settle_agent<'a>(
        &'a self,
        session: &'a mut ClientSession,
        revive: PublishedRevive<'a>,
        agent: &'a AgentId,
        failure: Option<CommandFailure>,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;
}

/// Settle the trigger first, then the commands of every published Agent.
// formal: blocked — Settle in the published order and stop at an Agent that is neither ready nor failed. | async trait and MongoDB session | Decided by sandbox_transactions::revive_command_settlement_rules::revived_agent_commands. | revive_command_settlement::a_published_revive_settles_its_trigger_before_its_agents
pub async fn settle_published_revive_commands(
    writes: &impl RevivedCommandWrites,
    session: &mut ClientSession,
    revive: PublishedRevive<'_>,
    mutation: &SandboxLifecycleMutation,
    parent: &Document,
) -> Result<(), ApplyError> {
    writes
        .settle_trigger(&mut *session, revive, parent, &mutation.appended_at)
        .await?;
    for change in &mutation.agents {
        let agent = &change.agent;
        let failure = match revived_agent_commands(agent.status) {
            RevivedAgentCommands::Runnable => None,
            RevivedAgentCommands::Unavailable => Some(CommandFailure {
                code: CommandFailureCode::AgentUnavailable,
                at: mutation.appended_at.clone(),
            }),
            RevivedAgentCommands::Refused => {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        };
        writes
            .settle_agent(&mut *session, revive, &agent.id, failure)
            .await?;
    }
    Ok(())
}
