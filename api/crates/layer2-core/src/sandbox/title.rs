//! Privacy-preserving values at the agent-title boundary.

use std::fmt;

use cma_sandbox_domain::agent_title::{sanitize_agent_title, validate_agent_title, TitleRejection};

use async_trait::async_trait;
use cma_conversation_domain::{
    title_fold::{fold_title_turn, title_start_row, TitleFirstMessage, TitlePurpose},
    title_transcript::TitleTranscriptEvent,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::title_sanitize::sanitized_title;

pub const AGENT_TITLE_SYSTEM_PROMPT: &str =
    "Create a 3-6 word conversation title. Return only the title, with no quotes or ornament.";
pub const AGENT_TITLE_INPUT_BYTES: usize = 2 * 1024;
pub const AGENT_TITLE_MAX_SCALARS: usize = cma_sandbox_domain::agent_title::AGENT_TITLE_SCALARS;
pub const AGENT_TITLE_FALLBACK_SCALARS: usize = 48;
pub const AGENT_TITLE_CALL_TIMEOUT_SECONDS: u64 = 10;
pub const AGENT_TITLE_CLAIM_SECONDS: u64 = 45;
pub const AGENT_TITLE_ATTEMPTS: usize = 1;
pub const AGENT_TITLE_MAX_ATTEMPTS: u32 = 3;
pub const AGENT_TITLE_RETRY_SECONDS: u64 = 60;
pub const EMPTY_AGENT_TITLE_FALLBACK: &str = "New conversation";

/// Why the write-once title was selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTitleSource {
    User,
    Generated,
    Fallback,
}

impl AgentTitleSource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Generated => "generated",
            Self::Fallback => "fallback",
        }
    }
}

/// Why a string cannot be represented as a canonical title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgentTitleError {
    #[error("agent title is empty")]
    Empty,
    #[error("agent title exceeds 64 Unicode scalars")]
    TooLong,
    #[error("agent title contains control characters")]
    ContainsControl,
    #[error("agent title is not in sanitized first-line form")]
    NotSanitized,
}

/// One non-empty, sanitized title of at most 64 Unicode scalars.
///
/// Debug deliberately reveals neither user-entered nor model-generated text.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AgentTitle(String);

impl AgentTitle {
    /// Validate an already-sanitized title without changing it.
    // formal: no decision — Forward the complete validation from cma_sandbox_domain::agent_title::validate_agent_title.
    pub fn new(value: impl Into<String>) -> Result<Self, AgentTitleError> {
        let value = value.into();
        validate_agent_title(&value).map_err(|reason| match reason {
            TitleRejection::Empty => AgentTitleError::Empty,
            TitleRejection::TooLong => AgentTitleError::TooLong,
            TitleRejection::ContainsControl => AgentTitleError::ContainsControl,
            TitleRejection::NotSanitized => AgentTitleError::NotSanitized,
        })?;
        Ok(Self(value))
    }

    /// Sanitize one untrusted user or generator value into the canonical form.
    // formal: no decision — Return the validated cleanup from cma_sandbox_domain::agent_title::sanitize_agent_title.
    pub fn sanitize(value: &str) -> Option<Self> {
        sanitize_agent_title(value).map(Self)
    }

    /// Derive the bounded deterministic fallback from the first owner message.
    pub fn fallback(owner_message: Option<&str>) -> Self {
        owner_message
            .and_then(|value| sanitized_title(value, AGENT_TITLE_FALLBACK_SCALARS))
            .and_then(|value| Self::new(value).ok())
            .unwrap_or_else(|| {
                Self::new(EMPTY_AGENT_TITLE_FALLBACK)
                    .expect("the static fallback is a canonical agent title")
            })
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AgentTitle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AgentTitle(<redacted>)")
    }
}

impl Serialize for AgentTitle {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for AgentTitle {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

/// Authorized model selection and credential for one title attempt.
#[derive(Clone)]
pub struct AgentTitleGenerationContext {
    model: String,
    bearer: String,
}

impl AgentTitleGenerationContext {
    pub fn new(model: impl Into<String>, bearer: impl Into<String>) -> Option<Self> {
        let model = model.into();
        let bearer = bearer.into();
        (!model.trim().is_empty() && !bearer.trim().is_empty()).then_some(Self { model, bearer })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn bearer(&self) -> &str {
        &self.bearer
    }
}

impl fmt::Debug for AgentTitleGenerationContext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentTitleGenerationContext")
            .field("model", &self.model)
            .field(
                "bearer",
                &format_args!("<redacted {} bytes>", self.bearer.len()),
            )
            .finish()
    }
}

/// Bounded first-turn evidence. Conversation content is always redacted in Debug.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentTitleTranscript {
    turn_sequence: u64,
    owner_message: String,
    assistant_message: String,
}

impl AgentTitleTranscript {
    pub fn from_agent_log(agent: &super::Agent, logs: &[super::AgentLogEntry]) -> Option<Self> {
        let first = agent.conversation.first_message.as_ref();
        let first = first.map(|message| TitleFirstMessage {
            purpose: message.purpose.map(|purpose| match purpose {
                super::FirstMessagePurpose::Setup => TitlePurpose::Setup,
                super::FirstMessagePurpose::Task => TitlePurpose::Task,
            }),
            turn: message.turn_sequence,
        });
        let events = title_events(logs);
        let start = title_start_row(&events, first)?;
        Self::from_events(&events[start..])
    }

    /// Fold a complete, gap-free agent log into the exact first completed turn.
    ///
    /// Durable adapters call this only after proving log sequence integrity.
    #[doc(hidden)]
    pub fn from_complete_log(logs: &[super::AgentLogEntry]) -> Option<Self> {
        Self::from_events(&title_events(logs))
    }

    fn from_events(events: &[TitleTranscriptEvent<'_>]) -> Option<Self> {
        let (turn, owner, assistant) = fold_title_turn(events)?;
        Some(Self::completed(turn, owner, assistant))
    }

    pub(crate) fn completed(
        turn_sequence: u64,
        owner_message: &str,
        assistant_message: &str,
    ) -> Self {
        Self {
            turn_sequence,
            owner_message: truncate_utf8_bytes(owner_message, AGENT_TITLE_INPUT_BYTES),
            assistant_message: truncate_utf8_bytes(assistant_message, AGENT_TITLE_INPUT_BYTES),
        }
    }

    pub fn turn_sequence(&self) -> u64 {
        self.turn_sequence
    }

    pub fn owner_message(&self) -> &str {
        &self.owner_message
    }

    pub fn assistant_message(&self) -> &str {
        &self.assistant_message
    }
}

/// Keep the turn boundaries and complete messages of each log row, in order.
fn title_events(logs: &[super::AgentLogEntry]) -> Vec<TitleTranscriptEvent<'_>> {
    use super::AgentLogKind;
    logs.iter()
        .map(|entry| match &entry.kind {
            AgentLogKind::TurnStarted { turn_sequence, .. } => {
                TitleTranscriptEvent::Start(*turn_sequence)
            }
            AgentLogKind::OwnerMessage { content } => TitleTranscriptEvent::Owner(content),
            AgentLogKind::AgentMessage { content } => TitleTranscriptEvent::Assistant(content),
            AgentLogKind::TurnCompleted { turn_sequence } => {
                TitleTranscriptEvent::Complete(*turn_sequence)
            }
            AgentLogKind::TurnFailed { .. } | AgentLogKind::TurnInterrupted { .. } => {
                TitleTranscriptEvent::Unsuccessful
            }
            _ => TitleTranscriptEvent::Other,
        })
        .collect()
}

impl fmt::Debug for AgentTitleTranscript {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentTitleTranscript")
            .field("turn_sequence", &self.turn_sequence)
            .field(
                "owner_message",
                &format_args!("<redacted {} bytes>", self.owner_message.len()),
            )
            .field(
                "assistant_message",
                &format_args!("<redacted {} bytes>", self.assistant_message.len()),
            )
            .finish()
    }
}

/// Private inputs passed to the narrow runtime-facing generator.
#[derive(Clone)]
pub struct AgentTitleGenerationRequest {
    turn_sequence: u64,
    model: String,
    owner_message: String,
    assistant_message: String,
    bearer: String,
}

impl AgentTitleGenerationRequest {
    pub(crate) fn new(
        context: &AgentTitleGenerationContext,
        transcript: &AgentTitleTranscript,
    ) -> Self {
        Self {
            turn_sequence: transcript.turn_sequence(),
            model: context.model.clone(),
            owner_message: truncate_utf8_bytes(transcript.owner_message(), AGENT_TITLE_INPUT_BYTES),
            assistant_message: truncate_utf8_bytes(
                transcript.assistant_message(),
                AGENT_TITLE_INPUT_BYTES,
            ),
            bearer: context.bearer.clone(),
        }
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn turn_sequence(&self) -> u64 {
        self.turn_sequence
    }

    pub const fn system_prompt(&self) -> &'static str {
        AGENT_TITLE_SYSTEM_PROMPT
    }

    pub fn owner_message(&self) -> &str {
        &self.owner_message
    }

    pub fn assistant_message(&self) -> &str {
        &self.assistant_message
    }

    pub fn bearer(&self) -> &str {
        &self.bearer
    }
}

impl fmt::Debug for AgentTitleGenerationRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentTitleGenerationRequest")
            .field("model", &self.model)
            .field(
                "owner_message",
                &format_args!("<redacted {} bytes>", self.owner_message.len()),
            )
            .field(
                "assistant_message",
                &format_args!("<redacted {} bytes>", self.assistant_message.len()),
            )
            .field(
                "bearer",
                &format_args!("<redacted {} bytes>", self.bearer.len()),
            )
            .finish()
    }
}

/// Untrusted text returned by a title generator, redacted until sanitization.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentTitleGenerationResponse(String);

impl AgentTitleGenerationResponse {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for AgentTitleGenerationResponse {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AgentTitleGenerationResponse(<redacted>)")
    }
}

/// Content-free runtime failure suitable for logs and retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("agent title generation failed")]
pub struct AgentTitleGenerationError {
    permanent: bool,
    budget: Option<crate::budget::BudgetError>,
}

impl AgentTitleGenerationError {
    pub const fn unavailable() -> Self {
        Self {
            permanent: false,
            budget: None,
        }
    }
    pub const fn permanent() -> Self {
        Self {
            permanent: true,
            budget: None,
        }
    }
    pub const fn is_permanent(self) -> bool {
        self.permanent
    }
    pub const fn budget(reason: crate::budget::BudgetError) -> Self {
        Self {
            permanent: false,
            budget: Some(reason),
        }
    }
    pub const fn budget_error(self) -> Option<crate::budget::BudgetError> {
        self.budget
    }
}

/// Deployment model call made only while the caller owns generation authority.
#[async_trait]
pub trait AgentTitleGenerator: Send + Sync {
    /// Refuse custody unless the adapter implements a preparation boundary that
    /// cannot send. Legacy generators remain usable only before the reader floor.
    async fn prepare(
        &self,
        _request: AgentTitleGenerationRequest,
    ) -> Result<Box<dyn super::PreparedAgentTitle>, AgentTitleGenerationError> {
        Err(AgentTitleGenerationError::unavailable())
    }

    async fn generate(
        &self,
        request: AgentTitleGenerationRequest,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError>;
}

pub(crate) fn truncate_utf8_bytes(value: &str, limit: usize) -> String {
    if value.len() <= limit {
        return value.to_owned();
    }
    let mut end = limit;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
