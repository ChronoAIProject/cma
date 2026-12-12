use super::{
    cursor, error::Error, parse, projection, shapes::DurableEvent, snapshot, AgentV2State,
};
use crate::stream_telemetry::{self, Kind, Poll};
use crate::AuthenticatedResourceCaller;
use axum::{
    extract::{Path, RawQuery, State},
    http::HeaderMap,
    response::{
        sse::{Event, KeepAlive},
        IntoResponse, Response, Sse,
    },
};
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_event_read_diagnostics as read_diagnostics,
        agent_io::{AgentEventKind, AgentMessageRole},
        AgentEventStreamAuthorization, AgentEventStreamHeader, AgentHeadSubscription,
        AgentLiveDelivery, AgentLiveInterruption, AgentLiveSubscription,
    },
    terminal_observation::{self, Correlation, Outcome, WaitMode},
    AgentId,
};
use std::{collections::VecDeque, convert::Infallible, time::Duration};
use uuid::Uuid;
#[path = "stream_diagnostics.rs"]
mod diagnostics;
#[cfg(test)]
#[path = "stream_reattach_tests.rs"]
mod reattach_tests;
#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod telemetry_tests;
#[path = "stream_terminal.rs"]
mod terminal;
#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

#[utoipa::path(get, path = "/api/v2/agents/{agent_id}/events", tag = "agent events v2",
    params(("agent_id" = String, Path), ("after_cursor" = Option<String>, Query),
    ("follow" = Option<bool>, Query), ("Last-Event-ID" = Option<String>, Header), ("Prefer" = Option<String>, Header)),
    responses((status = 200, body = String, content_type = "text/event-stream"),
    (status = 400, body = crate::rest::ProblemDocument), (status = 404, body = crate::rest::ProblemDocument),
    (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
pub(super) async fn read(
    State(state): State<AgentV2State>,
    auth: AuthenticatedResourceCaller,
    Path(id): Path<String>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
    authorized: Option<axum::Extension<AgentEventStreamAuthorization>>,
) -> Response {
    let authorized = authorized.map(|axum::Extension(value)| value);
    match open_request(state, auth, AgentId(id), raw, headers, authorized).await {
        Ok(open) => response(open),
        Err(error) => error.response(),
    }
}

#[cfg(test)]
async fn open(
    state: AgentV2State,
    auth: AuthenticatedResourceCaller,
    id: AgentId,
    raw: Option<String>,
    headers: HeaderMap,
) -> Result<Following, Error> {
    open_request(state, auth, id, raw, headers, None).await
}

async fn open_request(
    mut state: AgentV2State,
    auth: AuthenticatedResourceCaller,
    id: AgentId,
    raw: Option<String>,
    headers: HeaderMap,
    authorized: Option<AgentEventStreamAuthorization>,
) -> Result<Following, Error> {
    let (after, follow) = parse::tail(raw, &headers)?;
    let message_bindings = projection::message_bindings(&headers);
    let mut authorization = match authorized.filter(|held| held.matches_request(&auth.context, &id))
    {
        Some(held) => held,
        None => snapshot::authorize(&state, &auth, &id).await?,
    };
    let external = super::external_approval::Preference::new(
        projection::preference(&headers, super::external_approval::PREFERENCE),
        &state.external_review_origin,
        &authorization,
    );
    let mut observation = state.reads.observe_event_stream(&mut authorization)?;
    state.event_wake |= observation.is_some();
    // Subscription precedes the initial head observation, including its IO.
    let watching = if follow {
        match &state.updates {
            Some(updates) => updates.admit_live(&id).await.map_err(Error::Live)?,
            None => None,
        }
    } else {
        None
    };
    let heads = if follow && state.event_wake {
        state
            .updates
            .as_ref()
            .and_then(|updates| updates.subscribe_head(&id))
    } else {
        None
    };
    let fallback_due = tokio::time::Instant::now() + state.fallback_poll;
    let initial_owner = watching
        .as_ref()
        .and_then(AgentLiveSubscription::attached_owner);
    let mut durable_recovery = None;
    // Only the cursor is checked against this head. The first page and
    // every released frame have their own fresh authorization fence.
    let header = match state
        .reads
        .current_event_stream_header(&authorization)
        .await
    {
        Ok(header) => header,
        Err(error) => {
            let Some(permit) = crate::responses::v2::acquire_durable_recovery(
                &state.durable_recovery_slots,
                &mut authorization,
                observation.as_ref(),
                &error,
            ) else {
                return Err(error.into());
            };
            durable_recovery = Some(permit);
            observation = None;
            state
                .reads
                .current_event_stream_header(&authorization)
                .await?
        }
    };
    let drained_attachment = initial_owner.and_then(|owner| {
        let lane = watching.as_ref()?;
        (lane.is_empty() && lane.attached_owner().as_ref() == Some(&owner))
            .then(|| (owner, header.clone()))
    });
    let identity = cursor::incarnation(&header);
    let after = after
        .as_deref()
        .map(|value| cursor::parse_event(value, &identity, header.head))
        .transpose()?
        .unwrap_or(0);
    let mut open = Following {
        state,
        authorization,
        observation,
        durable_recovery,
        through: (!follow).then_some(header.head),
        header,
        identity,
        after,
        follow,
        message_bindings,
        live_timestamps: projection::live_timestamps(&headers),
        tool_output: projection::tool_output(&headers),
        tool_exit_codes: projection::tool_exit_codes(&headers),
        retained_output: projection::retained_output(&headers),
        external,
        pending: VecDeque::new(),
        deferred_live: VecDeque::new(),
        watching,
        interruption: None,
        drained_attachment,
        heads,
        fallback_due,
        needs_catchup: false,
        release_failed: false,
        held: None,
        committed_message: after,
        initial_gap: follow,
        discarded_fragments: 0,
        live_batch_needs_validation: false,
        wait_mode: WaitMode::Absent,
        release_attempt: None,
        ended: false,
    };
    Box::pin(open.fill()).await?;
    Ok(open)
}

#[derive(Clone)]
pub(super) struct Frame {
    pub event: Event,
    pub live: bool,
    pub fragment: Option<AgentLiveDelivery>,
    pub terminal: Option<(Correlation, Correlation)>,
}
pub(super) struct Following {
    pub state: AgentV2State,
    pub(super) authorization: AgentEventStreamAuthorization,
    pub(super) observation:
        Option<layer2_core::sandbox::agent_observation::AgentObservationSubscription>,
    durable_recovery: Option<tokio::sync::OwnedSemaphorePermit>,
    pub header: AgentEventStreamHeader,
    pub identity: String,
    pub after: u64,
    through: Option<u64>,
    pub follow: bool,
    message_bindings: bool,
    pub live_timestamps: bool,
    tool_output: bool,
    tool_exit_codes: bool,
    retained_output: bool,
    external: super::external_approval::Preference,
    pub pending: VecDeque<Frame>,
    pub(super) deferred_live: VecDeque<Frame>,
    pub watching: Option<AgentLiveSubscription>,
    pub(super) interruption: Option<AgentLiveInterruption>,
    pub(super) drained_attachment: Option<(OwnershipToken, AgentEventStreamHeader)>,
    pub held: Option<AgentLiveDelivery>,
    pub committed_message: u64,
    pub(super) initial_gap: bool,
    pub(super) discarded_fragments: u64,
    pub(super) live_batch_needs_validation: bool,
    pub(super) ended: bool,
    pub(super) heads: Option<AgentHeadSubscription>,
    pub(super) fallback_due: tokio::time::Instant,
    pub(super) needs_catchup: bool,
    release_failed: bool,
    pub(super) wait_mode: WaitMode,
    release_attempt: Option<uuid::Uuid>,
}

impl Following {
    pub(super) async fn fill(&mut self) -> Result<(), Error> {
        let window = projection::window(
            &self.state,
            &self.authorization,
            self.after,
            self.through,
            200,
            self.message_bindings,
        );
        let window = if self.durable_recovery.is_some() {
            layer2_core::sandbox::agent_observation::durable_read_scope(window).await?
        } else {
            window.await?
        };
        if cursor::incarnation(&window.header) != self.identity {
            return Err(Error::Incarnation);
        }
        let mut items = projection::items(
            &window,
            &self.identity,
            self.tool_output,
            self.retained_output,
            self.tool_exit_codes,
        )?;
        self.external.project(&mut items)?;
        self.header = window.header;
        for item in items {
            if matches!(
                item.kind,
                Some(AgentEventKind::Message {
                    role: AgentMessageRole::Assistant,
                    ..
                })
            ) {
                self.committed_message = item.sequence;
            }
            let id = item.cursor.clone();
            let sequence = item.sequence;
            let terminal = terminal_observation::active().and_then(|_| {
                let turn = match item.kind.as_ref()? {
                    AgentEventKind::TurnCompleted { turn_sequence }
                    | AgentEventKind::TurnFailed { turn_sequence, .. }
                    | AgentEventKind::TurnCancelled { turn_sequence } => *turn_sequence,
                    _ => return None,
                };
                let agent_id = self.header.id.as_str();
                Some((
                    Correlation::durable(agent_id, sequence),
                    Correlation::turn(agent_id, turn),
                ))
            });
            let durable = DurableEvent {
                agent_id: self.header.id.to_string(),
                incarnation: self.identity.clone(),
                item,
            };
            let body = serde_json::to_string(&durable).map_err(|_| Error::History)?;
            if body.len() > projection::MAX_BYTES {
                return Err(Error::History);
            }
            self.pending.push_back(Frame {
                event: Event::default().event("cma.agent.event").id(id).data(body),
                live: false,
                fragment: None,
                terminal,
            });
            self.after = sequence;
        }
        if self.after >= window.through && !self.follow {
            self.ended = true;
        }
        self.needs_catchup = false;
        self.queue_tail();
        Ok(())
    }

    pub(super) fn queue_tail(&mut self) {
        // Complete durable catch-up, even one still queued, precedes live data or gaps.
        if self.follow && self.after == self.header.head {
            if self.initial_gap {
                self.initial_gap = false;
                self.queue_gap(None, "reconnected");
            }
            self.revalidate_deferred_live();
            let recorded_loss = self.discarded_fragments > 0;
            if recorded_loss {
                let frames = std::mem::take(&mut self.discarded_fragments);
                self.queue_gap(Some(frames), "lagged");
            }
            if self.deferred_live.is_empty() {
                self.queue_live(recorded_loss);
            } else {
                self.pending.append(&mut self.deferred_live);
                self.live_batch_needs_validation =
                    self.pending.iter().any(|frame| frame.fragment.is_some());
            }
        }
    }

    async fn release(&mut self, frame: &Frame) -> bool {
        let started = frame.terminal.map(|_| tokio::time::Instant::now());
        if self.state.event_wake
            && self
                .authorization
                .revalidation_deadline()
                .is_some_and(|deadline| deadline <= tokio::time::Instant::now())
        {
            self.release_failed = true;
            self.trace_release(frame, Outcome::IdentityChanged, started);
            return false;
        }
        self.release_current(frame, started).await
    }

    async fn release_current(
        &mut self,
        frame: &Frame,
        started: Option<tokio::time::Instant>,
    ) -> bool {
        if frame.fragment.is_some() {
            if self
                .state
                .reads
                .validate_event_stream_standing(&self.authorization)
                .await
                .is_err()
            {
                self.release_failed = true;
                return false;
            }
            if !self.live_batch_needs_validation && self.observation.is_none() {
                return true;
            }
            self.live_batch_needs_validation = false;
            let current = if self.state.event_wake {
                self.state
                    .reads
                    .current_event_stream_header(&self.authorization)
                    .await
            } else {
                self.state
                    .reads
                    .event_stream_header(&self.authorization)
                    .await
            };
            let Ok(current) = current else {
                self.release_failed = true;
                return false;
            };
            if current.runtime_generation != self.header.runtime_generation
                || current.active_turn != self.header.active_turn
            {
                // A runtime or turn change can invalidate buffered fragments; newer
                // records cannot, as each fragment's predecessor was delivered. Keep
                // the fragments, catch up durably, then recheck their validity.
                let pending = std::mem::take(&mut self.pending);
                self.header = current;
                self.needs_catchup = self.state.event_wake;
                self.deferred_live.push_back(frame.clone());
                self.deferred_live.extend(pending);
                return false;
            }
            true
        } else {
            use layer2_core::sandbox::AgentReadError;
            let result = self
                .state
                .reads
                .validate_event_stream(&self.authorization)
                .await;
            let outcome = match &result {
                Ok(()) => Outcome::Ok,
                Err(AgentReadError::NotFound) => Outcome::TargetChanged,
                Err(AgentReadError::Forbidden | AgentReadError::Access(_)) => {
                    Outcome::IdentityChanged
                }
                Err(AgentReadError::Unavailable(_)) => Outcome::Unavailable,
                Err(_) => Outcome::Aborted,
            };
            self.trace_release(frame, outcome, started);
            self.release_failed = result.is_err();
            result.is_ok()
        }
    }

    fn revalidate_deferred_live(&mut self) {
        let deferred = std::mem::take(&mut self.deferred_live);
        for frame in deferred {
            if let Some(fragment) = &frame.fragment {
                if !fragment.is_current() {
                    self.deferred_live
                        .push_back(self.gap_frame(Some(1), "lagged"));
                    continue;
                }
                if fragment.agent_id == self.header.id
                    && Some(fragment.turn_sequence) == self.header.active_turn
                    && Some(fragment.runtime_generation) != self.header.runtime_generation
                {
                    self.discarded_fragments += 1;
                }
                if !self.current_live_fragment(fragment) || fragment.after_seq > self.header.head {
                    continue;
                }
            }
            self.deferred_live.push_back(frame);
        }
    }
}

fn response(open: Following) -> Response {
    let external = open.external.clone();
    let trace_id = read_diagnostics::enabled().then(Uuid::new_v4);
    let stream = futures_util::stream::unfold(open, move |mut open| async move {
        loop {
            if let Some(frame) = open.pending.pop_front() {
                if !open.release(&frame).await {
                    if !frame.live
                        || (open.state.event_wake && open.release_failed)
                        || (!open.state.event_wake
                            && open
                                .state
                                .reads
                                .validate_event_stream(&open.authorization)
                                .await
                                .is_err())
                    {
                        return None;
                    }
                    continue;
                }
                if let Some(fragment) = &frame.fragment {
                    // Release validation can await IO while the old owner retires.
                    if !fragment.is_current() {
                        open.pending.push_front(open.gap_frame(Some(1), "lagged"));
                        continue;
                    }
                    stream_telemetry::agent_live_delivered(fragment.published_at());
                }
                return Some((Ok::<_, Infallible>(frame.event), open));
            }
            if open.ended {
                return None;
            }
            if let Some(interruption) = open.interruption.take() {
                Box::pin(open.reattach(interruption, trace_id)).await;
                continue;
            }
            let (result, failure) = if open.state.event_wake
                && open.follow
                && open.after == open.header.head
                && !open.needs_catchup
            {
                // Keep the nested replay future off the response poll stack.
                read_diagnostics::observe("tail_wait", Box::pin(open.wait_for_change())).await
            } else {
                if open.after == open.header.head && !open.needs_catchup {
                    let wake = tokio::time::Instant::now() + Duration::from_millis(100);
                    let wake = open
                        .authorization
                        .revalidation_deadline()
                        .map_or(wake, |deadline| deadline.min(wake));
                    tokio::time::sleep_until(wake).await;
                }
                let poll = Poll::new(Kind::AgentEventsV2);
                let outcome = read_diagnostics::observe("event_window", open.fill()).await;
                if outcome.0.is_ok() {
                    poll.complete(!open.pending.is_empty());
                }
                outcome
            };
            if let Err(error) = result {
                let authorized = open
                    .state
                    .reads
                    .validate_event_stream(&open.authorization)
                    .await
                    .is_ok();
                if let (Some(trace_id), Some(failure)) = (trace_id, failure) {
                    open.trace_read_failure(trace_id, failure, error, authorized);
                }
                if !authorized {
                    return None;
                }
                open.pending.clear();
                open.ended = true;
                let body = serde_json::json!({"code": error.code(), "message": error.message()});
                return Some((
                    Ok(Event::default()
                        .event("cma.agent.error")
                        .data(body.to_string())),
                    open,
                ));
            }
        }
    });
    let mut response = Sse::new(stream_telemetry::observe(stream, Kind::AgentEventsV2))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    if let Some(trace_id) = trace_id {
        response.headers_mut().insert(
            "x-cma-agent-event-trace",
            axum::http::HeaderValue::from_str(&trace_id.to_string())
                .expect("a UUID is a valid header value"),
        );
    }
    response
        .headers_mut()
        .insert("cache-control", "private, no-store".parse().unwrap());
    response
        .headers_mut()
        .insert("x-accel-buffering", "no".parse().unwrap());
    external.headers(response.headers_mut());
    response
}
