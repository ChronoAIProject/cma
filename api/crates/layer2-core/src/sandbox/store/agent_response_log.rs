//! Optional, proven source windows for command-bound response observations.

use super::{Agent, AgentLogEntry, SandboxStoreError};

pub mod indexed;

/// A complete target-turn interval, ending at the captured head or including
/// the next TurnStarted as an immutable end witness. No preceding lifetime
/// prefix is needed when the first turn retains its execution model.
#[derive(Clone, serde::Serialize)]
pub struct AgentResponseLogWindow {
    pub through: u64,
    pub turn_sequence: Option<u64>,
    pub entries: Vec<AgentLogEntry>,
}

/// Output and the Agent captured with it in the same store snapshot. A newer
/// Agent is returned only after the store proves a bounded output advance.
pub struct AgentResponseCapture<T> {
    pub source: T,
    pub advanced: Option<Agent>,
}

impl<T> AgentResponseCapture<T> {
    pub fn exact(source: T) -> Self {
        Self {
            source,
            advanced: None,
        }
    }

    pub fn map<U>(self, project: impl FnOnce(T) -> U) -> AgentResponseCapture<U> {
        AgentResponseCapture {
            source: project(self.source),
            advanced: self.advanced,
        }
    }
}

#[async_trait::async_trait]
pub trait AgentResponseLogStore: Send + Sync {
    /// Routing hint only; the subsequent observation still proves the source.
    async fn agent_output_available(&self, _agent: &Agent) -> Result<bool, SandboxStoreError> {
        Ok(false)
    }
    /// None means a proven legacy format. The caller may retain its legacy
    /// implementation; an adopted format must return a reader or an error.
    async fn agent_output_reader(
        &self,
        _agent: &Agent,
        _turn: Option<u64>,
    ) -> Result<Option<Box<dyn indexed::AgentOutputReader + '_>>, SandboxStoreError> {
        Ok(None)
    }

    /// Live paging can use a proved advance without reopening the snapshot.
    async fn agent_output_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<
        Option<AgentResponseCapture<Box<dyn indexed::AgentOutputReader + '_>>>,
        SandboxStoreError,
    > {
        Ok(self
            .agent_output_reader(agent, turn)
            .await?
            .map(AgentResponseCapture::exact))
    }

    /// Extend a previously verified immutable interval. A compatible reader
    /// must prove its retained boundary and only return the verified suffix.
    /// None requests a fresh bounded read; it never asserts empty output.
    async fn agent_response_log_suffix(
        &self,
        _agent: &Agent,
        _previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError> {
        Ok(None)
    }

    /// Reads only. The proof, head and rows share one coherent snapshot.
    /// None permits legacy fallback for an unsupported/budget-exceeding
    /// interval. Corruption/quarantine is an error. A segmented implementation
    /// must never return None to authorize a legacy lifetime read.
    async fn agent_response_log_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
    ) -> Result<Option<AgentResponseLogWindow>, SandboxStoreError>;

    /// A capture without a bounded window can still provide a proved head
    /// for the validated complete legacy prefix.
    async fn agent_response_log_capture(
        &self,
        agent: &Agent,
        turn: Option<u64>,
    ) -> Result<AgentResponseCapture<Option<AgentResponseLogWindow>>, SandboxStoreError> {
        Ok(AgentResponseCapture::exact(
            self.agent_response_log_window(agent, turn).await?,
        ))
    }

    async fn agent_response_suffix_capture(
        &self,
        agent: &Agent,
        previous: &AgentResponseLogWindow,
    ) -> Result<Option<AgentResponseCapture<AgentResponseLogWindow>>, SandboxStoreError> {
        Ok(self
            .agent_response_log_suffix(agent, previous)
            .await?
            .map(AgentResponseCapture::exact))
    }
}
