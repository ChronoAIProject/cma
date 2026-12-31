//! Response-specific reads retain the stream's nonrenewing release authority.
use super::{visibility::ResponseLogView, *};
use crate::dependency_diagnostics::response_integrity::Branch;
use crate::sandbox::{
    agent_io::CommandOutputBinding,
    store::{AgentResponseCapture, AgentResponseLogWindow},
    AgentLogKind,
};
use cma_conversation_domain::read_custody::{extends_kept_window, valid_unbound_response};
use cma_conversation_domain::response_source::{
    response_ends, response_source_is_current, valid_response_row, valid_response_start,
};

#[path = "response_indexed.rs"]
pub mod indexed;

/// A supported indexed result never falls back, even when its projection
/// requires pagination. Legacy snapshots retain complete source validation.
pub enum AgentResponseObservation<T> {
    Indexed(T),
    Legacy(AgentEventStreamSnapshot),
}

pub enum AgentResponseObservationError {
    Authorization(AgentReadError),
    Source(AgentReadError),
    Release(AgentReadError),
    SourceAndRelease {
        source: AgentReadError,
        release: AgentReadError,
    },
}

impl AgentResponseObservationError {
    fn public_error(self) -> AgentReadError {
        match self {
            Self::Authorization(error) | Self::Source(error) | Self::Release(error) => error,
            Self::SourceAndRelease { release, .. } => release,
        }
    }

    fn fence<T>(
        source: Result<T, AgentReadError>,
        release: Result<(), AgentReadError>,
    ) -> Result<T, Self> {
        match (source, release) {
            (source, Ok(())) => source.map_err(Self::Source),
            (Ok(_), Err(error)) => Err(Self::Release(error)),
            (Err(source), Err(release)) => Err(Self::SourceAndRelease { source, release }),
        }
    }
}

impl AgentReadService {
    pub fn with_response_logs(
        self: &Arc<Self>,
        response_logs: Option<Arc<dyn super::super::store::AgentResponseLogStore>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            observation: self.observation.clone(),
            store: self.store.clone(),
            sessions: self.sessions.clone(),
            resources: self.resources.clone(),
            access: self.access.clone(),
            response_logs,
        })
    }

    /// The command service supplies its already-authorized immutable turn
    /// binding. A bounded window is a complete input for the existing response
    /// projection, never a truncated substitute for complete output.
    pub async fn response_event_stream_snapshot(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn_sequence: Option<u64>,
    ) -> Result<AgentEventStreamSnapshot, AgentReadError> {
        // An unbound response has no output turn. Its public projection only
        // needs the current Agent identity/model and the command receipt;
        // scanning the response source here adds Mongo work without adding
        // evidence. Keep the same current snapshot and release fence used by
        // every other response observation.
        if turn_sequence.is_none() {
            return self
                .read_unbound_response_snapshot(authorization)
                .await
                .map_err(AgentResponseObservationError::public_error);
        }
        if self.response_logs.is_none() {
            return self.event_stream_snapshot(authorization).await;
        }
        let result = authorization
            .bounded(async {
                let snapshot = self.current_event_stream_snapshot(authorization).await?;
                let agent = snapshot
                    .lineage
                    .agent
                    .ok_or_else(|| corrupt("authorized response has no Agent"))?;
                self.read_response_window(&agent, turn_sequence, authorization.resource().2, false)
                    .await
            })
            .await;
        // Also fence dependency errors and fallback decisions before releasing
        // anything; a failed private read cannot extend expired authority.
        self.validate_event_stream(authorization).await?;
        match result? {
            Some(snapshot) => Ok(snapshot),
            None => self.event_stream_snapshot(authorization).await,
        }
    }

    pub async fn read_unbound_response_snapshot(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<AgentEventStreamSnapshot, AgentResponseObservationError> {
        authorization
            .bounded(async {
                let snapshot = self.current_event_stream_snapshot(authorization).await?;
                let result = snapshot
                    .lineage
                    .agent
                    .ok_or_else(|| corrupt("authorized response has no Agent"))
                    .map(|agent| AgentEventStreamSnapshot {
                        source_generation: None,
                        model: agent.selected_model(),
                        id: agent.id,
                        created_at: agent.created_at,
                        initial_model: agent.profile.content.model,
                        runtime_generation: agent.conversation.runtime_generation,
                        active_turn: agent.conversation.active_turn,
                        head: agent.conversation.last_seq,
                        history: vec![],
                    });
                let release = self.validate_event_stream(authorization).await;
                Ok(AgentResponseObservationError::fence(result, release))
            })
            .await
            .map_err(AgentResponseObservationError::Authorization)?
    }

    /// Select one command-bound source under a single nonrenewing IO budget.
    /// The final authority check also gates private source/projection errors.
    pub async fn with_response_observation<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: u64,
        operation: F,
    ) -> Result<AgentResponseObservation<T>, AgentReadError>
    where
        F: Send
            + for<'a, 'b> FnOnce(
                &'a mut indexed::AgentOutputObservation<'b>,
            ) -> indexed::OutputReadFuture<'a, T>,
    {
        self.read_response_observation(authorization, turn, None, None, operation)
            .await
            .map_err(AgentResponseObservationError::public_error)
    }

    pub async fn read_response_observation<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: u64,
        operation_key: Option<[u8; 32]>,
        binding: Option<&CommandOutputBinding>,
        operation: F,
    ) -> Result<AgentResponseObservation<T>, AgentResponseObservationError>
    where
        F: Send
            + for<'a, 'b> FnOnce(
                &'a mut indexed::AgentOutputObservation<'b>,
            ) -> indexed::OutputReadFuture<'a, T>,
    {
        self.read_response_capture(
            authorization,
            turn,
            indexed::OutputCapture::Exact(operation_key),
            binding,
            operation,
        )
        .await
    }

    pub async fn read_response_stream_page<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: u64,
        operation_key: [u8; 32],
        opening: bool,
        binding: Option<&CommandOutputBinding>,
        operation: F,
    ) -> Result<AgentResponseObservation<T>, AgentResponseObservationError>
    where
        F: Send
            + for<'a, 'b> FnOnce(
                &'a mut indexed::AgentOutputObservation<'b>,
            ) -> indexed::OutputReadFuture<'a, T>,
    {
        self.read_response_capture(
            authorization,
            turn,
            indexed::OutputCapture::Live {
                key: operation_key,
                opening,
            },
            binding,
            operation,
        )
        .await
    }

    async fn read_response_capture<T: Send, F>(
        &self,
        authorization: &AgentEventStreamAuthorization,
        turn: u64,
        capture: indexed::OutputCapture,
        binding: Option<&CommandOutputBinding>,
        operation: F,
    ) -> Result<AgentResponseObservation<T>, AgentResponseObservationError>
    where
        F: Send
            + for<'a, 'b> FnOnce(
                &'a mut indexed::AgentOutputObservation<'b>,
            ) -> indexed::OutputReadFuture<'a, T>,
    {
        authorization
            .bounded(async {
                let current = self.current_event_stream_snapshot(authorization).await?;
                let agent = current
                    .lineage
                    .agent
                    .ok_or_else(|| corrupt("authorized response has no Agent"))?;
                let result = async {
                    let personal = authorization.is_personal_owner();
                    let view = if binding.is_some() {
                        authorization.bound_response_view()
                    } else {
                        ResponseLogView::from_personal(personal)
                    };
                    if let Some(result) = self
                        .read_output_observation(
                            &agent,
                            Some(turn),
                            view,
                            capture,
                            binding,
                            operation,
                        )
                        .await?
                    {
                        return Ok(AgentResponseObservation::Indexed(result));
                    }
                    if let Some(binding) = binding {
                        let snapshot = self
                            .read_bound_response_window(
                                agent,
                                binding,
                                view,
                                capture.allows_advance(),
                            )
                            .await?;
                        return Ok(AgentResponseObservation::Legacy(snapshot));
                    }
                    let snapshot = match self
                        .read_response_window(
                            &agent,
                            Some(turn),
                            personal,
                            capture.allows_advance(),
                        )
                        .await?
                    {
                        Some(snapshot) => snapshot,
                        None => self.complete_event_stream_snapshot(agent, personal).await?,
                    };
                    Ok(AgentResponseObservation::Legacy(snapshot))
                }
                .await;
                let release = self
                    .current_event_stream_snapshot(authorization)
                    .await
                    .map(|_| ());
                Ok(AgentResponseObservationError::fence(result, release))
            })
            .await
            .map_err(AgentResponseObservationError::Authorization)?
    }

    async fn read_bound_response_window(
        &self,
        mut agent: Agent,
        binding: &CommandOutputBinding,
        view: ResponseLogView,
        allow_advance: bool,
    ) -> Result<AgentEventStreamSnapshot, AgentReadError> {
        if let Some(store) = &self.response_logs {
            let capture = store
                .agent_bound_response_window(&agent, binding, allow_advance)
                .await
                .inspect_err(|_| Branch::LegacyWindow.record())
                .map_err(capture_open_error)?;
            if let Some(captured) = capture.advanced {
                agent = captured;
            }
            if let Some(window) = capture.source {
                return project_window(&agent, Some(binding.turn_sequence), window, view);
            }
        }
        // The entire fallback prefix must come from one capture. A paged
        // compatibility fold could otherwise stitch together repaired rows.
        let entries = self
            .store
            .agent_bound_log_prefix(&agent, binding)
            .await
            .inspect_err(|_| Branch::LegacyPrefix.record())
            .map_err(log_store_error)?;
        Self::project_complete_snapshot(agent, entries, view)
    }

    async fn read_response_window(
        &self,
        agent: &Agent,
        turn_sequence: Option<u64>,
        personal: bool,
        allow_advance: bool,
    ) -> Result<Option<AgentEventStreamSnapshot>, AgentReadError> {
        let Some(reader) = &self.response_logs else {
            return Ok(None);
        };
        let flight = match &self.observation {
            Some(service) => service
                .output_flight(agent, turn_sequence, false)
                .await
                .map_err(log_store_error)?,
            None => None,
        };
        if let Some(window) = flight
            .as_ref()
            .and_then(|flight| flight.get::<AgentResponseLogWindow>(b"window"))
        {
            let mut snapshot = project_window(
                agent,
                turn_sequence,
                (*window).clone(),
                ResponseLogView::from_personal(personal),
            )?;
            snapshot.source_generation = flight.as_ref().map(|flight| flight.identity());
            return Ok(Some(snapshot));
        }
        let previous = flight.as_ref().and_then(|flight| flight.previous_window());
        let kept = previous.as_ref().map(|window| window.through);
        let extends = extends_kept_window(kept, agent.conversation.last_seq);
        let suffix = match previous.as_ref().filter(|_| extends) {
            Some(previous) => if allow_advance {
                reader.agent_response_suffix_capture(agent, previous).await
            } else {
                reader
                    .agent_response_log_suffix(agent, previous)
                    .await
                    .map(|window| window.map(AgentResponseCapture::exact))
            }
            .map_err(capture_open_error)?,
            _ => None,
        };
        let capture = match suffix {
            Some(capture) => capture.map(Some),
            None => if allow_advance {
                reader
                    .agent_response_log_capture(agent, turn_sequence)
                    .await
            } else {
                reader
                    .agent_response_log_window(agent, turn_sequence)
                    .await
                    .map(AgentResponseCapture::exact)
            }
            .map_err(capture_open_error)?,
        };
        let Some(window) = capture.source else {
            return match capture.advanced {
                Some(captured) => self
                    .complete_event_stream_snapshot(captured, personal)
                    .await
                    .map(Some),
                None => Ok(None),
            };
        };
        if let Some(captured) = capture.advanced.as_ref() {
            return project_window(
                captured,
                turn_sequence,
                window,
                ResponseLogView::from_personal(personal),
            )
            .map(Some);
        }
        let mut snapshot = project_window(
            agent,
            turn_sequence,
            window.clone(),
            ResponseLogView::from_personal(personal),
        )?;
        snapshot.source_generation = flight.as_ref().map(|flight| flight.identity());
        if let Some(flight) = &flight {
            flight.remember_window(window.clone());
            flight.insert(b"window", window);
        }
        Ok(Some(snapshot))
    }
}

fn project_window(
    agent: &Agent,
    turn: Option<u64>,
    window: AgentResponseLogWindow,
    view: ResponseLogView,
) -> Result<AgentEventStreamSnapshot, AgentReadError> {
    if !response_source_is_current(
        turn,
        window.turn_sequence,
        window.through,
        agent.conversation.last_seq,
    ) {
        return Err(corrupt("response source does not match its captured head"));
    }
    if !valid_unbound_response(turn.is_some(), window.entries.len()) {
        return Err(corrupt("unbound response unexpectedly contains a turn"));
    }
    if let Some(turn) = turn {
        let first = window.entries.first().map(|entry| {
            let starts = matches!(&entry.kind, AgentLogKind::TurnStarted {
                    turn_sequence, model: Some(_), ..
                } if *turn_sequence == turn);
            (entry.seq, starts)
        });
        if !valid_response_start(turn, first, window.entries.len()) {
            return Err(corrupt("response turn lacks its retained model fence"));
        }
        for (offset, entry) in window.entries.iter().enumerate() {
            if !valid_response_row(
                turn,
                offset as u64,
                entry.seq,
                window.through,
                entry.agent_id == agent.id,
            ) {
                return Err(corrupt("response source interval is not consecutive"));
            }
        }
        let last = window.entries.last().expect("turn fence is present");
        let starts = matches!(last.kind,
                AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == last.seq);
        if !response_ends(turn, last.seq, window.through, starts) {
            return Err(corrupt("response window has no complete turn boundary"));
        }
    }
    Ok(AgentEventStreamSnapshot {
        source_generation: None,
        id: agent.id.clone(),
        created_at: agent.created_at.clone(),
        model: agent.selected_model(),
        initial_model: agent.profile.content.model.clone(),
        runtime_generation: agent.conversation.runtime_generation,
        active_turn: agent.conversation.active_turn,
        head: window.through,
        history: window
            .entries
            .into_iter()
            .map(|entry| AgentVisibleLogEntry::from_response_entry(entry, view))
            .collect(),
    })
}
