use super::{
    error, projection,
    read_cycle::{indexed_read_key, read_category, read_cycle, ObservationFailures, ReadFailure},
    review, ResponsesV2State, V2ResponseObject,
};
use crate::replay_rules::{
    legacy_start, observation_failure, observation_notice, receipt_read, replay_format,
    replay_opening, response_frame_id, ObservationNotice, ReceiptRead, ReplayOpening,
    ResponseFrameId, ResponseReceipt,
};
use crate::stream_telemetry::{self, CloseReason, Contract, ContractKind, Kind, Poll};
use axum::response::{
    sse::{Event, KeepAlive},
    IntoResponse, Response, Sse,
};
use futures_util::stream;
use layer2_core::sandbox::{
    agent_io::CommandReceiptView, AgentEventStreamAuthorization, AgentResponseObservation,
};
use serde_json::{json, Value};
use std::{collections::VecDeque, convert::Infallible, time::Duration};

impl<'a> From<&'a CommandReceiptView> for ResponseReceipt<'a> {
    // formal: no decision — Borrow all six original receipt fields.
    fn from(receipt: &'a CommandReceiptView) -> Self {
        Self {
            command: receipt.command_id.as_str(),
            agent: receipt.agent_id.as_str(),
            response: receipt.response_id.as_ref().map(|id| id.as_str()),
            admitted: &receipt.admitted_at,
            order: receipt.agent_order,
            cursor: receipt.event_cursor,
        }
    }
}

// formal: core — Preserve the original authorized read and retry only an advanced capture. | replay_rules::read_advanced
pub(super) async fn snapshot(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
) -> Result<(V2ResponseObject, bool), Response> {
    let mut authorization = authorization.clone();
    let _observation = state
        .reads
        .observe_output_stream(&mut authorization)
        .map_err(error::read)?;
    let mut context = (state, &authorization, receipt);
    read_cycle(
        &mut context,
        authorization.read_deadline(),
        authorization.revalidation_deadline(),
        |context| Box::pin(snapshot_mode(context.0, context.1, context.2, true)),
        |_, failure, available| available && failure.advanced(),
    )
    .await
    .map_err(http_error)
}

// formal: core — Require the original receipt before reading the bound or unbound history. | replay_rules::receipt_read
async fn snapshot_mode(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
    indexed_allowed: bool,
) -> Result<(V2ResponseObject, bool), ReadFailure> {
    let id = receipt.response_id.as_ref().ok_or(ReadFailure::Receipt)?;
    let reading = state
        .commands
        .response_for_stream(authorization, id)
        .await
        .map_err(ReadFailure::Command)?;
    if receipt_read(receipt.into(), (&reading.command.receipt).into(), false)
        != ReceiptRead::Continue
    {
        return Err(ReadFailure::Receipt);
    }
    review::check(state, authorization, receipt).await?;
    let history = if let Some(binding) = reading.output_binding.as_ref() {
        let turn = binding.turn_sequence;
        let origin = state.agent_page_origin.clone();
        let indexed_reading = reading.clone();
        let key = indexed_read_key(&reading, None, authorization)?;
        let observation = if indexed_allowed {
            state
                .reads
                .read_response_observation(
                    authorization,
                    turn,
                    Some(key),
                    Some(binding),
                    move |source| {
                        Box::pin(async move {
                            projection::indexed::complete(source, &origin, indexed_reading).await
                        })
                    },
                )
                .await
        } else {
            state
                .reads
                .read_response_stream_page(authorization, turn, key, false, Some(binding), |_| {
                    Box::pin(async {
                        Err(layer2_core::sandbox::AgentReadError::Unavailable(
                            "source format changed; reconnect at the same durable cursor".into(),
                        ))
                    })
                })
                .await
        }
        .map_err(ReadFailure::from)?;
        match observation {
            AgentResponseObservation::Indexed(result) => {
                review::check(state, authorization, receipt).await?;
                return result
                    .map(|response| (response, true))
                    .ok_or(ReadFailure::Pagination);
            }
            AgentResponseObservation::Legacy(history) => history,
        }
    } else {
        state
            .reads
            .read_unbound_response_snapshot(authorization)
            .await
            .map_err(ReadFailure::from)?
    };
    let bound = reading.command.turn_sequence.is_some();
    let response = super::shared_projection::project(state, reading, &history)
        .ok_or(ReadFailure::Projection)?;
    state
        .reads
        .validate_event_stream(authorization)
        .await
        .map_err(ReadFailure::Release)?;
    review::check(state, authorization, receipt).await?;
    Ok((response, bound))
}

// formal: core — Route the original selected command, read, review or pagination refusal. | replay_rules::read_action
pub(super) fn http_error(failure: ReadFailure) -> Response {
    use crate::replay_rules::{read_action, ReadAction};
    match read_action(failure) {
        ReadAction::Command(error) => error::admission(error),
        ReadAction::Read(error) => error::read(error),
        ReadAction::Page => pagination_required(),
        ReadAction::Review => review::conflict(),
        ReadAction::Deadline | ReadAction::Expired | ReadAction::Server => error::unavailable(),
    }
}

// formal: core — Recapture only an advanced source within the original retry budget. | replay_rules::read_advanced
async fn legacy_refresh(
    state: &ResponsesV2State,
    authorization: &AgentEventStreamAuthorization,
    receipt: &CommandReceiptView,
    next: u64,
    failures: &mut ObservationFailures,
) -> Result<PreparedLegacy, ReadFailure> {
    struct Context<'a> {
        state: &'a ResponsesV2State,
        authorization: &'a AgentEventStreamAuthorization,
        receipt: &'a CommandReceiptView,
        failures: &'a mut ObservationFailures,
    }
    let deadline = authorization.read_deadline();
    let grant_deadline = authorization.revalidation_deadline();
    let mut context = Context {
        state,
        authorization,
        receipt,
        failures,
    };
    let cycle = read_cycle(
        &mut context,
        deadline,
        grant_deadline,
        |context| {
            Box::pin(async {
                let (response, bound) =
                    snapshot_mode(context.state, context.authorization, context.receipt, false)
                        .await?;
                Ok(PreparedLegacy {
                    pending: projection::events(&response, bound).into(),
                    terminal: response.terminal(),
                    response_id: response.id,
                })
            })
        },
        |context, failure, available| {
            let retry = available && failure.advanced();
            context.failures.record(
                "legacy",
                next,
                failure.diagnostic(),
                "none",
                retry.then_some("recapture"),
                Some((deadline, grant_deadline)),
            );
            retry
        },
    );
    layer2_core::dependency_diagnostics::response_integrity::scope(cycle).await
}

struct PreparedLegacy {
    pending: VecDeque<Value>,
    terminal: bool,
    response_id: String,
}

// formal: core — Probe a shared bound reader, then apply the original preflight and format rules. | replay_rules::replay_opening
pub(super) async fn open(
    state: ResponsesV2State,
    authorization: AgentEventStreamAuthorization,
    receipt: CommandReceiptView,
    after: Option<u64>,
    known_bound: Option<bool>,
    mut failures: ObservationFailures,
) -> Response {
    let opening = replay_opening(
        state.reads.shared_observation_enabled(),
        layer2_core::sandbox::agent_observation::observation_agent(),
        known_bound,
    );
    if opening == ReplayOpening::Probe
        && matches!(
            state.reads.output_is_indexed(&authorization).await,
            Ok(true)
        )
    {
        return super::stream_pages::open(state, authorization, receipt, after, failures, true)
            .await;
    }
    if let Err(failure) = review::check_with_preflight(
        &state,
        &authorization,
        &receipt,
        opening != ReplayOpening::Queued,
    )
    .await
    {
        return http_error(failure);
    }
    // Queued responses are not bound to a runtime turn and cannot contain
    // output. Avoid probing the output format and scanning the Agent log just
    // to construct their response.created frame; snapshot_mode still reads
    // the current Agent and applies the final authority fence.
    if opening != ReplayOpening::Preflight {
        // The response may bind after admission. Start with the metadata-only
        // header path, then let stream_pages select indexed or legacy output
        // from the first bound observation instead of freezing legacy routing.
        return super::stream_pages::open(state, authorization, receipt, after, failures, false)
            .await;
    }
    let next = after.map_or(0, |after| after.saturating_add(1));
    let read_deadline = authorization.read_deadline();
    let indexed = match state.reads.output_is_indexed(&authorization).await {
        Ok(indexed) => indexed,
        Err(value) => {
            failures.record(
                "format",
                next,
                ("source_format", read_category(&value)),
                "none",
                None,
                Some((read_deadline, authorization.revalidation_deadline())),
            );
            return error::read(value);
        }
    };
    if replay_format(state.paged_events, indexed) {
        return super::stream_pages::open(state, authorization, receipt, after, failures, false)
            .await;
    }
    let initial = match legacy_refresh(&state, &authorization, &receipt, next, &mut failures).await
    {
        Ok(value) => value,
        Err(error) => return http_error(error),
    };
    open_legacy(state, authorization, receipt, after, initial, failures)
}

// formal: core — Validate the original cursor and release each durable frame at most once. | replay_rules::legacy_start
fn open_legacy(
    state: ResponsesV2State,
    authorization: AgentEventStreamAuthorization,
    receipt: CommandReceiptView,
    after: Option<u64>,
    initial: PreparedLegacy,
    failures: ObservationFailures,
) -> Response {
    let Some(next) = legacy_start(after, initial.pending.len() as u64) else {
        return error::field(
            "starting_after",
            "invalid_replay_cursor",
            "The cursor is ahead of this response's durable events.",
        );
    };
    let response_id = initial.response_id;
    let command_id = receipt.command_id.to_string();
    let evidence = Contract::new(ContractKind::ResponsesV2);
    let open = Open {
        evidence: evidence.clone(),
        failures,
        state,
        authorization,
        receipt,
        next,
        pending: initial.pending,
        terminal: initial.terminal,
        failed: false,
    };
    let body = stream::unfold(open, |mut open| async move {
        loop {
            if let Some(event) = open.pending.pop_front() {
                let sequence = event["sequence_number"]
                    .as_u64()
                    .expect("event sequence is generated");
                let frame = crate::replay_rules::replay_frame(open.next, sequence);
                if frame == crate::replay_rules::ReplayFrame::Duplicate {
                    continue;
                }
                // A buffered frame gets its own policy/deadline check after any
                // consumer backpressure; polling never renews the authority.
                let read_deadline = open.authorization.read_deadline();
                if let Err(error) = open
                    .state
                    .reads
                    .validate_event_stream(&open.authorization)
                    .await
                {
                    open.failures.record(
                        "legacy",
                        open.next,
                        ("frame_authorization", read_category(&error)),
                        "none",
                        None,
                        Some((read_deadline, open.authorization.revalidation_deadline())),
                    );
                    open.evidence.record(CloseReason::read(&error));
                    return open.fail("response_observation_unavailable");
                }
                if let Err(failure) =
                    review::check(&open.state, &open.authorization, &open.receipt).await
                {
                    open.evidence.record(failure.close_reason());
                    return open.fail(failure.stream_code());
                }
                let crate::replay_rules::ReplayFrame::Send(next) = frame else {
                    return open.fail(ReadFailure::Projection.stream_code());
                };
                open.next = next;
                return Some((Ok::<_, Infallible>(sse(event)), open));
            }
            if open.terminal || open.failed {
                if !open.failed {
                    open.evidence.record(CloseReason::NormalTerminal);
                }
                return None;
            }
            #[cfg(any(test, feature = "test-support"))]
            open.state.wait_for_replay_refresh(open.next).await;
            let wake = tokio::time::Instant::now() + Duration::from_millis(250);
            let wake = open
                .authorization
                .revalidation_deadline()
                .map_or(wake, |expires| expires.min(wake));
            tokio::time::sleep_until(wake).await;
            let poll = Poll::new(Kind::ResponsesV2);
            match legacy_refresh(
                &open.state,
                &open.authorization,
                &open.receipt,
                open.next,
                &mut open.failures,
            )
            .await
            {
                Ok(page) => {
                    open.terminal = page.terminal;
                    open.pending = page.pending;
                    // Projection sequences increase monotonically; inspect only the tail.
                    poll.complete(open.pending.back().is_some_and(|event| {
                        event["sequence_number"]
                            .as_u64()
                            .is_some_and(|seq| seq >= open.next)
                    }));
                }
                Err(failure) => {
                    open.evidence.record(failure.close_reason());
                    return open.fail(failure.stream_code());
                }
            }
        }
    });
    response(body, &response_id, &command_id, evidence)
}

// formal: no decision — Return the fixed pagination refusal and response guidance.
pub(super) fn pagination_required() -> Response {
    error::field("output","response_pagination_required",
        "The complete response exceeds the result budget. Read its /output pages and /events replay; output was not truncated.")
}

// formal: no decision — Render the original authorized stream with its fixed response headers.
pub(super) fn response(
    body: impl futures_util::Stream<Item = Result<Event, Infallible>> + Send + 'static,
    response_id: &str,
    command_id: &str,
    evidence: Contract,
) -> Response {
    let mut response = Sse::new(stream_telemetry::observe(body, Kind::ResponsesV2))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response();
    response.extensions_mut().insert(evidence);
    let headers = response.headers_mut();
    headers.insert("cache-control", "no-cache, no-store".parse().unwrap());
    headers.insert("x-accel-buffering", "no".parse().unwrap());
    headers.insert(
        "x-cma-response-id",
        response_id.parse().expect("server response identity"),
    );
    headers.insert(
        "x-cma-command-id",
        command_id.parse().expect("server command identity"),
    );
    headers.insert("link", "</api/v2>; rel=\"service-desc\"".parse().unwrap());
    response
}
struct Open {
    evidence: Contract,
    failures: ObservationFailures,
    state: ResponsesV2State,
    authorization: AgentEventStreamAuthorization,
    receipt: CommandReceiptView,
    next: u64,
    pending: VecDeque<Value>,
    terminal: bool,
    failed: bool,
}
impl Open {
    // formal: core — Emit at most one observation failure on the legacy stream. | replay_rules::observation_failure
    fn fail(mut self, code: &'static str) -> Option<(Result<Event, Infallible>, Self)> {
        let code = observation_failure(self.failed, code)?;
        self.evidence.record(CloseReason::ServerError);
        self.failed = true;
        self.pending.clear();
        // Observation failure cannot change or fabricate the admitted command's
        // durable outcome. Reconnect/retrieve under fresh current authorization.
        let event = observation_error(self.next, code);
        Some((Ok(sse(event)), self))
    }
}
// formal: core — Render the selected review, pagination or reconnect guidance. | replay_rules::observation_notice
pub(super) fn observation_error(next: u64, code: &'static str) -> Value {
    let message = match observation_notice(code) {
        ObservationNotice::Review => review::MESSAGE,
        ObservationNotice::Pagination => "The response exceeds the result budget. Read its /output pages; output was not truncated.",
        ObservationNotice::Ended => "Response observation ended. Retrieve or reconnect with current authorization.",
    };
    json!({"type":"error","sequence_number":next,"code":code,"message":message,"param":null})
}
// formal: core — Give every durable event its original number and leave observation failures unnumbered. | replay_rules::response_frame_id
pub(super) fn sse(event: Value) -> Event {
    let kind = event["type"].as_str().unwrap();
    let mut result = Event::default().event(kind);
    // Only durable events carry replay IDs. Observation errors are connection
    // events and must never advance the reconnect cursor past future output.
    match response_frame_id(kind, event["sequence_number"].as_u64()) {
        ResponseFrameId::Unnumbered => {}
        ResponseFrameId::Number(number) => result = result.id(number.to_string()),
        ResponseFrameId::Invalid => panic!("generated event is missing its sequence number"),
    }
    result.json_data(event).expect("generated event is JSON")
}
