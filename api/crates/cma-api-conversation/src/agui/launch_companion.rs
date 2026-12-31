//! Owner-only SSE replay of one Launch's durable events.
use crate::stream_telemetry::{self, Kind, Poll};

use std::{collections::VecDeque, convert::Infallible, sync::Arc, time::Duration};

use axum::{
    extract::{Path, RawQuery, State},
    http::{HeaderMap, StatusCode},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Response,
    },
    routing::get,
    Router,
};
use futures_util::{stream, Stream};
use layer2_core::{
    trigger_domain::{
        LaunchEvent, LaunchStore, LaunchStoreError, DEFAULT_LAUNCH_EVENT_LIMIT,
        MAX_LAUNCH_EVENT_LIMIT,
    },
    LaunchId, SubjectId,
};
use serde::Deserialize;

use crate::decimal_cursor::parse_decimal;
use crate::replay_rules::{
    launch_cursor_source, launch_head, launch_header, launch_id_fits, launch_options,
    launch_page_limit, launch_page_matches, launch_poll, launch_problem, launch_standing,
    parse_replay_boolean, well_formed_percent_encoding, LaunchPoll, LaunchProblem, LaunchStanding,
};
use crate::{
    rest::{problem_document, problem_response, LaunchEventView},
    AuthenticatedCaller,
};

const KEEPALIVE_INTERVAL: Duration = Duration::from_secs(15);
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const LAST_EVENT_ID: &str = "last-event-id";

/// Durable Launch storage needed by the AG-UI companion.
#[derive(Clone)]
pub struct LaunchCompanionState {
    pub launches: Arc<dyn LaunchStore>,
    pub standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
}

impl LaunchCompanionState {
    // formal: no decision — Install the original Launch store and default account port.
    pub fn new(launches: Arc<dyn LaunchStore>) -> Self {
        Self {
            launches,
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
        }
    }

    // formal: no decision — Install the caller-supplied account standing port.
    pub fn with_account_standing(
        mut self,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Self {
        self.standing = standing;
        self
    }
}

/// Compose the owner-only Launch event companion independently of REST routes.
// formal: no decision — Mount the original route and state.
pub fn launch_companion_router(state: LaunchCompanionState) -> Router {
    Router::new()
        .route("/api/v1/agui/launches/{id}/events", get(events))
        .with_state(state)
}

// formal: core — Authorize the requested Launch, retain the observed head and check standing before delivery. | replay_rules::launch_head
async fn events(
    State(state): State<LaunchCompanionState>,
    AuthenticatedCaller(caller): AuthenticatedCaller,
    Path(id): Path<String>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if !launch_id_fits(id.as_bytes()) {
        return CompanionProblem::NotFound.into_response();
    }
    let id = LaunchId(id);
    let owner = caller.subject;
    let launch = match state.launches.launch(&id, &owner).await {
        Ok(Some(launch)) => launch,
        Ok(None) => return CompanionProblem::NotFound.into_response(),
        Err(_) => return CompanionProblem::Unavailable.into_response(),
    };
    if let Err(problem) = require_standing(state.standing.as_ref(), &owner).await {
        return problem.into_response();
    }

    let input = match StreamInput::parse(raw_query.as_deref(), &headers) {
        Ok(input) => input,
        Err(problem) => return problem.into_response(),
    };
    if !launch_head(input.after, launch.event_head) {
        return CompanionProblem::CursorBeyondEnd {
            head: launch.event_head,
        }
        .into_response();
    }

    let first_page = match state
        .launches
        .launch_events(&id, &owner, input.after, input.limit)
        .await
    {
        Ok(events) => events,
        Err(LaunchStoreError::NotFound) => return CompanionProblem::NotFound.into_response(),
        Err(_) => return CompanionProblem::Unavailable.into_response(),
    };
    if !valid_page(&first_page, &id, input.after, input.limit) {
        return CompanionProblem::Unavailable.into_response();
    }
    if let Err(problem) = require_standing(state.standing.as_ref(), &owner).await {
        return problem.into_response();
    }

    let replay = Replay {
        launches: state.launches,
        standing: state.standing,
        id,
        owner,
        after: input.after,
        limit: input.limit,
        follow: input.follow,
        previous_count: first_page.len(),
        buffered: first_page.into_iter().map(Into::into).collect(),
    };
    Sse::new(stream_telemetry::observe(
        replay_stream(replay),
        Kind::LaunchEvents,
    ))
    .keep_alive(
        KeepAlive::new()
            .interval(KEEPALIVE_INTERVAL)
            .text("keepalive"),
    )
    .into_response()
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QueryInput {
    #[serde(default, alias = "after")]
    starting_after: Option<String>,
    #[serde(default)]
    limit: Option<String>,
    #[serde(default)]
    follow: Option<String>,
}

struct StreamInput {
    after: u64,
    limit: u16,
    follow: bool,
}

impl StreamInput {
    // formal: core — Validate the decoded cursors, limit and follow mode in their original order. | replay_rules::launch_options
    fn parse(raw_query: Option<&str>, headers: &HeaderMap) -> Result<Self, CompanionProblem> {
        let query = match raw_query {
            Some(raw) if !well_formed_percent_encoding(raw.as_bytes()) => {
                return Err(CompanionProblem::InvalidQuery)
            }
            Some(raw) => serde_urlencoded::from_str::<QueryInput>(raw)
                .map_err(|_| CompanionProblem::InvalidQuery)?,
            None => QueryInput {
                starting_after: None,
                limit: None,
                follow: None,
            },
        };
        let query_cursor = parse_optional(query.starting_after.as_deref(), parse_decimal)?;
        let header_cursor = last_event_id(headers)?;
        let limit = parse_optional(query.limit.as_deref(), parse_limit)?;
        let follow = parse_optional(query.follow.as_deref(), parse_replay_boolean)?;
        let (limit, follow) = launch_options(limit, follow, DEFAULT_LAUNCH_EVENT_LIMIT);
        Ok(Self {
            after: launch_cursor_source(header_cursor, query_cursor),
            limit,
            follow,
        })
    }
}

// formal: no decision — Forward the optional input to the supplied decoder and propagate its refusal.
fn parse_optional<T>(
    value: Option<&str>,
    parser: fn(&str) -> Option<T>,
) -> Result<Option<T>, CompanionProblem> {
    value
        .map(|value| parser(value).ok_or(CompanionProblem::InvalidQuery))
        .transpose()
}

// formal: core — Supply both original header values to the canonical cursor rule. | replay_rules::launch_header
fn last_event_id(headers: &HeaderMap) -> Result<Option<u64>, CompanionProblem> {
    let mut values = headers.get_all(LAST_EVENT_ID).iter();
    launch_header(
        values.next().map(|value| value.as_bytes()),
        values.next().map(|value| value.as_bytes()),
    )
    .map_err(|_| CompanionProblem::InvalidQuery)
}

// formal: core — Bound the canonical decimal limit by the store maximum. | replay_rules::launch_page_limit
fn parse_limit(value: &str) -> Option<u16> {
    launch_page_limit(parse_decimal(value), MAX_LAUNCH_EVENT_LIMIT)
}

struct Replay {
    launches: Arc<dyn LaunchStore>,
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    id: LaunchId,
    owner: SubjectId,
    after: u64,
    limit: u16,
    follow: bool,
    previous_count: usize,
    buffered: VecDeque<LaunchEventView>,
}

// formal: core — Recheck account standing before each emission and each subsequent page. | replay_rules::launch_poll
fn replay_stream(replay: Replay) -> impl Stream<Item = Result<Event, Infallible>> + Send + 'static {
    stream::unfold(replay, |mut replay| async move {
        loop {
            if require_standing(replay.standing.as_ref(), &replay.owner)
                .await
                .is_err()
            {
                return None;
            }
            match launch_poll(
                replay.buffered.len(),
                replay.follow,
                replay.previous_count,
                replay.limit,
            ) {
                LaunchPoll::Deliver => {
                    let event = replay.buffered.pop_front().expect("buffered launch event");
                    replay.after = event.seq;
                    return Some((Ok(sse_event(event)), replay));
                }
                LaunchPoll::Stop => return None,
                LaunchPoll::Wait => tokio::time::sleep(POLL_INTERVAL).await,
                LaunchPoll::Read => {}
            }
            replay.previous_count = 0;
            let poll = Poll::new(Kind::LaunchEvents);
            let launch = match replay.launches.launch(&replay.id, &replay.owner).await {
                Ok(Some(launch)) => launch,
                Ok(None) | Err(_) => return None,
            };
            if !launch_head(replay.after, launch.event_head) {
                return None;
            }
            let events = match replay
                .launches
                .launch_events(&replay.id, &replay.owner, replay.after, replay.limit)
                .await
            {
                Ok(events) => events,
                Err(_) => return None,
            };
            if !valid_page(&events, &replay.id, replay.after, replay.limit) {
                return None;
            }
            poll.complete(!events.is_empty());
            replay.previous_count = events.len();
            replay.buffered = events.into_iter().map(Into::into).collect();
        }
    })
}

// formal: core — Select the admission outcome from the account service response. | replay_rules::launch_standing
async fn require_standing(
    standing: &dyn layer2_core::account_deletion::AccountStanding,
    owner: &SubjectId,
) -> Result<(), CompanionProblem> {
    match launch_standing(standing.erasing(owner).await.ok()) {
        LaunchStanding::Admit => Ok(()),
        LaunchStanding::Erasing => Err(CompanionProblem::AccountDeletionInProgress),
        LaunchStanding::Unavailable => Err(CompanionProblem::Unavailable),
    }
}

// formal: core — Check the original identifier and every sequence in order. | replay_rules::launch_page_matches
fn valid_page(events: &[LaunchEvent], id: &LaunchId, after: u64, limit: u16) -> bool {
    let rows: Vec<_> = events
        .iter()
        .take(usize::from(limit) + 1)
        .map(|event| (event.launch_id.as_str(), event.seq))
        .collect();
    launch_page_matches(id.as_str(), &rows, after, limit)
}

// formal: no decision — Encode the original event and its sequence once.
fn sse_event(event: LaunchEventView) -> Event {
    let id = event.seq.to_string();
    let data = serde_json::to_string(&event)
        .expect("the closed Launch event wire projection always serializes");
    Event::default().id(id).data(data)
}

enum CompanionProblem {
    AccountDeletionInProgress,
    NotFound,
    InvalidQuery,
    CursorBeyondEnd { head: u64 },
    Unavailable,
}

impl IntoResponse for CompanionProblem {
    // formal: core — Render the selected refusal with its durable head only where applicable. | replay_rules::launch_problem
    fn into_response(self) -> Response {
        let (problem, slug, detail, code) = match self {
            Self::AccountDeletionInProgress => (
                LaunchProblem::Erasing,
                "account-deletion-in-progress",
                "Account deletion is in progress.",
                "account_deletion_in_progress",
            ),
            Self::NotFound => (
                LaunchProblem::Missing,
                "launch-not-found",
                "No Launch matches this request.",
                "launch_not_found",
            ),
            Self::InvalidQuery => (
                LaunchProblem::Invalid,
                "invalid-launch-event-query",
                "The Launch event stream parameters are not valid.",
                "invalid_launch_event_query",
            ),
            Self::CursorBeyondEnd { head } => (
                LaunchProblem::BeyondHead(head),
                "cursor-beyond-end",
                "The Launch event cursor is beyond the durable event log.",
                "cursor_beyond_end",
            ),
            Self::Unavailable => (
                LaunchProblem::Unavailable,
                "launch-store-unavailable",
                "The Launch store could not complete this operation.",
                "launch_store_unavailable",
            ),
        };
        let (status, head) = launch_problem(problem);
        let status = StatusCode::from_u16(status).expect("fixed problem status");
        let mut body = problem_document(status, slug, detail, code);
        if let (Some(head), Some(object)) = (head, body.as_object_mut()) {
            object.insert("head".into(), head.into());
        }
        problem_response(status, body)
    }
}
