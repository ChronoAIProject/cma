//! Read-only visibility of acknowledged text retained outside the event log.
use super::*;
use crate::sandbox::agent_io::CommandOutputBinding;
use crate::sandbox::store::{AgentMessageCheckpoint, AGENT_LOG_CAPACITY_FAILURE};
use crate::sandbox::{AgentLogKind, AgentStatus};
use cma_conversation_domain::live_fragment_text::live_fragment_suffix;
use cma_conversation_domain::read_evidence::{
    evidence_window, full_log_failure_step, remaining_read_budget, valid_read_row,
    valid_retained_prefix, FullLogRow, FullLogStep,
};
use cma_conversation_domain::semantic_output::bounded_prefix;
use cma_conversation_domain::transcript_records::is_private_prefix_notice;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const RETAINED_OUTPUT_CHUNK_BYTES: usize = 512 * 1024;

/// How many rows after the retained text may lead to its failure.
const FULL_LOG_FAILURE_ROWS: u64 = 64;

/// Derived from the existing atomic private-prefix settlement, never authority.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRetainedOutputAvailability {
    pub available: bool,
}
impl AgentRetainedOutputAvailability {
    /// Only this exact server-owned notice proves a private prefix. The capacity
    /// class also covers failures whose entire prefix is already public.
    pub fn from_failure(failure: &crate::sandbox::TypedFailure) -> Option<Self> {
        is_private_prefix_notice(&failure.class, &failure.detail)
            .then_some(Self { available: true })
    }

    pub fn from_outcome(outcome: &crate::sandbox::AgentTurnOutcome) -> Option<Self> {
        match outcome {
            crate::sandbox::AgentTurnOutcome::Failed { failure, .. } => Self::from_failure(failure),
            _ => None,
        }
    }
}

/// An immutable partial message, never a new event or a completed answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRetainedOutput {
    pub id: String,
    pub agent_id: AgentId,
    pub turn_sequence: u64,
    pub checkpoint_sequence: u64,
    pub failure_sequence: u64,
    pub failed_at: String,
    pub byte_length: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRetainedOutputPage {
    pub output: Option<AgentRetainedOutput>,
    pub offset: usize,
    pub content: String,
    pub next: Option<String>,
}

impl AgentReadService {
    pub async fn retained_output(
        &self,
        caller: &Caller,
        id: &AgentId,
        cursor: Option<&str>,
    ) -> Result<AgentRetainedOutputPage, AgentReadError> {
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            let (lineage, held) = self
                .owner_projection_authority(caller, id, crate::RuntimeCapability::Conversation)
                .await?;
            let result = self
                .read_retained_output(&lineage.agent, None, cursor, None)
                .await;
            self.finish_owner_projection(
                caller,
                id,
                &lineage,
                held,
                crate::RuntimeCapability::Conversation,
            )
            .await?;
            result
        })
        .await
        .map_err(|_| AgentReadError::Unavailable("retained output read timed out".into()))?
    }

    /// Each chunk uses current history authority and a release fence, including
    /// errors. The optional turn restricts a caller's already-authorized binding.
    pub async fn retained_output_for_stream(
        &self,
        authority: &AgentEventStreamAuthorization,
        turn: Option<u64>,
        cursor: Option<&str>,
    ) -> Result<AgentRetainedOutputPage, AgentReadError> {
        self.read_retained_output_for_stream(authority, turn, cursor, None)
            .await
    }

    pub async fn bound_retained_output_for_stream(
        &self,
        authority: &AgentEventStreamAuthorization,
        binding: &CommandOutputBinding,
        cursor: Option<&str>,
    ) -> Result<AgentRetainedOutputPage, AgentReadError> {
        self.read_retained_output_for_stream(
            authority,
            Some(binding.turn_sequence),
            cursor,
            Some(binding),
        )
        .await
    }

    async fn read_retained_output_for_stream(
        &self,
        authority: &AgentEventStreamAuthorization,
        turn: Option<u64>,
        cursor: Option<&str>,
        binding: Option<&CommandOutputBinding>,
    ) -> Result<AgentRetainedOutputPage, AgentReadError> {
        let result = authority
            .bounded(async {
                let agent = self
                    .current_event_stream_snapshot(authority)
                    .await?
                    .lineage
                    .agent
                    .ok_or(AgentReadError::NotFound)?;
                require_granted(&agent, crate::RuntimeCapability::Conversation)?;
                self.read_retained_output(&agent, turn, cursor, binding)
                    .await
            })
            .await;
        self.validate_event_stream(authority).await?;
        result
    }

    async fn read_retained_output(
        &self,
        agent: &Agent,
        turn: Option<u64>,
        cursor: Option<&str>,
        binding: Option<&CommandOutputBinding>,
    ) -> Result<AgentRetainedOutputPage, AgentReadError> {
        let (prefix, captured) = if let Some(binding) = binding {
            let Some(capture) = self
                .store
                .agent_bound_retained_output(agent, binding)
                .await
                .map_err(log_store_error)?
            else {
                return absent(cursor);
            };
            (capture.checkpoint, Some(capture.evidence))
        } else {
            let Some(prefix) = self
                .store
                .retained_agent_output(agent)
                .await
                .map_err(store_error)?
            else {
                return absent(cursor);
            };
            (prefix, None)
        };
        prefix.validate().map_err(store_error)?;
        let original_turn = prefix
            .active_turn
            .ok_or_else(|| corrupt("retained output has no turn"))?;
        let foreign = prefix
            .outcome
            .appended
            .iter()
            .any(|entry| entry.agent_id != agent.id);
        if !valid_retained_prefix(
            prefix.assembly.content.is_empty(),
            prefix.outcome.turn_closed,
            foreign,
            original_turn,
            prefix.after_seq,
            agent.conversation.last_seq,
        ) {
            return Err(corrupt(
                "retained output checkpoint does not match its Agent",
            ));
        }
        if turn.is_some_and(|turn| turn != original_turn) {
            return absent(cursor);
        }
        let mut budget = 8 * 1024 * 1024;
        let start = self
            .retained_entry(agent, original_turn, &mut budget, captured.as_deref())
            .await?;
        if !matches!(start.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == original_turn)
        {
            return Err(corrupt("retained output turn evidence is missing"));
        }
        // Capacity settlement appends only bounded usage/first-input facts,
        // then the original failure and its status transition. Do not use the
        // current failure: subsequent recovery may have changed it.
        let mut failure = None;
        let head = agent.conversation.last_seq;
        let (last, _) = evidence_window(prefix.after_seq, head, FULL_LOG_FAILURE_ROWS);
        for sequence in prefix.after_seq + 1..=last {
            let entry = self
                .retained_entry(agent, sequence, &mut budget, captured.as_deref())
                .await?;
            let row = match &entry.kind {
                AgentLogKind::Usage { .. }
                | AgentLogKind::UsageUpdated { .. }
                | AgentLogKind::FirstMessageChanged { .. } => FullLogRow::Fact,
                AgentLogKind::TurnFailed {
                    turn_sequence,
                    failure: reason,
                } if reason.class == AGENT_LOG_CAPACITY_FAILURE => FullLogRow::CapacityFailure {
                    turn: *turn_sequence,
                },
                AgentLogKind::StatusChanged {
                    from: AgentStatus::Working | AgentStatus::WaitingApproval,
                    to: AgentStatus::Failed,
                } => FullLogRow::AgentFailed {
                    same_time: failure
                        .as_ref()
                        .is_some_and(|(_, at)| at == &entry.appended_at),
                },
                _ => FullLogRow::Other,
            };
            let found = failure.as_ref().map(|(sequence, _)| *sequence);
            match full_log_failure_step(found, original_turn, sequence, row) {
                FullLogStep::Continue => {}
                FullLogStep::Failed => failure = Some((sequence, entry.appended_at)),
                FullLogStep::Settled {
                    failure: failure_sequence,
                } => {
                    let output = AgentRetainedOutput {
                        id: identity(agent, &prefix)?,
                        agent_id: agent.id.clone(),
                        turn_sequence: original_turn,
                        checkpoint_sequence: prefix.after_seq,
                        failure_sequence,
                        failed_at: entry.appended_at,
                        byte_length: prefix.assembly.content.len(),
                    };
                    return chunk(output, &prefix.assembly.content, cursor);
                }
                FullLogStep::Invalid => {
                    return Err(corrupt(
                        "retained output capacity failure evidence is invalid",
                    ))
                }
            }
        }
        Err(corrupt(
            "retained output capacity failure evidence is missing",
        ))
    }

    async fn retained_entry(
        &self,
        agent: &Agent,
        sequence: u64,
        budget: &mut usize,
        captured: Option<&[AgentLogEntry]>,
    ) -> Result<AgentLogEntry, AgentReadError> {
        let entry = match captured {
            Some(rows) => rows.iter().find(|row| row.seq == sequence).cloned(),
            None => self
                .store
                .agent_log_entry(&agent.id, sequence)
                .await
                .map_err(log_store_error)?,
        }
        .ok_or_else(|| corrupt("retained output evidence contains a gap"))?;
        let same_agent = entry.agent_id == agent.id;
        let dated = crate::seconds_from_rfc3339(&entry.appended_at).is_some();
        if !valid_read_row(sequence, entry.seq, same_agent, dated) {
            return Err(corrupt("retained output evidence identity is invalid"));
        }
        let size = serde_json::to_vec(&entry)
            .map_err(|_| corrupt("invalid retained output evidence"))?
            .len();
        *budget = remaining_read_budget(*budget, size)
            .ok_or_else(|| corrupt("retained output evidence exceeds its byte bound"))?;
        Ok(entry)
    }
}

fn absent(cursor: Option<&str>) -> Result<AgentRetainedOutputPage, AgentReadError> {
    if cursor.is_some() {
        Err(AgentReadError::InvalidPage)
    } else {
        Ok(AgentRetainedOutputPage::default())
    }
}

fn identity(agent: &Agent, prefix: &AgentMessageCheckpoint) -> Result<String, AgentReadError> {
    // Hash all checkpoint fields without exposing private runtime identities or
    // receipt metadata. This is an immutable coordinate, never authorization.
    let bytes = serde_json::to_vec(&(&agent.id, &agent.created_at, prefix))
        .map_err(|_| corrupt("invalid retained output checkpoint"))?;
    Ok(format!("retained_{:x}", Sha256::digest(bytes)))
}

fn chunk(
    output: AgentRetainedOutput,
    content: &str,
    cursor: Option<&str>,
) -> Result<AgentRetainedOutputPage, AgentReadError> {
    let offset = match cursor {
        None => 0,
        Some(cursor) => {
            let (id, offset) = cursor.split_once(':').ok_or(AgentReadError::InvalidPage)?;
            if id != output.id {
                return Err(AgentReadError::InvalidPage);
            }
            offset
                .parse::<usize>()
                .map_err(|_| AgentReadError::InvalidPage)?
        }
    };
    let rest = live_fragment_suffix(content, offset)
        .filter(|rest| !rest.is_empty())
        .ok_or(AgentReadError::InvalidPage)?;
    let text = bounded_prefix(rest, RETAINED_OUTPUT_CHUNK_BYTES);
    let end = offset + text.len();
    Ok(AgentRetainedOutputPage {
        next: (end < content.len()).then(|| format!("{}:{end}", output.id)),
        output: Some(output),
        offset,
        content: text.into(),
    })
}
