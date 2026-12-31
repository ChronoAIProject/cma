use super::{
    cursor, error::Error, parse, projection, shapes::DurableEvent, snapshot, AgentV2State,
};
use crate::replay_rules::{stream_ended, stream_opening, stream_payload_fits, stream_read_bound};
use crate::AuthenticatedResourceCaller;
use axum::{
    extract::{Path, RawQuery, State},
    http::HeaderMap,
    response::{sse::Event, Response},
};
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::{AgentEventKind, AgentMessageRole},
        AgentEventStreamAuthorization, AgentEventStreamHeader, AgentHeadSubscription,
        AgentLiveDelivery, AgentLiveInterruption, AgentLiveSubscription,
    },
    terminal_observation::{self, Correlation, WaitMode},
    AgentId,
};
use std::collections::VecDeque;
use uuid::Uuid;
#[cfg(test)]
use {crate::stream_telemetry::Kind, std::time::Duration};

use response::response;
#[path = "stream_diagnostics.rs"]
mod diagnostics;
#[cfg(test)]
#[path = "stream_reattach_tests.rs"]
mod reattach_tests;
#[path = "stream_release.rs"]
mod release;
#[path = "stream_response.rs"]
mod response;
#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod telemetry_tests;
#[cfg(test)]
#[path = "stream_tests.rs"]
mod tests;

#[utoipa::path(get, path = "/api/v2/agents/{agent_id}/events", tag = "agent events v2",
    params(("agent_id" = String, Path), ("after_cursor" = Option<String>, Query),
    ("follow" = Option<bool>, Query), ("Last-Event-ID" = Option<String>, Header), ("Prefer" = Option<String>, Header)),
    responses((status = 200, body = String, content_type = "text/event-stream"),
    (status = 400, body = crate::rest::ProblemDocument), (status = 404, body = crate::rest::ProblemDocument),
    (status = 409, body = crate::rest::ProblemDocument), (status = 503, body = crate::rest::ProblemDocument)))]
// formal: no decision — Pass the Axum request observations to open_request and render its selected response.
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

// formal: core — Apply the ordered stream admission and subscription decisions before the authorized read. | replay_rules::stream_opening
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
    let approval_preference = super::external_approval::Preference::new(
        projection::preference(&headers, super::external_approval::PREFERENCE),
        &state.external_review_origin,
        &authorization,
    );
    let mut observation = state.reads.observe_event_stream(&mut authorization)?;
    let opening = stream_opening(follow, state.event_wake, observation.is_some());
    state.event_wake = opening.wake;
    // Subscription precedes the initial head observation, including its IO.
    let watching = if opening.live {
        match &state.updates {
            Some(updates) => updates.admit_live(&id).await.map_err(Error::Live)?,
            None => None,
        }
    } else {
        None
    };
    let heads = if opening.heads {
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
    let mut durable_recovery = false;
    // Only the cursor is checked against this head. The first page and
    // every released frame have their own fresh authorization fence.
    let deadline = authorization.read_deadline();
    let header = match state
        .reads
        .current_event_stream_header(&authorization)
        .await
    {
        Ok(header) => header,
        Err(error) => {
            if !crate::responses::v2::recover_after_custody_loss(
                &mut authorization,
                observation.as_ref(),
                &error,
            ) {
                return Err(error.into());
            }
            durable_recovery = true;
            observation = None;
            crate::durable_recovery::read(
                true,
                deadline,
                state.reads.current_event_stream_header(&authorization),
            )
            .await
            .ok_or(Error::Unavailable)??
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
        through: stream_read_bound(opening.bounded, header.head),
        header,
        identity,
        after,
        follow,
        message_bindings,
        live_timestamps: projection::live_timestamps(&headers),
        tool_output: projection::tool_output(&headers),
        tool_exit_codes: projection::tool_exit_codes(&headers),
        retained_output: projection::retained_output(&headers),
        approval_preference,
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
        initial_gap: opening.gap,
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
    pub(super) durable_recovery: bool,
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
    approval_preference: super::external_approval::Preference,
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
    // formal: core — Enforce the projected payload bound before advancing the cursor and apply stream_ended at the observed window boundary. | replay_rules::stream_payload_fits
    pub(super) async fn fill(&mut self) -> Result<(), Error> {
        let window = projection::window(
            &self.state,
            &self.authorization,
            self.after,
            self.through,
            200,
            self.message_bindings,
        );
        let window = if self.durable_recovery {
            crate::durable_recovery::read(
                true,
                self.authorization.read_deadline(),
                layer2_core::sandbox::agent_observation::durable_read_scope(window),
            )
            .await
            .ok_or(Error::Unavailable)??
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
        self.approval_preference.project(&mut items)?;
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
            if !stream_payload_fits(body.len(), projection::MAX_BYTES) {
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
        if stream_ended(self.follow, self.after, window.through) {
            self.ended = true;
        }
        self.needs_catchup = false;
        self.queue_tail();
        Ok(())
    }

    // formal: core — Release the durable prefix before gap accounting and the next live batch. | replay_rules::live_tail_ready
    pub(super) fn queue_tail(&mut self) {
        // Complete durable catch-up, even one still queued, precedes live data or gaps.
        if crate::replay_rules::live_tail_ready(self.follow, self.after, self.header.head) {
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

    // formal: core — Revalidate the observed delivery against the current header and the original owner. | replay_rules::deferred_live
    fn revalidate_deferred_live(&mut self) {
        use super::stream_live::live_source;
        use crate::replay_rules::{deferred_live, DeferredFragment};

        let deferred = std::mem::take(&mut self.deferred_live);
        for frame in deferred {
            let Some(fragment) = &frame.fragment else {
                self.deferred_live.push_back(frame);
                continue;
            };
            match deferred_live(
                self.live_header(),
                live_source(fragment),
                fragment.is_current(),
            ) {
                DeferredFragment::Gap => {
                    self.deferred_live
                        .push_back(self.gap_frame(Some(1), "lagged"));
                }
                DeferredFragment::CountLoss => self.discarded_fragments += 1,
                DeferredFragment::Keep => self.deferred_live.push_back(frame),
                DeferredFragment::Drop => {}
            }
        }
    }
}
