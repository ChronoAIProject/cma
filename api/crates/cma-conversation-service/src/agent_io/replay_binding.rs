use crate::replay_identity::{
    ExpectedReplayCommand, ObservedReplayCommand, ReplayEntryAction, ReplayEntryInput,
    ReplayWindowIdentity, replay_command_identity, replay_page_actions, replay_time,
    replay_window_identity,
};
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        AgentEventStreamAuthorization, AgentReadError, AgentReadService, AgentReplayWindow,
        AgentResponseBinding, agent_event_read_diagnostics as diagnostics,
        agent_io::{AgentCommandService, AgentEventKind, ReplayBindingEffects},
    },
};

pub struct ReplayBindingReader<'a>(ReplayBindingEffects<'a>);

impl<'a> ReplayBindingReader<'a> {
    // formal: no decision — Borrow the existing command Store receiver.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.replay_binding_effects())
    }

    /// Correlate durable source commands before the public projection leaves the current fence.
    // formal: no decision — Hold the result of the bounded replay until the existing release revalidation.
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
        reads.validate_event_stream(authorization).await?;
        result
    }

    /// The caller must bound all private IO and fence every result before release.
    // formal: core — Bind exactly the reached turn starts in order under the original authority. | crate::replay_identity::replay_page_actions
    pub async fn bind_replay_window_unfenced(
        &self,
        authorization: &AgentEventStreamAuthorization,
        mut window: AgentReplayWindow,
    ) -> Result<AgentReplayWindow, AgentReadError> {
        let (held, id) = self.0.authority(authorization);
        let target = layer2_core::resource_access::ResourceTarget::Agent {
            agent_id: id.clone(),
        };
        let owner = held.snapshot.scope(&target).map_err(|_| corrupt())?.owner;
        let original = held.snapshot.lineage.agent.as_ref().ok_or_else(corrupt)?;
        if !replay_window_identity(
            ReplayWindowIdentity { agent: id.as_str(), created_at: &original.created_at },
            ReplayWindowIdentity { agent: window.header.id.as_str(), created_at: &window.header.created_at },
        ) {
            return Err(corrupt());
        }
        let entries = window.entries.iter().map(|entry| ReplayEntryInput {
            candidate: entry.replay_candidate(),
            started: match &entry.kind {
                Some(AgentEventKind::TurnStarted { turn_sequence }) => Some(*turn_sequence),
                _ => None,
            },
        }).collect::<Vec<_>>();
        let actions = replay_page_actions(&entries);
        for (entry, action) in window.entries.iter_mut().zip(actions) {
            let turn = match action {
                ReplayEntryAction::Keep => continue,
                ReplayEntryAction::Corrupt => return Err(corrupt()),
                ReplayEntryAction::ReadCommand(turn) => turn,
            };
            let command_id = AgentCommandId(entry.take_replay_candidate().ok_or_else(corrupt)?);
            let record = self.0.read(&command_id).await?
                .ok_or_else(corrupt)?;
            record.validate().map_err(|_| corrupt())?;
            let envelope = &record.receipt.envelope;
            let dispatch = record.work.dispatch.as_ref().ok_or_else(corrupt)?;
            if !replay_command_identity(
                &ExpectedReplayCommand {
                    command: command_id.as_str(),
                    agent: id.as_str(),
                    owner: &owner,
                    turn,
                    sequence: entry.sequence,
                    appended_at: &entry.appended_at,
                },
                &ObservedReplayCommand {
                    command: envelope.command_id.as_str(),
                    agent: envelope.agent_id.as_str(),
                    owner: &envelope.owner,
                    operation: envelope.command.kind(),
                    dispatch_turn: dispatch.turn_sequence,
                    claim_command: dispatch.claim.command_id.as_str(),
                    claim_agent: dispatch.claim.agent_id.as_str(),
                    fenced_at: &dispatch.fenced_at,
                },
            ) {
                return Err(corrupt());
            }
            let admitted = replay_timestamp(&record.receipt.admitted_at)?;
            let created = replay_timestamp(&original.created_at)?;
            if !replay_time(admitted, created) {
                return Err(corrupt());
            }
            entry.response_binding = Some(AgentResponseBinding {
                command_id,
                response_id: record.receipt.response_id.clone().ok_or_else(corrupt)?,
                turn_sequence: turn,
            });
        }
        Ok(window)
    }
}

// formal: no decision — Use the original RFC3339 parser and propagate its exact corruption refusal.
fn replay_timestamp(value: &str) -> Result<i128, AgentReadError> {
    time::OffsetDateTime::parse(value, &time::format_description::well_known::Rfc3339)
        .map(|value| value.unix_timestamp_nanos())
        .map_err(|_| corrupt())
}

// formal: no decision — Construct the fixed corrupt binding response.
fn corrupt() -> AgentReadError {
    AgentReadError::Corrupt("Agent turn command binding is unavailable".into())
}
