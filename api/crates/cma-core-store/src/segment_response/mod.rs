//! Read-only legacy response window using the shared prepared integrity proof.
use std::future::Future;

use layer2_core::{
    sandbox::{
        agent_io::CommandOutputBinding,
        agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
        store::{
            indexed::AgentOutputReader, AgentResponseCapture, AgentResponseLogWindow,
            SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentLogTurnFacts,
    },
    AgentId,
};
use mongodb::{
    bson::{Bson, Document},
    Client, ClientSession, Collection, SessionCursor,
};

use crate::agent_log_segments::{read_format, Head};
use crate::segment_response_window::{
    lineage,
    rules::{
        binding_matches, response_window_end, response_window_plan, response_window_witness,
        WindowPlan, WindowWitness,
    },
};

/// The legacy reader's bounded interval and its prepared integrity proof.
pub trait LegacyHead: Send + Sync {
    fn last_seq(&self) -> u64;
    fn has_integrity_proof(&self) -> bool;
}

/// The certified log already opened in the supplied snapshot session.
pub trait IndexedCapture: Send + Sync {
    fn active_head(&self) -> &Head;
    fn through(&self) -> u64;
}

/// Read accounting used at the original cursor boundaries.
pub trait ReadObservation: Send {
    fn next(
        &mut self,
        cursor: &mut SessionCursor<Document>,
        session: &mut ClientSession,
    ) -> impl Future<Output = mongodb::error::Result<Option<Document>>> + Send;
    fn complete(&mut self);
}

/// Database handles and existing integrity operations supplied by the caller.
pub trait ReadPort: Send + Sync {
    type LegacyHead: LegacyHead;
    type IndexedCapture: IndexedCapture;
    type Observation: ReadObservation;

    fn client(&self) -> &Client;
    fn agents(&self) -> &Collection<Document>;
    fn agent_log(&self) -> &Collection<Document>;
    fn evidence(&self) -> &Collection<Document>;
    fn bounded_response_reads(&self) -> bool;
    fn bounded_log_enabled(&self, agent: &AgentId) -> bool;
    fn observe_read(&self, collection: &str) -> Self::Observation;
    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError>;
    fn log_document(&self, entry: &AgentLogEntry) -> Result<Document, SandboxStoreError>;
    fn take_message_checkpoint(&self, row: &mut Document) -> Option<Bson>;

    fn response_head(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(Self::LegacyHead, Agent), SandboxStoreError>> + Send;

    fn read_bounded(
        &self,
        agent: &AgentId,
        after: u64,
        through: u64,
        head: &Self::LegacyHead,
        session: &mut ClientSession,
        byte_budget: usize,
    ) -> impl Future<Output = Result<Option<Vec<AgentLogEntry>>, SandboxStoreError>> + Send;

    fn verify_command_at(
        &self,
        binding: &CommandOutputBinding,
        head: &Self::LegacyHead,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<(), SandboxStoreError>> + Send;

    fn capture(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Self::IndexedCapture, SandboxStoreError>> + Send;

    fn validate_snapshot(
        &self,
        captured: &Self::IndexedCapture,
        session: &ClientSession,
    ) -> Result<(), SandboxStoreError>;

    fn points(
        &self,
        captured: &Self::IndexedCapture,
        sequences: &[u64],
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Vec<AgentLogEntry>, SandboxStoreError>> + Send;

    fn tool_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<AgentToolOutputState>, SandboxStoreError>> + Send;

    fn turn_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<Box<AgentLogTurnFacts>>, SandboxStoreError>> + Send;

    fn turn_output_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<Option<AgentTurnOutputIndex>, SandboxStoreError>> + Send;

    fn output_change(
        &self,
        head: &Head,
        key: &str,
        row: Document,
    ) -> Result<Option<AgentOutputChange>, SandboxStoreError>;
}

pub struct ResponseReader<P>(pub P);

const MAX_ENTRIES: u64 = 200;
const MAX_BYTES: usize = 4 * 1024 * 1024;

mod advance;
mod boundary;
mod indexed;
mod suffix;
mod telemetry;
pub use telemetry::emit;
use telemetry::{Attempt, Outcome};

impl<P: ReadPort> ResponseReader<P> {
    pub async fn agent_output_available(&self, agent: &Agent) -> Result<bool, SandboxStoreError> {
        let row = self
            .0
            .agents()
            .find_one(mongodb::bson::doc! {"_id":agent.id.as_str()})
            .await
            .map_err(|e| SandboxStoreError::Unavailable(e.to_string()))?
            .ok_or(SandboxStoreError::NotFound)?;
        Ok(read_format(&row)?.is_some())
    }
    pub async fn agent_output_reader<'a>(
        self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + 'a>>, SandboxStoreError>
    where
        P: 'a,
    {
        Ok(indexed::open(self.0, agent, turn, false, None)
            .await?
            .map(|capture| capture.source))
    }

    pub async fn agent_output_capture<'a>(
        self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + 'a>>>, SandboxStoreError>
    where
        P: 'a,
    {
        indexed::open(self.0, agent, turn, true, None).await
    }

    pub async fn agent_bound_output_capture<'a>(
        self,
        agent: &Agent,
        binding: &CommandOutputBinding,
        allow_advance: bool,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + 'a>>>, SandboxStoreError>
    where
        P: 'a,
    {
        indexed::open(
            self.0,
            agent,
            Some(binding.turn_sequence),
            allow_advance,
            Some(binding),
        )
        .await
    }

    pub async fn agent_bound_response_window(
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

    pub async fn agent_response_log_suffix(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(suffix::read(&self.0, agent, previous, false)
            .await?
            .map(|capture| capture.source))
    }

    pub async fn agent_response_suffix_capture(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
        suffix::read(&self.0, agent, previous, true).await
    }

    pub async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(self
            .response_window(agent, turn_sequence, false, None)
            .await?
            .source)
    }

    pub async fn agent_response_log_capture(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        self.response_window(agent, turn_sequence, true, None).await
    }

    // formal: blocked — MongoDB ClientSession and the async certified Log port execute the proved window decisions. | segment_response_window::rules::binding_matches | segment_response_window::rules::response_window_plan | segment_response_window::rules::response_window_end | segment_response_window::rules::response_window_witness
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
        if !self.0.bounded_response_reads() || !self.0.bounded_log_enabled(&agent.id) {
            return Ok(AgentResponseCapture::exact(None));
        }
        let mut attempt = Attempt::new();
        let mut session = self
            .0
            .client()
            .start_session()
            .snapshot(true)
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        let (head, captured) = self.0.response_head(&agent.id, &mut session).await?;
        if let Some(binding) = binding {
            if !binding_matches(
                binding.agent_id.as_str(),
                lineage(agent),
                lineage(&captured),
            ) {
                return Err(SandboxStoreError::CommandOutputMismatch);
            }
            self.0
                .verify_command_at(binding, &head, &mut session)
                .await?;
        }
        let advanced = advance::check_legacy(
            &self.0,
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
        let last = head.last_seq();
        let entries = match response_window_plan(
            head.has_integrity_proof(),
            turn_sequence,
            last,
            MAX_ENTRIES - 1,
        ) {
            WindowPlan::Untrusted => {
                attempt.finish(Outcome::Untrusted);
                return Ok(fallback());
            }
            WindowPlan::HeaderOnly => Vec::new(),
            WindowPlan::Conflict => return Err(SandboxStoreError::SequenceConflict),
            WindowPlan::Read { turn, after, limit } => {
                let next_turn =
                    boundary::next_turn(&self.0, &agent.id, turn, limit, &mut session).await?;
                // The witness belongs to this response's proof; payloads after it
                // must not spend this response's budget or force lifetime fallback.
                let Some(through) = response_window_end(next_turn, limit, last) else {
                    attempt.finish(Outcome::Budget);
                    return Ok(fallback());
                };
                let Some(window) = self
                    .0
                    .read_bounded(&agent.id, after, through, &head, &mut session, MAX_BYTES)
                    .await?
                else {
                    attempt.finish(Outcome::Budget);
                    return Ok(fallback());
                };
                let modelled_first = window.first().and_then(|entry| match &entry.kind {
                    AgentLogKind::TurnStarted {
                        turn_sequence,
                        model: Some(_),
                        ..
                    } => Some(*turn_sequence),
                    _ => None,
                });
                let last_turn = window.last().and_then(|entry| match &entry.kind {
                    AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
                    _ => None,
                });
                match response_window_witness(turn, modelled_first, next_turn, last_turn) {
                    WindowWitness::MissingModel => {
                        // Historical TurnStarted may need preceding settings history.
                        // The current model cannot certify that prior turn.
                        attempt.finish(Outcome::Model);
                        return Ok(fallback());
                    }
                    WindowWitness::Conflict => return Err(SandboxStoreError::SequenceConflict),
                    WindowWitness::Verified => window,
                }
            }
        };
        attempt.finish(Outcome::Bounded);
        Ok(AgentResponseCapture {
            source: Some(AgentResponseLogWindow {
                through: last,
                turn_sequence,
                entries,
            }),
            advanced: advanced.then_some(captured),
        })
    }
}
