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
use crate::replay_rules::{
    agui_close, agui_follow, agui_grant, agui_header, agui_live, agui_opening, agui_path,
    agui_query_position, agui_refusal, AguiFailure, AguiGrant, AguiOpening, AguiPath, AguiRefusal,
};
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
    // formal: core — Resolve the original global and turn-local cursors. | replay_rules::agui_query_position
    fn position(&self) -> Option<(u64, Option<u64>)> {
        agui_query_position(self.starting_after, self.turn_id, self.last_seq_no)
    }
    /// Resolve replay cursor, giving a valid `Last-Event-ID` header precedence
    /// over any original query cursor (`starting_after` / `last_seq_no`) so
    /// browser `EventSource` reconnects resume from the last delivered event.
    // formal: core — Supply both raw header values to the reconnect rule. | replay_rules::agui_header
    fn resolve_with_headers(self, headers: &HeaderMap) -> Option<(Self, (u64, Option<u64>))> {
        let mut values = headers.get_all("last-event-id").iter();
        let position = agui_header(
            self.position(),
            values.next().map(|value| value.as_bytes()),
            values.next().map(|value| value.as_bytes()),
        )?;
        Some((self, position))
    }
}

#[utoipa::path(get, path = "/api/v1/agui/events", tag = "ag-ui",
    params(("thread_id" = String, Query), ("starting_after" = Option<u64>, Query),
        ("after" = Option<u64>, Query), ("turn_id" = Option<u64>, Query),
        ("last_seq_no" = Option<u64>, Query), ("follow" = Option<bool>, Query),
        ("Last-Event-ID" = Option<String>, Header)),
    responses((status = 200, body = String, content_type = "text/event-stream"),
    (status = 400, body = crate::rest::ProblemDocument), (status = 404, body = crate::rest::ProblemDocument)))]
// formal: core — Open the caller’s requested turn and follow mode under the original read scope. | replay_rules::agui_opening | replay_rules::agui_follow
pub(super) async fn replay(
    State(state): State<AgentConversationState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    resource: Option<AuthenticatedResourceCaller>,
    opening: Option<axum::Extension<layer2_core::account_deletion::OpeningAccountStanding>>,
    preauthorized: Option<axum::Extension<AgentEventStreamAuthorization>>,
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
    let follow = agui_follow(query.follow);
    let auth = authorized::OpeningAuth {
        standing: opening.map(|axum::Extension(v)| v),
        authorized: preauthorized.map(|axum::Extension(v)| v),
    };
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
        match agui_opening(resource.is_some(), turn) {
            AguiOpening::ResourceRun(sequence) => {
                let run = ReplayRun {
                    sequence,
                    resume: true,
                };
                authorized::open_bounded(
                    state,
                    resource.expect("resource caller"),
                    auth,
                    id,
                    after,
                    follow,
                    Some(run),
                    watching,
                )
                .await
            }
            AguiOpening::OwnerRun(sequence) => {
                let run = ReplayRun {
                    sequence,
                    resume: true,
                };
                begin(
                    state,
                    (caller, None),
                    auth.standing.as_ref(),
                    id,
                    after,
                    follow,
                    Some(run),
                    watching,
                )
                .await
            }
            AguiOpening::Resource => {
                authorized::open_with_auth(
                    state,
                    resource.expect("resource caller"),
                    auth,
                    id,
                    after,
                    follow,
                    None,
                    watching,
                )
                .await
            }
            AguiOpening::Owner => open(state, caller, id, after, follow, None, watching).await,
        }
    });
    if follow {
        replay.await
    } else {
        durable_read_scope(replay).await
    }
}

// formal: no decision — Forward the submitted run to the resource opening with follow enabled.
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

// formal: core — Apply the existing owner replay mode to the submitted run. | replay_rules::agui_path
pub(super) async fn open(
    state: AgentConversationState,
    caller: Caller,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<u64>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let run = match agui_path(state.bounded_replay, run) {
        AguiPath::Legacy => {
            return legacy::open(state, caller, id, after, follow, run, watching).await
        }
        AguiPath::Bounded => None,
        AguiPath::Submitted(sequence) => Some(ReplayRun::submitted(sequence)),
    };
    begin(
        state,
        (caller, None),
        None,
        id,
        after,
        follow,
        run,
        watching,
    )
    .await
}

#[derive(Clone, Copy)]
struct ReplayRun {
    sequence: u64,
    resume: bool,
}

impl ReplayRun {
    // formal: no decision — Use the original submitted sequence for a fresh run.
    fn submitted(sequence: u64) -> Self {
        Self {
            sequence,
            resume: false,
        }
    }
}

#[allow(clippy::too_many_arguments)]
// formal: core — Obtain the authorized snapshot and render the selected refusal for this run and head. | replay_rules::agui_refusal
async fn begin(
    state: AgentConversationState,
    authority: (Caller, Option<AgentEventStreamAuthorization>),
    opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    id: AgentId,
    after: u64,
    follow: bool,
    run: Option<ReplayRun>,
    watching: Option<AgentLiveSubscription>,
) -> Response {
    let (caller, mut authorization) = authority;
    if agui_grant(false, authorization.as_ref()) == AguiGrant::Owner {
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
    if let Err(error) = open
        .initialize(run.is_some_and(|run| run.resume), opening)
        .await
    {
        let failure_kind = match &error {
            following::OpenError::UnknownRun => AguiFailure::UnknownRun,
            following::OpenError::Read(layer2_core::sandbox::AgentReadError::InvalidPage) => {
                AguiFailure::InvalidPage
            }
            following::OpenError::Read(_) => AguiFailure::Other,
        };
        let head = open.header.as_ref().map(|header| header.head);
        return match agui_refusal(failure_kind, run.is_some_and(|run| run.resume), after, head) {
            AguiRefusal::TurnNotFound => failure(
                StatusCode::NOT_FOUND,
                "turn_not_found",
                "The replay turn was not found.",
            ),
            AguiRefusal::Unavailable => {
                crate::rest::instance_problem::InstanceProblem::Unavailable.into_response()
            }
            AguiRefusal::BeyondHead(head) => {
                let mut problem = crate::rest::problem_document(
                    StatusCode::BAD_REQUEST,
                    "cursor-beyond-end",
                    "The replay cursor exceeds this Agent's durable log head.",
                    "cursor_beyond_end",
                );
                problem["head"] = head.into();
                crate::rest::problem_response(StatusCode::BAD_REQUEST, problem)
            }
            AguiRefusal::Read => {
                let following::OpenError::Read(error) = error else {
                    unreachable!("only a read failure can select the read response")
                };
                read_failure(error, "thread_not_found")
            }
        };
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
    // formal: core — Select the next sequence and exact run before projecting its event. | replay_rules::agui_row
    fn queue(&mut self, history: &[AgentLogEntry]) {
        for entry in history {
            let started = match entry.kind {
                AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
                _ => None,
            };
            match crate::replay_rules::agui_row(self.after, entry.seq, self.run, self.turn, started)
            {
                crate::replay_rules::AguiRow::Skip => continue,
                crate::replay_rules::AguiRow::End => {
                    self.ended = true;
                    break;
                }
                crate::replay_rules::AguiRow::Project(turn) => self.turn = turn,
            }
            self.approvals.observe(entry);
            self.after = entry.seq;
            if matches!(entry.kind, AgentLogKind::AgentMessage { .. }) {
                self.committed_message_seq = entry.seq;
            }
            self.pending.extend(project(entry, self.turn));
            if agui_close(self.run, ending(&entry.kind)) {
                self.ended = true;
                break;
            }
        }
    }

    // formal: core — Pass the original live delivery and selected durable position to the AG-UI queue. | replay_rules::agui_fragment
    fn queue_fragments(
        &mut self,
        id: &AgentId,
        generation: Option<u64>,
        turn: Option<u64>,
        head: u64,
    ) {
        if !agui_live(self.ended, self.follow) {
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
                Ok(fragment) => {
                    use crate::replay_rules::{
                        agui_fragment, AguiFragment, LiveHeader, LiveKind, LiveSource,
                    };
                    let header = LiveHeader {
                        agent: id.as_str(),
                        generation,
                        turn,
                        head,
                        committed: self.committed_message_seq,
                    };
                    let source = LiveSource {
                        agent: fragment.agent_id.as_str(),
                        generation: fragment.runtime_generation,
                        turn: fragment.turn_sequence,
                        after: fragment.after_seq,
                        kind: match fragment.kind {
                            AgentLiveFragmentKind::Message => LiveKind::Message,
                            AgentLiveFragmentKind::Thought => LiveKind::Thought,
                        },
                    };
                    match agui_fragment(header, source) {
                        AguiFragment::Ignore => continue,
                        AguiFragment::Hold => {
                            self.held = Some(fragment);
                            break;
                        }
                        AguiFragment::Publish => {
                            self.pending.push_back(super::live::project(fragment))
                        }
                    }
                }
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
