use super::{Following, Uuid};
use crate::{
    conversation::{may_release_live_event, LiveAudience},
    replay_rules::{agent_tail_read, denied_frame, release_authorized, AgentTailRead, DeniedFrame},
    stream_telemetry::{self, Kind, Poll},
};
use axum::response::{
    sse::{Event, KeepAlive},
    IntoResponse, Response, Sse,
};
use layer2_core::sandbox::agent_event_read_diagnostics as read_diagnostics;
use std::{convert::Infallible, time::Duration};

// formal: core — Stop or recheck a denied frame and gate the public error on current authority. | replay_rules::denied_frame
pub(super) fn response(open: Following) -> Response {
    let approval_preference = open.approval_preference.clone();
    let trace_id = read_diagnostics::enabled().then(Uuid::new_v4);
    let stream = futures_util::stream::unfold(open, move |mut open| async move {
        loop {
            if let Some(frame) = open.pending.pop_front() {
                if !open.release(&frame).await {
                    match denied_frame(frame.live, open.state.event_wake, open.release_failed) {
                        DeniedFrame::Stop => return None,
                        DeniedFrame::Recheck => {
                            let result = open
                                .state
                                .reads
                                .validate_event_stream(&open.authorization)
                                .await;
                            if !release_authorized(Some(result)) {
                                return None;
                            }
                        }
                        DeniedFrame::Resume => {}
                    }
                    continue;
                }
                if let Some(fragment) = &frame.fragment {
                    // Release validation can await IO while the old owner retires.
                    if !fragment.is_current() {
                        open.pending.push_front(open.gap_frame(Some(1), "lagged"));
                        continue;
                    }
                    if !may_release_live_event(
                        LiveAudience::Resource(&open.authorization),
                        Some(fragment.kind),
                    ) {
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
            let tail = agent_tail_read(
                open.state.event_wake,
                open.follow,
                open.after,
                open.header.head,
                open.needs_catchup,
            );
            let (result, failure) = if tail == AgentTailRead::Observe {
                // Keep the nested replay future off the response poll stack.
                read_diagnostics::observe("tail_wait", Box::pin(open.wait_for_change())).await
            } else {
                if tail == AgentTailRead::Poll {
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
                let authorized = release_authorized(
                    crate::durable_recovery::read(
                        open.durable_recovery,
                        open.authorization.read_deadline(),
                        open.state.reads.validate_event_stream(&open.authorization),
                    )
                    .await,
                );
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
    approval_preference.headers(response.headers_mut());
    response
}
