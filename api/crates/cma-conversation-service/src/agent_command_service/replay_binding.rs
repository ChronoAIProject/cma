use super::{
    reading_rules::admitted_before_agent,
    record::{dispatched, holder, moment},
    replay_rules::{same_window, turn_command, StartedTurn},
    *,
};
use layer2_core::sandbox::{
    agent_event_read_diagnostics as diagnostics, AgentEventStreamAuthorization, AgentReadError,
    AgentReadService, AgentReplayWindow, AgentReplayWindowBinding, AgentResponseBinding,
};

#[async_trait::async_trait]
impl AgentReplayWindowBinding for AgentCommandService {
    // formal: no decision — Forward the window to the service.
    async fn bind_replay_window_unfenced(
        &self,
        authorization: &AgentEventStreamAuthorization,
        window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        AgentCommandService::bind_replay_window_unfenced(self, authorization, window).await
    }

    // formal: no decision — Forward the window to the service.
    async fn bind_message_window_unfenced(
        &self,
        reads: &AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        AgentCommandService::bind_message_window_unfenced(self, reads, authorization, window).await
    }
}

impl AgentCommandService {
    /// Correlation is established from the durable source command under the
    /// held history authority, before the public projection can leave core.
    // formal: no decision — Bind the window within the authority and fence it before the answer or its error leaves.
    pub async fn bind_replay_window(
        &self,
        reads: &AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        diagnostics::phase("replay_command_binding");
        let result = authorization
            .bounded(self.bind_replay_window_unfenced(authorization, window))
            .await
            .inspect_err(diagnostics::failed);
        // Dependency failures cannot extend revoked or expired authority.
        reads.validate_event_stream(authorization).await?;
        result
    }

    /// The caller must bound all private IO and fence every result before release.
    // formal: core — Name the command and the response of each started turn in the window. | AgentCommandStore | Only an entry that names a command is looked up. A command that is absent or does not fit is damage. Also decided by agent_command_service::replay_rules::same_window, agent_command_service::reading_rules::admitted_before_agent. | agent_command_service::replay_rules::turn_command
    pub(super) async fn bind_replay_window_unfenced(
        &self,
        authorization: &AgentEventStreamAuthorization,
        mut window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        let (held, id, _) = authorization.resource();
        let target = ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        let owner = held.snapshot.scope(&target).map_err(|_| corrupt())?.owner;
        let original = held.snapshot.lineage.agent.as_ref().ok_or_else(corrupt)?;
        if !same_window(
            window.header.id.as_str(),
            &window.header.created_at,
            id.as_str(),
            &original.created_at,
        ) {
            return Err(corrupt());
        }
        for entry in &mut window.entries {
            let Some(candidate) = entry.command_candidate.take() else {
                continue;
            };
            let Some(AgentEventKind::TurnStarted { turn_sequence }) = &entry.kind else {
                return Err(corrupt());
            };
            let command_id = AgentCommandId(candidate);
            let record = self
                .store
                .get_command(&command_id)
                .await
                .map_err(|_| {
                    AgentReadError::Unavailable("command binding read unavailable".into())
                })?
                .ok_or_else(corrupt)?;
            record.validate().map_err(|_| corrupt())?;
            let dispatch = record.work.dispatch.as_ref().ok_or_else(corrupt)?;
            if !turn_command(
                dispatched(&record, dispatch),
                StartedTurn {
                    command: command_id.as_str(),
                    holder: holder(id, &owner),
                    turn: *turn_sequence,
                    sequence: entry.sequence,
                    appended_at: &entry.appended_at,
                },
            ) {
                return Err(corrupt());
            }
            if admitted_before_agent(
                moment(&record.receipt.admitted_at).ok_or_else(corrupt)?,
                moment(&original.created_at).ok_or_else(corrupt)?,
            ) {
                return Err(corrupt());
            }
            entry.response_binding = Some(AgentResponseBinding {
                command_id,
                response_id: record.receipt.response_id.clone().ok_or_else(corrupt)?,
                turn_sequence: *turn_sequence,
            });
        }
        Ok(window)
    }
}

// formal: no decision — Name a damaged turn binding.
fn corrupt() -> AgentReadError {
    AgentReadError::Corrupt("Agent turn command binding is unavailable".into())
}
