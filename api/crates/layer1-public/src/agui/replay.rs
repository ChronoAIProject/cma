#[path = "replay_queue.rs"]
mod replay_queue;
use crate::stream_telemetry::{self, Kind, Poll};
use std::{collections::VecDeque, time::Duration};

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{sse::KeepAlive, IntoResponse, Response, Sse},
};
use futures_util::stream;
use layer2_core::{
    sandbox::{
        agent_observation::durable_read_scope, AgentEventStreamAuthorization, AgentLiveDelivery,
        AgentLiveFragmentKind, AgentLiveSubscription, AgentLogEntry, AgentLogKind,
        PendingAgentApprovals,
    },
    AgentId, Caller,
};
use serde::Deserialize;

#[cfg(test)]
#[path = "replay_compatibility_tests.rs"]
mod compatibility_tests;

#[cfg(test)]
#[path = "replay_bounded_tests.rs"]
mod bounded_tests;
#[cfg(test)]
#[path = "replay_live_tests.rs"]
mod live_tests;
#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "replay_observation_tests.rs"]
mod observation_tests;

#[path = "replay_authorized.rs"]
mod authorized;

#[cfg(test)]
use layer2_core::sandbox::{Agent, AgentStatus};

use super::events::{ending, project_bounded as project, AguiEvent};

#[path = "replay_legacy.rs"]
mod legacy;
use crate::{
    conversation::{failure, read_failure},
    AgentConversationState, AuthenticatedCaller, AuthenticatedResourceCaller,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReplayQuery {
    thread_id: String,
    #[serde(default, alias = "after")]
    starting_after: Option<u64>,
    turn_id: Option<u64>,
    last_seq_no: Option<u64>,
    follow: Option<bool>,
}

impl ReplayQuery {
    fn position(&self) -> Option<(u64, Option<u64>)> {
        let Some(turn) = self.turn_id else {
            return self
                .last_seq_no
                .is_none()
                .then_some((self.starting_after.unwrap_or(0), None));
        };
        let start = turn.checked_sub(1)?;
        let after = match (self.starting_after, self.last_seq_no) {
            (Some(global), Some(local)) if start.checked_add(local) == Some(global) => global,
            (Some(_), Some(_)) => return None,
            (Some(global), None) if global >= start => global,
            (Some(_), None) => return None,
            (None, local) => start.checked_add(local.unwrap_or(0))?,
        };
        Some((after, Some(turn)))
    }
    /// Resolve replay cursor, giving a valid `Last-Event-ID` header precedence
    /// over any original query cursor (`starting_after` / `last_seq_no`) so
    /// browser `EventSource` reconnects resume from the last delivered event.
    fn resolve_with_headers(self, headers: &HeaderMap) -> Option<(Self, (u64, Option<u64>))> {
        let mut values = headers.get_all("last-event-id").iter();
        let header = match values.next() {
            None => None,
            Some(value) => {
                if values.next().is_some() {
                    return None;
                }
                let raw = value.to_str().ok()?;
                Some(super::launch_companion::parse_decimal(raw)?)
            }
        };
        let (query_after, turn) = self.position()?;
        let after = match (header, turn) {
            (Some(h), Some(turn)) => {
                let start = turn.checked_sub(1)?;
                if h < start {
                    return None;
                }
                h
            }
            (Some(h), None) => h,
            (None, _) => query_after,
        };
        Some((self, (after, turn)))
    }
}

#[utoipa::path(get, path = "/api/v1/agui/events", tag = "ag-ui",
    params(("thread_id" = String, Query), ("starting_after" = Option<u64>, Query),
        ("after" = Option<u64>, Query), ("turn_id" = Option<u64>, Query),
        ("last_seq_no" = Option<u64>, Query), ("follow" = Option<bool>, Query),
        ("Last-Event-ID" = Option<String>, Header)),
    responses((status = 200, body = String, content_type = "text/event-stream"),
    (status = 400, body = crate::rest::ProblemDocument), (status = 404, body = crate::rest::ProblemDocument)))]
pub(super) async fn replay(
    State(state): State<AgentConversationState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    headers: HeaderMap,
    query: Result<Query<ReplayQuery>, axum::extract::rejection::QueryRejection>,
) -> Response {
    let Some((query, (after, turn))) = query
        .ok()
        .and_then(|Query(query)| query.resolve_with_headers(&headers))
    else {
        return failure(
            StatusCode::BAD_REQUEST,
            "invalid_replay_query",
            "The replay query is invalid.",
        );
    };
    let id = AgentId(query.thread_id);
    let follow = query.follow.unwrap_or(true);
    // Bound the future passed through the request's durable read scope.
    let replay = Box::pin(async move {
        let watching = if follow {
            match state.watch(&id).await {
                Ok(watching) => watching,
                Err(response) => return response,
            }
        } else {
            None
        };
        if let Some(turn) = turn {
            let run = ReplayRun {
                sequence: turn,
                resume: true,
            };
            return match resource {
                Some(resource) => {
                    authorized::open_bounded(
                        state,
                        resource,
                        id,
                        after,
                        follow,
                        Some(run),
                        watching,
                    )
                    .await
                }
                None => {
                    begin(
                        state,
                        (caller, None),
                        id,
                        after,
                        follow,
                        Some(run),
                        watching,
                    )
                    .await
                }
            };
        }
        if let Some(resource) = resource {
            return authorized::open(state, resource, id, after, follow, None, watching).await;
        }
        open(state, caller, id, after, follow, None, watching).await
    });
    if follow {
        replay.await
    } else {
        durable_read_scope(replay).await
    }
}

pub(super) async fn open_run(
    state: AgentConversationState,
    resource: AuthenticatedResourceCaller,
    id: AgentId,
    after: u64,
    run: u64,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    authorized::open(state, resource, id, after, true, Some(run), watching).await
}

pub(super) async fn open(
    state: AgentConversationState,
    caller: Caller,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<u64>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    if !state.bounded_replay {
        return legacy::open(state, caller, id, after, follow, run, watching).await;
    }
    let run = run.map(ReplayRun::submitted);
    begin(state, (caller, None), id, after, follow, run, watching).await
}

#[derive(Clone, Copy)]
struct ReplayRun {
    sequence: u64,
    resume: bool,
}

impl ReplayRun {
    fn submitted(sequence: u64) -> Self {
        Self {
            sequence,
            resume: false,
        }
    }
}

async fn begin(
    state: AgentConversationState,
    authority: (Caller, Option<AgentEventStreamAuthorization>),
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<ReplayRun>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let (caller, mut authorization) = authority;
    if authorization.is_none() {
        authorization = match state
            .reads
            .owner_observation_authorization(&caller, &id)
            .await
        {
            Ok(value) => value,
            Err(error) => return read_failure(error, "thread_not_found"),
        };
    }
    let observation = if let Some(authorization) = &mut authorization {
        match state.reads.observe_event_stream(authorization) {
            Ok(value) => value,
            Err(error) => return read_failure(error, "thread_not_found"),
        }
    } else {
        None
    };
    let heads = if follow { state.watch_head(&id) } else { None };
    let mut open = Following {
        state,
        caller,
        id,
        after,
        turn: 0,
        pending: VecDeque::new(),
        replay_queue: Default::default(),
        follow,
        run: run.map(|run| run.sequence),
        ended: false,
        watching,
        committed_message_seq: 0,
        held: None,
        authorization,
        observation,
        cursor: Default::default(),
        header: None,
        through: None,
        approvals: Default::default(),
        heads,
        fallback_due: tokio::time::Instant::now() + Duration::from_secs(1),
        discarded_fragments: 0,
        observed_at: tokio::time::Instant::now(),
        observed_header: None,
    };
    if let Err(error) = open.initialize(run.is_some_and(|run| run.resume)).await {
        let error = match error {
            following::OpenError::UnknownRun if run.is_some_and(|run| run.resume) => {
                return failure(
                    StatusCode::NOT_FOUND,
                    "turn_not_found",
                    "The replay turn was not found.",
                );
            }
            following::OpenError::UnknownRun => {
                return crate::rest::instance_problem::InstanceProblem::Unavailable.into_response();
            }
            following::OpenError::Read(error) => error,
        };
        if matches!(error, layer2_core::sandbox::AgentReadError::InvalidPage) {
            if let Some(header) = &open.header {
                if after > header.head {
                    let mut problem = crate::rest::problem_document(
                        StatusCode::BAD_REQUEST,
                        "cursor-beyond-end",
                        "The replay cursor exceeds this Agent's durable log head.",
                        "cursor_beyond_end",
                    );
                    problem["head"] = header.head.into();
                    return crate::rest::problem_response(StatusCode::BAD_REQUEST, problem);
                }
            }
        }
        return read_failure(error, "thread_not_found");
    }
    if let Some(run) = run.filter(|run| run.resume) {
        tracing::debug!(
            turn_id = run.sequence,
            request_after = after,
            request_seq_no = after.saturating_sub(run.sequence - 1),
            head = open.header.as_ref().map(|header| header.head),
            "Opened turn replay"
        );
    }
    response(open)
}

#[path = "replay_follow.rs"]
mod following;
use following::response;

struct Following {
    state: AgentConversationState,
    caller: Caller,
    id: AgentId,
    after: u64,
    turn: u64,
    pending: VecDeque<AguiEvent>,
    replay_queue: replay_queue::ReplayQueue,
    follow: bool,
    run: Option<u64>,
    ended: bool,
    watching: Option<AgentLiveSubscription>,
    committed_message_seq: u64,
    held: Option<AgentLiveDelivery>,
    authorization: Option<AgentEventStreamAuthorization>,
    observation: Option<layer2_core::sandbox::agent_observation::AgentObservationSubscription>,
    cursor: layer2_core::sandbox::AgentHistoryCursor,
    header: Option<layer2_core::sandbox::AgentEventStreamHeader>,
    through: Option<u64>,
    approvals: PendingAgentApprovals,
    heads: Option<layer2_core::sandbox::AgentHeadSubscription>,
    fallback_due: tokio::time::Instant,
    discarded_fragments: u64,
    observed_at: tokio::time::Instant,
    observed_header: Option<layer2_core::sandbox::AgentEventStreamHeader>,
}

impl Following {
    fn queue(&mut self, history: &[AgentLogEntry]) {
        for entry in history {
            if entry.seq <= self.after {
                continue;
            }
            if let AgentLogKind::TurnStarted { turn_sequence, .. } = entry.kind {
                if self.run.is_some_and(|run| run != turn_sequence) {
                    self.ended = true;
                    break;
                }
                self.turn = turn_sequence;
            }
            self.approvals.observe(entry);
            self.after = entry.seq;
            if matches!(entry.kind, AgentLogKind::AgentMessage { .. }) {
                self.committed_message_seq = entry.seq;
            }
            self.pending.extend(project(entry, self.turn));
            if self.run.is_some() && ending(&entry.kind) {
                self.ended = true;
                break;
            }
        }
    }

    #[cfg(test)]
    fn interrupt_pending(&mut self, agent: &Agent, history: &[AgentLogEntry]) {
        if self.ended
            || self.run.is_none()
            || self.run != agent.conversation.active_turn
            || agent.status != AgentStatus::WaitingApproval
        {
            return;
        }
        self.interrupt_current(agent.conversation.active_turn, history);
    }

    fn interrupt_current(&mut self, active_turn: Option<u64>, history: &[AgentLogEntry]) {
        if self.ended || self.run.is_none() || self.run != active_turn {
            return;
        }
        let mut approvals = PendingAgentApprovals::default();
        for entry in history {
            approvals.observe(entry);
        }
        let mut interrupts = Vec::new();
        for entry in approvals.into_entries() {
            for mut event in project(&entry, self.turn) {
                // These are current pending state, not a replay of older cursor positions.
                event.seq = None;
                if event.kind == "RUN_FINISHED" {
                    if let Some(values) = event.body["outcome"]["interrupts"].as_array() {
                        interrupts.extend(values.iter().cloned());
                    }
                } else {
                    self.pending.push_back(event);
                }
            }
        }
        if !interrupts.is_empty() {
            // Complete this committed-state projection at the current head, never an old request.
            if let Some(event) = self
                .pending
                .iter_mut()
                .rev()
                .find(|event| event.seq == Some(self.after))
            {
                event.seq = None;
            }
            self.pending.push_back(AguiEvent {
                kind: "RUN_FINISHED",
                thread_id: self.id.to_string(),
                run_id: self.turn.to_string(),
                body: serde_json::json!({"outcome": {"type": "interrupt", "interrupts": interrupts}}),
                timestamp: None,
                seq: Some(self.after),
                live: false,
            });
            self.ended = true;
        }
    }

    #[cfg(test)]
    fn queue_live(&mut self, agent: &Agent) {
        self.queue_fragments(
            &agent.id,
            agent.conversation.runtime_generation,
            agent.conversation.active_turn,
            agent.conversation.last_seq,
        );
    }

    fn queue_fragments(&mut self, id: &AgentId, generation: Option<u64>, turn: Option<u64>, head: u64) {
        if self.ended || !self.follow {
            return;
        }
        let Some(watching) = self.watching.as_mut() else {
            return;
        };
        for _ in 0..32 {
            match self
                .held
                .take()
                .map(Ok)
                .unwrap_or_else(|| watching.try_recv())
            {
                Ok(fragment)
                    if &fragment.agent_id == id
                        && Some(fragment.runtime_generation) == generation
                        && Some(fragment.turn_sequence) == turn
                        && (fragment.kind == AgentLiveFragmentKind::Thought
                            || fragment.after_seq >= self.committed_message_seq) =>
                {
                    if fragment.after_seq > head {
                        self.held = Some(fragment);
                        break;
                    }
                    self.pending.push_back(super::live::project(fragment));
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::TryRecvError::Lagged(frames)) => {
                    self.pending.push_back(AguiEvent { kind: "STATE_DELTA", thread_id: self.id.to_string(), run_id: self.turn.to_string(),
                        body: serde_json::json!({"delta": [{"op": "replace", "path": "/conversationGap", "value": {"frames": frames}}]}),
                        timestamp: None, seq: None, live: true });
                }
                Err(_) => break,
            }
        }
    }
}
