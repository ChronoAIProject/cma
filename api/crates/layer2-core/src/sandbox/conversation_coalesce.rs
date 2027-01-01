//! Bounded, process-local receipt state; durable checkpoint version 1 stays unchanged.
use std::time::Duration;

use cma_conversation_domain::output_coalesce_policy::{
    admits_output_coalesce_policy, quiet_output_has_room,
};

use layer3_adapter::{ConversationUpdate, RuntimeOutputSource, SessionUpdate, ToolCallId};
use tokio::time::Instant;

use crate::sandbox::{AgentConversationError, AgentMessageAssembly};
use crate::AgentId;

/// Immutable rollout policy injected by the application, never read from the environment here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentOutputCoalescePolicy {
    pub(super) max_age: Duration,
    pub(super) max_frames: usize,
}

impl AgentOutputCoalescePolicy {
    // formal: core — Admit only the checked duration and frame limits, and keep the exact accepted values. | cma_conversation_domain::output_coalesce_policy::admits_output_coalesce_policy
    pub fn new(max_age: Duration, max_frames: usize) -> Result<Self, AgentConversationError> {
        // Keep pending receipt metadata below 1 MiB, far below the runtime journal limits.
        if !admits_output_coalesce_policy(max_age.as_nanos(), max_frames) {
            return Err(AgentConversationError::InvalidState(
                "quiet output bounds require 1..=1000 milliseconds and 1..=128 frames",
            ));
        }
        Ok(Self {
            max_age,
            max_frames,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuietOutputBuffer {
    pub sources: Vec<RuntimeOutputSource>,
    pub agent_id: AgentId,
    pub generation: u64,
    pub deadline: Instant,
    max_frames: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputState {
    buffer: Option<QuietOutputBuffer>,
    committed_at: Option<Instant>,
}

fn progress(update: &ConversationUpdate) -> Option<(&ToolCallId, &RuntimeOutputSource)> {
    let delivery = update.delivery();
    let ConversationUpdate::Said(SessionUpdate::ToolCallUpdate(tool)) = delivery.effect? else {
        return None;
    };
    let fields = &tool.fields;
    (fields.status.is_none()
        && fields.title.is_none()
        && fields.content.is_none()
        && fields.raw_output.is_none()
        && fields.raw_input.is_none())
    .then_some((&tool.tool_call_id, &delivery.receipt?.source))
}

impl AgentMessageAssembly {
    /// Only fold a progress receipt when a queued successor carries the same
    /// prompt evidence. The caller must record that successor before any ACK.
    pub fn retain_queued_progress(
        &mut self,
        generation: u64,
        update: &ConversationUpdate,
        following: &ConversationUpdate,
    ) -> bool {
        if self.pending_update.is_some() || !self.content.is_empty() {
            return false;
        }
        let Some(buffer) = self
            .output_state
            .as_mut()
            .and_then(|state| state.buffer.as_mut())
        else {
            return false;
        };
        let (Some((call, source)), Some((next_call, next))) =
            (progress(update), progress(following))
        else {
            return false;
        };
        let contiguous = |a: &RuntimeOutputSource, b: &RuntimeOutputSource| {
            b.native_conversation_id == a.native_conversation_id
                && b.stream_id == a.stream_id
                && a.cursor.checked_add(1) == Some(b.cursor)
                && b.payload_sha256.len() == 64
                && b.payload_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit())
        };
        if generation != buffer.generation
            || Instant::now() >= buffer.deadline
            || !quiet_output_has_room(buffer.sources.len(), buffer.max_frames)
            || call != next_call
            || !buffer
                .sources
                .last()
                .is_some_and(|previous| contiguous(previous, source))
            || !contiguous(source, next)
        {
            return false;
        }
        buffer.sources.push(source.clone());
        true
    }

    pub fn output_flush_deadline(&self) -> Option<Instant> {
        self.output_state
            .as_ref()?
            .buffer
            .as_ref()
            .map(|buffer| buffer.deadline)
    }

    pub fn buffered_output(&self) -> Option<&RuntimeOutputSource> {
        self.output_state.as_ref()?.buffer.as_ref()?.sources.last()
    }

    #[cfg(test)]
    pub(crate) fn quiet_buffer(&self) -> &QuietOutputBuffer {
        self.output_state.as_ref().unwrap().buffer.as_ref().unwrap()
    }

    pub(super) fn retain_quiet(
        &mut self,
        previous: &mut Self,
        agent_id: &AgentId,
        source: &RuntimeOutputSource,
        generation: u64,
        policy: AgentOutputCoalescePolicy,
    ) -> bool {
        let now = Instant::now();
        let state = previous.output_state.as_deref();
        let committed_at = state.and_then(|state| state.committed_at);
        let buffer = state.and_then(|state| state.buffer.as_ref());
        // An idle gap does not reset the time since the last durable cursor.
        let deadline = buffer.map_or_else(
            || committed_at.unwrap_or(now) + policy.max_age,
            |buffer| buffer.deadline,
        );
        let frames = buffer.map_or(0, |buffer| buffer.sources.len());
        if !quiet_output_has_room(frames, policy.max_frames) || now >= deadline {
            return false;
        }
        let mut state = previous.output_state.take().unwrap_or_else(|| {
            Box::new(OutputState {
                buffer: None,
                committed_at,
            })
        });
        let buffer = state.buffer.get_or_insert_with(|| QuietOutputBuffer {
            sources: Vec::new(),
            agent_id: agent_id.clone(),
            generation,
            deadline,
            max_frames: policy.max_frames,
        });
        buffer.sources.push(source.clone());
        self.output_state = Some(state);
        true
    }

    // Empty receipts have no effect to fold, publish or ACK. Validate the
    // contiguous prefix locally and re-read the Agent at the durable boundary.
    pub(super) fn extend_quiet(
        &mut self,
        id: &AgentId,
        generation: u64,
        source: &RuntimeOutputSource,
        policy: AgentOutputCoalescePolicy,
    ) -> bool {
        let Some(buffer) = self
            .output_state
            .as_deref_mut()
            .and_then(|state| state.buffer.as_mut())
        else {
            return false;
        };
        if buffer.agent_id != *id
            || buffer.generation != generation
            || !quiet_output_has_room(buffer.sources.len(), policy.max_frames)
            || Instant::now() >= buffer.deadline
        {
            return false;
        }
        let last = buffer.sources.last().expect("quiet buffers are nonempty");
        if !matches!(
            super::output::output_position_replayed(
                source,
                Some(&last.native_conversation_id),
                Some(last),
                || false
            ),
            Ok(false)
        ) {
            return false;
        }
        buffer.sources.push(source.clone());
        true
    }

    pub(super) fn durable_copy(&self) -> Self {
        let mut durable = self.clone();
        durable.output_state = None;
        durable.pending_update = None;
        durable
    }
}

pub(super) enum RecordInput<'a> {
    Update(&'a layer3_adapter::ConversationUpdate, bool),
    Flush(&'a RuntimeOutputSource),
}

impl RecordInput<'_> {
    pub fn parts(
        &self,
    ) -> (
        Option<&RuntimeOutputSource>,
        Option<&layer3_adapter::ConversationUpdate>,
    ) {
        match self {
            Self::Update(update, _) => super::output::update_parts(update),
            Self::Flush(source) => (Some(source), None),
        }
    }
    pub fn coalesce(&self) -> bool {
        matches!(self, Self::Update(_, true))
    }
    pub fn flush(&self) -> bool {
        matches!(self, Self::Flush(_))
    }
}

/// A buffered replay is distinct from a durable replay and never authorizes ACK.
pub(super) fn replay_state(
    source: &RuntimeOutputSource,
    current: &crate::sandbox::Agent,
    previous: Option<&crate::sandbox::store::AgentMessageCheckpoint>,
    assembly: &AgentMessageAssembly,
    reopen: bool,
) -> Result<(bool, bool), AgentConversationError> {
    let durable = previous
        .filter(|checkpoint| {
            checkpoint.native_conversation_id == source.native_conversation_id
                && Some(checkpoint.runtime_generation) == current.conversation.runtime_generation
        })
        .and_then(|checkpoint| checkpoint.output.as_ref());
    let Some(buffer) = assembly
        .output_state
        .as_ref()
        .and_then(|state| state.buffer.as_ref())
    else {
        return super::output::output_replayed(source, current, previous, reopen)
            .map(|replay| (replay, false));
    };
    if Some(buffer.generation) != current.conversation.runtime_generation {
        return Err(AgentConversationError::StaleGeneration);
    }
    if buffer
        .sources
        .iter()
        .any(|position| position.cursor == source.cursor && position != source)
    {
        return Err(AgentConversationError::Corrupt(
            "buffered output receipt hash conflict".into(),
        ));
    }
    if durable.is_some_and(|position| source.cursor <= position.cursor) {
        return super::output::output_replayed(source, current, previous, false)
            .map(|replay| (replay, false));
    }
    let last = buffer.sources.last().expect("quiet buffers are nonempty");
    let replay = super::output::output_position_replayed(
        source,
        current.conversation.conversation_id.as_deref(),
        Some(last),
        || false,
    )?;
    if replay && !buffer.sources.iter().any(|position| position == source) {
        return Err(AgentConversationError::Corrupt(
            "buffered output receipt hash conflict".into(),
        ));
    }
    Ok((false, replay))
}

pub(super) fn accepted(
    mut recovered: AgentMessageAssembly,
    previous: &mut AgentMessageAssembly,
    committed: Option<&RuntimeOutputSource>,
    enabled: bool,
) -> AgentMessageAssembly {
    // Replaying an older durable receipt must preserve newer uncommitted receipts.
    if previous.buffered_output().is_some_and(|last| {
        committed.is_some_and(|position| {
            position.stream_id == last.stream_id && position.cursor < last.cursor
        })
    }) {
        recovered.output_state = previous.output_state.take();
    } else {
        recovered.output_state = enabled.then(|| {
            Box::new(OutputState {
                buffer: None,
                committed_at: Some(Instant::now()),
            })
        });
    }
    recovered
}

#[cfg(test)]
#[path = "conversation_coalesce_tests.rs"]
mod tests;
