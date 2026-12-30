//! Read-only legacy response window using the shared prepared integrity proof.
use std::sync::Arc;

use layer2_core::sandbox::{
    agent_io::CommandOutputBinding,
    store::{
        indexed::AgentOutputReader, AgentResponseCapture, AgentResponseLogStore,
        AgentResponseLogWindow, SandboxStoreError,
    },
    Agent, AgentLogKind,
};

use super::{
    agent_log_reads::{integrity::read_response_head, read_bounded},
    sandbox_mongo::MongoSandboxStore,
};

const MAX_ENTRIES: u64 = 200;
const MAX_BYTES: usize = 4 * 1024 * 1024;

mod advance;
mod boundary;
#[path = "../../../cma-core-store/src/segment_indexed_capture.rs"]
mod indexed;
mod suffix;
pub(crate) use cma_core_store::segment_response_window::telemetry::emit;
use cma_core_store::{
    segment_response_suffix::rules::suffix_boundary,
    segment_response_window::{
        lineage,
        rules::{
            binding_matches, response_window_plan, response_window_witness, WindowPlan,
            WindowWitness,
        },
        telemetry::{Attempt, Outcome},
    },
};

impl MongoSandboxStore {
    pub(crate) fn with_bounded_response_reads(mut self, enabled: bool) -> Self {
        self.bounded_response_reads = enabled;
        self
    }

    pub(crate) fn response_log_reader(self: &Arc<Self>) -> Option<Arc<dyn AgentResponseLogStore>> {
        // The optional optimization applies to legacy records. Adopted records
        // must keep their compatible reader when writer/admission flags close.
        Some(self.clone() as Arc<dyn AgentResponseLogStore>)
    }
}

#[async_trait::async_trait]
impl AgentResponseLogStore for MongoSandboxStore {
    async fn agent_output_available(&self, agent: &Agent) -> Result<bool, SandboxStoreError> {
        let row = self
            .agents
            .find_one(mongodb::bson::doc! {"_id":agent.id.as_str()})
            .await
            .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?
            .ok_or(SandboxStoreError::NotFound)?;
        Ok(super::agent_log_segments::read_format(&row)?.is_some())
    }
    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        Ok(indexed::open(self, agent, turn, false, None)
            .await?
            .map(|capture| capture.source))
    }

    async fn agent_output_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        indexed::open(self, agent, turn, true, None).await
    }

    async fn agent_bound_output_capture(
        &self,
        agent: &Agent,
        binding: &CommandOutputBinding,
        allow_advance: bool,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        indexed::open(
            self,
            agent,
            Some(binding.turn_sequence),
            allow_advance,
            Some(binding),
        )
        .await
    }

    async fn agent_bound_response_window(
        &self,
        agent: &Agent,
        binding: &CommandOutputBinding,
        allow_advance: bool,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        self.response_window(
            agent,
            Some(binding.turn_sequence),
            allow_advance,
            Some(binding),
        )
        .await
    }

    async fn agent_response_log_suffix(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(suffix::read(self, agent, previous, false)
            .await?
            .map(|capture| capture.source))
    }

    async fn agent_response_suffix_capture(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
        suffix::read(self, agent, previous, true).await
    }

    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(self
            .response_window(agent, turn_sequence, false, None)
            .await?
            .source)
    }

    async fn agent_response_log_capture(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        self.response_window(agent, turn_sequence, true, None).await
    }
}

impl MongoSandboxStore {
    async fn response_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
        allow_advance: bool,
        binding: Option<&CommandOutputBinding>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        // A legacy window is never trusted outside the bounded log cohort.
        // Read the authorized prefix directly, including its command proof,
        // instead of treating an append between snapshots as corruption.
        if !self.bounded_response_reads || !self.bounded_log_enabled(&agent.id) {
            return Ok(AgentResponseCapture::exact(None));
        }
        let mut attempt = Attempt::new();
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let (head, captured) = read_response_head(self, &agent.id, &mut session).await?;
        if let Some(binding) = binding {
            if !binding_matches(
                binding.agent_id.as_str(),
                lineage(agent),
                lineage(&captured),
            ) {
                return Err(SandboxStoreError::CommandOutputMismatch);
            }
            super::agent_log_store::verify_command_at(self, binding, &head, &mut session).await?;
        }
        let advanced = advance::check_legacy(
            self,
            agent,
            &captured,
            &head,
            turn_sequence,
            &mut session,
            allow_advance,
        )
        .await?;
        // A budget or model fallback can still fold the proved prefix. Its
        // upper bound follows this capture even while later writes continue.
        let fallback = || AgentResponseCapture {
            source: None,
            advanced: advanced.then(|| captured.clone()),
        };
        let mut entries = Vec::new();
        let read_plan =
            response_window_plan(head.trusted, turn_sequence, head.last_seq, MAX_ENTRIES - 1);
        if read_plan == WindowPlan::Untrusted {
            attempt.finish(Outcome::Untrusted);
            return Ok(fallback());
        }
        if read_plan == WindowPlan::Conflict {
            return Err(SandboxStoreError::SequenceConflict);
        }
        if let WindowPlan::Read { turn, after, limit } = read_plan {
            let next_turn = boundary::next_turn(self, &agent.id, turn, limit, &mut session).await?;
            // The witness belongs to this response's proof; payloads after it
            // must not spend this response's budget or force lifetime fallback.
            let Some(through) = suffix_boundary(next_turn, limit, head.last_seq) else {
                attempt.finish(Outcome::Budget);
                return Ok(fallback());
            };
            let Some(window) = read_bounded(
                self,
                &agent.id,
                after,
                through,
                &head,
                &mut session,
                MAX_BYTES,
            )
            .await?
            else {
                attempt.finish(Outcome::Budget);
                return Ok(fallback());
            };
            let first = window.first().and_then(|entry| match &entry.kind {
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    model: Some(_),
                    ..
                } => Some(*turn_sequence),
                _ => None,
            });
            let last = window.last().and_then(|entry| match entry.kind {
                AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
                _ => None,
            });
            match response_window_witness(turn, first, next_turn, last) {
                WindowWitness::MissingModel => {
                    // A historical turn without a retained model needs its preceding settings history.
                    attempt.finish(Outcome::Model);
                    return Ok(fallback());
                }
                WindowWitness::Conflict => return Err(SandboxStoreError::SequenceConflict),
                WindowWitness::Verified => {}
            }
            entries = window;
        }
        attempt.finish(Outcome::Bounded);
        Ok(AgentResponseCapture {
            source: Some(AgentResponseLogWindow {
                through: head.last_seq,
                turn_sequence,
                entries,
            }),
            advanced: advanced.then_some(captured),
        })
    }
}
