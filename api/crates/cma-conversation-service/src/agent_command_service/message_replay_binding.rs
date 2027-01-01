use super::{
    reading_rules::admitted_before_agent,
    record::{dispatched, holder, moment, user_message},
    replay_rules::{same_window, steering_command, SteeringMessage},
    *,
};
use layer2_core::sandbox::{
    agent_event_read_diagnostics as diagnostics, AgentEventStreamAuthorization, AgentReadError,
    AgentReadService, AgentReplayWindow,
};

impl AgentCommandService {
    /// Optional correlation for exact same-transaction steering messages, under held history access.
    // formal: no decision — Bind the window within the authority and fence it before the answer or its error leaves.
    pub async fn bind_message_window(
        &self,
        reads: &AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        diagnostics::phase("replay_message_binding");
        let result = authorization
            .bounded(self.bind_message_window_unfenced(reads, authorization, window))
            .await
            .inspect_err(diagnostics::failed);
        reads.validate_event_stream(authorization).await?;
        result
    }

    /// The caller must bound all private IO and fence every result before release.
    // formal: core — Name the command of each steering message in the window. | AgentReadService and AgentCommandStore | Only a message of a person is looked up. A message without a command stays unnamed, and a command that does not fit is damage. Also decided by agent_command_service::replay_rules::same_window, agent_command_service::reading_rules::admitted_before_agent. | agent_command_service::replay_rules::steering_command
    pub(super) async fn bind_message_window_unfenced(
        &self,
        reads: &AgentReadService,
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
            if !user_message(entry.kind.as_ref()) {
                continue;
            }
            let Some(operation) = reads.steering_operation(authorization, entry).await? else {
                continue;
            };
            let Some(record) = self
                .store
                .get_operation_command(id, operation)
                .await
                .map_err(|_| {
                    AgentReadError::Unavailable("message binding read unavailable".into())
                })?
            else {
                // Historical steering through a non-ledger interface remains unbound.
                continue;
            };
            record.validate().map_err(|_| corrupt())?;
            let envelope = &record.receipt.envelope;
            let dispatch = record.work.dispatch.as_ref().ok_or_else(corrupt)?;
            if !steering_command(
                dispatched(&record, dispatch),
                SteeringMessage {
                    holder: holder(id, &owner),
                    operation,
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
            entry.message_command_id = Some(envelope.command_id.clone());
        }
        Ok(window)
    }
}
// formal: no decision — Name a damaged message binding.
fn corrupt() -> AgentReadError {
    AgentReadError::Corrupt("Agent message command binding is unavailable".into())
}
