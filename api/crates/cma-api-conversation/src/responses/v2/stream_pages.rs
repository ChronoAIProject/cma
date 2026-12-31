//! Paged Response observation and subscriber release checks.
use super::{
    error, projection,
    read_cycle::{
        custody, read_category, read_cycle, read_fault, recover_after_custody_loss,
        ObservationFailures, ReadFailure,
    },
    review, stream, ResponsesV2State,
};
use crate::replay_rules::{
    binding_release, observation_notice, page_action, page_reaches, page_refusal, page_retry,
    replay_fallback, BindingRelease, ObservationNotice, PageAction, PageFault, PageRetry,
    PageRetryHint, PageState, ResponseDispatch,
};
use crate::stream_telemetry::{CloseReason, Contract, ContractKind, Kind, Poll};
use axum::response::{sse::Event, Response};
use futures_util::stream::unfold;
use layer2_core::sandbox::{
    agent_io::{
        AgentResponseReading, CommandAdmissionError, CommandLedgerError, CommandOutputBinding,
        CommandReceiptView,
    },
    agent_observation::{durable_read_scope, AgentObservationSubscription, OBSERVATION_INTERVAL},
    AgentEventStreamAuthorization, AgentEventStreamHeader, AgentReadError,
};
use serde_json::Value;
use std::{collections::VecDeque, convert::Infallible, time::Duration};

#[path = "indexed_stream.rs"]
pub(super) mod indexed;
#[path = "stream_recovery.rs"]
mod recovery;
#[path = "stream_page_refresh.rs"]
mod refresh;

impl<'a> From<&'a CommandOutputBinding> for ResponseDispatch<'a> {
    // formal: no decision — Borrow all six dispatch fields, using the original operation discriminant.
    fn from(binding: &'a CommandOutputBinding) -> Self {
        Self {
            agent: binding.agent_id.as_str(),
            command: binding.command_id.as_str(),
            operation: binding.operation as u8,
            fence: binding.operation_sequence,
            turn: binding.turn_sequence,
            fenced_at: &binding.fenced_at,
        }
    }
}

// formal: core — Select the authorized fallback, current cursor and release checks on the paged stream. | replay_rules::page_action
pub(super) async fn open(
    state: ResponsesV2State,
    mut authorization: AgentEventStreamAuthorization,
    receipt: CommandReceiptView,
    after: Option<u64>,
    mut failures: ObservationFailures,
    prepare_bound_page: bool,
) -> Response {
    let Some(response_id) = receipt.response_id.as_ref().map(ToString::to_string) else {
        return error::unavailable();
    };
    let Some(next) = crate::replay_rules::initial_paged_replay(after) else {
        return error::field(
            "starting_after",
            "invalid_replay_cursor",
            "The replay cursor is out of range.",
        );
    };
    let mut observation = match state.reads.observe_output_stream(&mut authorization) {
        Ok(value) => value,
        Err(err) => {
            failures.record(
                "paged",
                next,
                ("subscription_open", read_category(&err)),
                "none",
                None,
                None,
            );
            return error::read(err);
        }
    };
    // Capture the ingress choice before the SSE body leaves its task scope.
    // Use the same bounded reads and cadence as after a read-owner handoff.
    let mut durable_recovery = replay_fallback(
        observation.as_ref(),
        authorization.is_personal_owner(),
        layer2_core::sandbox::agent_observation::durable_read_fallback(),
    );
    let deadline = authorization.read_deadline();
    if let Err(err) = state.reads.validate_event_stream(&authorization).await {
        durable_recovery =
            recover_after_custody_loss(&mut authorization, observation.as_ref(), &err);
        failures.record(
            "paged",
            next,
            ("header_read", read_category(&err)),
            custody(observation.as_ref()),
            durable_recovery.then_some("durable"),
            Some((deadline, authorization.revalidation_deadline())),
        );
        if !durable_recovery {
            return error::read(err);
        }
        observation = None;
        let Some(result) = crate::durable_recovery::read(
            true,
            deadline,
            state.reads.validate_event_stream(&authorization),
        )
        .await
        else {
            return error::read(err);
        };
        if let Err(err) = result {
            failures.record(
                "paged",
                next,
                ("header_read", read_category(&err)),
                "none",
                None,
                Some((deadline, authorization.revalidation_deadline())),
            );
            return error::read(err);
        }
    }
    let command_id = receipt.command_id.to_string();
    let evidence = Contract::new(ContractKind::ResponsesV2);
    let mut open = Open {
        evidence: evidence.clone(),
        failures,
        observation,
        durable_recovery,
        state,
        authorization,
        receipt,
        next,
        after,
        seen: None,
        pending: VecDeque::new(),
        terminal: false,
        failed: false,
        first: true,
        more: false,
        last: None,
        pagination_required: false,
        prepare_bound_page,
        buffered_binding: None,
    };
    if prepare_bound_page {
        if let Err(failure) = open.refresh().await {
            // A source-only failure has passed the read's release fence.
            if page_refusal(true, after, page_fault(&failure)) {
                return error::field(
                    "starting_after",
                    "invalid_replay_cursor",
                    "The cursor is ahead of this response's durable events.",
                );
            }
            return stream::http_error(failure);
        }
        if let Err(failure) = open.release_frame().await {
            return stream::http_error(failure);
        }
    }
    stream::response(
        unfold(open, |mut open| async move {
            loop {
                let action = page_action(PageState {
                    failed: open.failed,
                    first: open.first,
                    prepared: open.prepare_bound_page,
                    pending: open.pending.len(),
                    pagination: open.pagination_required,
                    terminal: open.terminal,
                    more: open.more,
                    after: open.after,
                    last: open.last,
                });
                if open.prepare_bound_page {
                    open.first = false;
                }
                match action {
                    PageAction::End => return None,
                    PageAction::InvalidCursor => return open.fail("invalid_replay_cursor"),
                    PageAction::Pagination => return open.fail("response_pagination_required"),
                    PageAction::Terminal => {
                        open.evidence.record(CloseReason::NormalTerminal);
                        return None;
                    }
                    PageAction::Frame => {
                        let event = open.pending.pop_front().expect("pending frame");
                        let sequence = event["sequence_number"]
                            .as_u64()
                            .expect("generated sequence");
                        let frame = crate::replay_rules::replay_frame(open.next, sequence);
                        if frame == crate::replay_rules::ReplayFrame::Duplicate {
                            continue;
                        }
                        let read_deadline = open.authorization.read_deadline();
                        match open.release_frame().await {
                            Ok(true) => {}
                            Ok(false) => continue,
                            Err(failure) => {
                                if let ReadFailure::Release(error) | ReadFailure::Header(error) =
                                    &failure
                                {
                                    if open.recover_after(
                                        "frame_authorization",
                                        error,
                                        read_deadline,
                                    ) {
                                        continue;
                                    }
                                }
                                open.evidence.record(failure.close_reason());
                                return open.fail(failure.stream_code());
                            }
                        }
                        let crate::replay_rules::ReplayFrame::Send(next) = frame else {
                            return open.fail(ReadFailure::Projection.stream_code());
                        };
                        open.next = next;
                        return Some((Ok(stream::sse(event)), open));
                    }
                    PageAction::Refresh => {}
                    PageAction::Wait => {
                        #[cfg(any(test, feature = "test-support"))]
                        open.state.wait_for_replay_refresh(open.next).await;
                        let interval = if open.durable_recovery {
                            OBSERVATION_INTERVAL
                        } else {
                            Duration::from_millis(250)
                        };
                        let wake = tokio::time::Instant::now() + interval;
                        let wake = open
                            .authorization
                            .revalidation_deadline()
                            .map_or(wake, |expires| expires.min(wake));
                        if let Some(observation) = &mut open.observation {
                            // Every notice checks current command state even if its
                            // durable log coordinate is unchanged.
                            if let Err(error) = observation.changed().await {
                                if open.recover_after("subscription_notice", &error, wake) {
                                    continue;
                                }
                                open.evidence.record(CloseReason::read(&error));
                                return open.fail("response_observation_unavailable");
                            }
                        } else {
                            tokio::time::sleep_until(wake).await;
                        }
                    }
                }
                let poll = (!open.first).then(|| Poll::new(Kind::ResponsesV2));
                let first = open.first;
                open.first = false;
                match open.refresh().await {
                    Ok(changed) => {
                        if first
                            && !crate::replay_rules::response_page_cursor(open.after, open.last)
                        {
                            return open.fail("invalid_replay_cursor");
                        }
                        if let Some(poll) = poll {
                            poll.complete(
                                changed
                                    && open.pending.back().is_some_and(|last| {
                                        page_reaches(open.next, last["sequence_number"].as_u64())
                                    }),
                            );
                        }
                    }
                    Err(failure) => {
                        open.evidence.record(failure.close_reason());
                        let code = if page_refusal(false, open.after, page_fault(&failure)) {
                            "invalid_replay_cursor"
                        } else {
                            failure.stream_code()
                        };
                        return open.fail(code);
                    }
                }
            }
        }),
        &response_id,
        &command_id,
        evidence,
    )
}

// formal: no decision — Project the source of the original invalid page failure.
fn page_fault(failure: &ReadFailure) -> PageFault {
    match failure {
        ReadFailure::Header(AgentReadError::InvalidPage) => PageFault::HeaderCursor,
        ReadFailure::Source(AgentReadError::InvalidPage) => PageFault::SourceCursor,
        _ => PageFault::Other,
    }
}

struct Seen {
    command: AgentResponseReading,
    header: AgentEventStreamHeader,
}

struct Open {
    evidence: Contract,
    failures: ObservationFailures,
    observation: Option<AgentObservationSubscription>,
    durable_recovery: bool,
    state: ResponsesV2State,
    authorization: AgentEventStreamAuthorization,
    receipt: CommandReceiptView,
    next: u64,
    after: Option<u64>,
    seen: Option<Seen>,
    pending: VecDeque<Value>,
    terminal: bool,
    failed: bool,
    first: bool,
    more: bool,
    last: Option<u64>,
    pagination_required: bool,
    prepare_bound_page: bool,
    buffered_binding: Option<CommandOutputBinding>,
}

impl Open {
    // formal: core — Apply the original single retry to the selected source, release or ledger observation. | replay_rules::page_retry
    async fn refresh(&mut self) -> Result<bool, ReadFailure> {
        let deadline = self.authorization.read_deadline();
        let grant_deadline = self.authorization.revalidation_deadline();
        let cycle = read_cycle(
            self,
            deadline,
            grant_deadline,
            move |open| {
                Box::pin(async move {
                    if open.durable_recovery {
                        crate::durable_recovery::read(
                            true,
                            deadline,
                            durable_read_scope(open.refresh_once()),
                        )
                        .await
                        .ok_or(ReadFailure::Deadline)?
                    } else {
                        open.refresh_once().await
                    }
                })
            },
            |open, failure, available| {
                let custody = custody(open.observation.as_ref());
                let hint = match failure {
                    ReadFailure::Header(error) => PageRetryHint::Header(error),
                    ReadFailure::Release(error) => PageRetryHint::Release(error),
                    ReadFailure::Source(error) => PageRetryHint::Source(read_fault(error)),
                    ReadFailure::SourceAndRelease { source, release } => {
                        PageRetryHint::SourceAndRelease {
                            source: read_fault(source),
                            release,
                        }
                    }
                    ReadFailure::Command(CommandAdmissionError::Ledger(
                        CommandLedgerError::Unavailable,
                    )) => PageRetryHint::LedgerUnavailable,
                    _ => PageRetryHint::Other,
                };
                let retry = match page_retry(available, open.observation.as_ref(), hint) {
                    PageRetry::Stop => false,
                    PageRetry::Recover(error) => open.resume_from_durable_history(error),
                    PageRetry::Resume => open.resume_from_durable(),
                    PageRetry::Recapture => true,
                };
                let diagnostic = failure.diagnostic();
                #[cfg(feature = "test-support")]
                if let (Some(starting_after), Some(failures)) =
                    (open.after, &open.state.replay_read_failures)
                {
                    failures.lock().unwrap().push(super::ReplayReadFailure {
                        request_id: open.failures.request_id(),
                        starting_after,
                        next: open.next,
                        stage: diagnostic.stage,
                        category: diagnostic.category,
                        retry,
                    });
                }
                open.failures.record(
                    "paged",
                    open.next,
                    diagnostic,
                    custody,
                    retry.then_some(if failure.advanced() {
                        "recapture"
                    } else {
                        "durable"
                    }),
                    Some((deadline, grant_deadline)),
                );
                retry
            },
        );
        let page = layer2_core::dependency_diagnostics::response_integrity::scope(cycle).await?;
        let Some(page) = page else { return Ok(false) };
        self.pending = page.pending;
        self.buffered_binding = page.binding;
        self.terminal = page.terminal;
        self.more = page.more;
        self.last = page.last;
        self.pagination_required = page.pagination_required;
        self.seen = page.seen;
        Ok(true)
    }

    // formal: core — Refuse a changed binding and rebuild a newly bound response at its original cursor. | replay_rules::binding_release
    async fn release_frame(&mut self) -> Result<bool, ReadFailure> {
        if self.observation.is_some() || self.durable_recovery {
            let (reading, _) = crate::durable_recovery::read(
                self.durable_recovery,
                self.authorization.read_deadline(),
                self.current_command(false),
            )
            .await
            .ok_or(ReadFailure::Deadline)??;
            match binding_release(
                self.buffered_binding.as_ref().map(ResponseDispatch::from),
                reading.output_binding.as_ref().map(ResponseDispatch::from),
            ) {
                BindingRelease::Send => return Ok(true),
                BindingRelease::Review => return Err(ReadFailure::ReviewRequired),
                BindingRelease::Refresh => {}
            }
            // Dispatch can bind a queued response before its created frame is
            // released. Prepare the bound page at the same undelivered cursor.
            self.buffered_binding = reading.output_binding;
            self.pending.clear();
            self.seen = None;
            self.terminal = false;
            self.pagination_required = false;
            self.more = true;
            return Ok(false);
        }
        self.state
            .reads
            .validate_event_stream(&self.authorization)
            .await
            .map_err(ReadFailure::Release)?;
        review::check(&self.state, &self.authorization, &self.receipt).await?;
        Ok(true)
    }

    // formal: core — Record the original terminal observation category without advancing the cursor. | replay_rules::observation_notice
    fn fail(mut self, code: &'static str) -> Option<(Result<Event, Infallible>, Self)> {
        self.evidence.record(
            if observation_notice(code) == ObservationNotice::Pagination {
                CloseReason::PaginationRequired
            } else {
                CloseReason::ServerError
            },
        );
        self.failed = true;
        self.observation = None;
        self.pending.clear();
        let event = stream::observation_error(self.next, code);
        // No durable id and no cursor advancement on dependency failures.
        Some((Ok(stream::sse(event)), self))
    }
}

struct PreparedRefresh {
    binding: Option<CommandOutputBinding>,
    pending: VecDeque<Value>,
    terminal: bool,
    more: bool,
    last: Option<u64>,
    pagination_required: bool,
    seen: Option<Seen>,
}
