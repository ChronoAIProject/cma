//! Bind the core response reader to the application's certified log sources.

use std::sync::Arc;

use cma_core_store::{
    agent_log_segments::Head,
    segment_response::{IndexedCapture, LegacyHead, ReadObservation, ReadPort, ResponseReader},
};
use layer2_core::{
    sandbox::{
        agent_io::CommandOutputBinding,
        agent_output_index::{AgentOutputChange, AgentToolOutputState, AgentTurnOutputIndex},
        store::{
            indexed::AgentOutputReader, AgentResponseCapture, AgentResponseLogStore,
            AgentResponseLogWindow, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogTurnFacts,
    },
    AgentId,
};
use mongodb::{
    bson::{Bson, Document},
    Client, ClientSession, Collection, SessionCursor,
};

use super::{
    agent_log_integrity::TransactionLogError,
    agent_log_reads::integrity::{self, ReadHead},
    agent_log_segments::{
        capture::{self, CaptureMode, CapturedLog},
        projection::{self, EvidenceRecord},
    },
    mongo_read_telemetry::Read,
    sandbox_mongo::MongoSandboxStore,
};

pub(crate) use cma_core_store::segment_response::emit;

impl MongoSandboxStore {
    pub(crate) fn with_bounded_response_reads(mut self, enabled: bool) -> Self {
        self.bounded_response_reads = enabled;
        self
    }

    pub(crate) fn response_log_reader(self: &Arc<Self>) -> Option<Arc<dyn AgentResponseLogStore>> {
        // Adopted records keep their reader after writer and admission flags close.
        Some(self.clone() as Arc<dyn AgentResponseLogStore>)
    }
}

#[async_trait::async_trait]
impl AgentResponseLogStore for MongoSandboxStore {
    async fn agent_output_available(&self, agent: &Agent) -> Result<bool, SandboxStoreError> {
        reader(self).agent_output_available(agent).await
    }

    async fn agent_output_reader(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<Box<dyn AgentOutputReader + '_>>, SandboxStoreError> {
        reader(self).agent_output_reader(agent, turn).await
    }

    async fn agent_output_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        reader(self).agent_output_capture(agent, turn).await
    }

    async fn agent_bound_output_capture(
        &self,
        agent: &Agent,
        binding: &CommandOutputBinding,
        allow_advance: bool,
    ) -> Result<Option<AgentResponseCapture<Box<dyn AgentOutputReader + '_>>>, SandboxStoreError>
    {
        reader(self)
            .agent_bound_output_capture(agent, binding, allow_advance)
            .await
    }

    async fn agent_bound_response_window(
        &self,
        agent: &Agent,
        binding: &CommandOutputBinding,
        allow_advance: bool,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        reader(self)
            .agent_bound_response_window(agent, binding, allow_advance)
            .await
    }

    async fn agent_response_log_suffix(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        reader(self)
            .agent_response_log_suffix(agent, previous)
            .await
    }

    async fn agent_response_suffix_capture(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
        reader(self)
            .agent_response_suffix_capture(agent, previous)
            .await
    }

    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        reader(self)
            .agent_response_log_window(agent, turn_sequence)
            .await
    }

    async fn agent_response_log_capture(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        reader(self)
            .agent_response_log_capture(agent, turn_sequence)
            .await
    }
}

fn reader(store: &MongoSandboxStore) -> ResponseReader<Source<'_>> {
    ResponseReader(Source(store))
}

#[derive(Clone, Copy)]
struct Source<'a>(&'a MongoSandboxStore);

impl LegacyHead for ReadHead {
    fn last_seq(&self) -> u64 {
        self.last_seq
    }

    fn has_integrity_proof(&self) -> bool {
        self.trusted
    }
}

impl IndexedCapture for CapturedLog {
    fn active_head(&self) -> &Head {
        CapturedLog::active_head(self)
    }

    fn through(&self) -> u64 {
        CapturedLog::through(self)
    }
}

impl ReadObservation for Read {
    async fn next(
        &mut self,
        cursor: &mut SessionCursor<Document>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        self.next_in_session(cursor, session).await
    }

    fn complete(&mut self) {
        Read::complete(self);
    }
}

impl ReadPort for Source<'_> {
    type LegacyHead = ReadHead;
    type IndexedCapture = CapturedLog;
    type Observation = Read;

    fn client(&self) -> &Client {
        &self.0.client
    }

    fn agents(&self) -> &Collection<Document> {
        &self.0.agents
    }

    fn agent_log(&self) -> &Collection<Document> {
        &self.0.agent_log
    }

    fn evidence(&self) -> &Collection<Document> {
        &self.0.segment_logs.evidence
    }

    fn bounded_response_reads(&self) -> bool {
        self.0.bounded_response_reads
    }

    fn bounded_log_enabled(&self, agent: &AgentId) -> bool {
        self.0.bounded_log_enabled(agent)
    }

    fn observe_read(&self, collection: &str) -> Read {
        Read::find(collection)
    }

    fn read_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        super::agents::read_agent(row)
    }

    fn log_document(&self, entry: &AgentLogEntry) -> Result<Document, SandboxStoreError> {
        super::agent_log::log_document(entry)
    }

    fn take_message_checkpoint(&self, row: &mut Document) -> Option<Bson> {
        row.remove(super::agent_conversation_store::checkpoint::FIELD)
    }

    async fn response_head(
        &self,
        agent: &AgentId,
        session: &mut ClientSession,
    ) -> Result<(ReadHead, Agent), SandboxStoreError> {
        integrity::read_response_head(self.0, agent, session).await
    }

    async fn read_bounded(
        &self,
        agent: &AgentId,
        after: u64,
        through: u64,
        head: &ReadHead,
        session: &mut ClientSession,
        byte_budget: usize,
    ) -> Result<Option<Vec<AgentLogEntry>>, SandboxStoreError> {
        super::agent_log_reads::read_bounded(
            self.0,
            agent,
            after,
            through,
            head,
            session,
            byte_budget,
        )
        .await
    }

    async fn verify_command_at(
        &self,
        binding: &CommandOutputBinding,
        head: &ReadHead,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        super::agent_log_store::verify_command_at(self.0, binding, head, session)
            .await
            .map(|_| ())
    }

    async fn capture(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
    ) -> Result<CapturedLog, SandboxStoreError> {
        capture::capture(self.0, agent, session, CaptureMode::Snapshot)
            .await
            .map_err(transaction_error)
    }

    fn validate_snapshot(
        &self,
        captured: &CapturedLog,
        session: &ClientSession,
    ) -> Result<(), SandboxStoreError> {
        captured
            .validate_snapshot(self.0, session, CaptureMode::Snapshot)
            .map_err(transaction_error)
    }

    async fn points(
        &self,
        captured: &CapturedLog,
        sequences: &[u64],
        session: &mut ClientSession,
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        capture::points(self.0, captured, sequences, session, CaptureMode::Snapshot)
            .await
            .map_err(transaction_error)
    }

    async fn tool_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<AgentToolOutputState>, SandboxStoreError> {
        let record = projection::evidence(self.0, head, "tool_output", key, session)
            .await
            .map_err(transaction_error)?;
        Ok(match record {
            Some(EvidenceRecord::ToolOutput { tool }) => Some(tool),
            _ => None,
        })
    }

    async fn turn_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<Box<AgentLogTurnFacts>>, SandboxStoreError> {
        let record = projection::evidence(self.0, head, "turn", key, session)
            .await
            .map_err(transaction_error)?;
        Ok(match record {
            Some(EvidenceRecord::Turn { facts }) => Some(facts),
            _ => None,
        })
    }

    async fn turn_output_evidence(
        &self,
        head: &Head,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<AgentTurnOutputIndex>, SandboxStoreError> {
        let record = projection::evidence(self.0, head, "turn_output", key, session)
            .await
            .map_err(transaction_error)?;
        Ok(match record {
            Some(EvidenceRecord::TurnOutput { index }) => Some(index),
            _ => None,
        })
    }

    fn output_change(
        &self,
        head: &Head,
        key: &str,
        row: Document,
    ) -> Result<Option<AgentOutputChange>, SandboxStoreError> {
        Ok(
            match projection::read_evidence(head, "output_change", key, row)? {
                EvidenceRecord::OutputChange { change } => Some(change),
                _ => None,
            },
        )
    }
}

fn transaction_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => SandboxStoreError::Unavailable(error.to_string()),
    }
}
