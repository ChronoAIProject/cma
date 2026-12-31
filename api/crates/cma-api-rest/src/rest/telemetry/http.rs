//! HTTP attempts and response-body observations, never durable work outcomes.
use crate::{
    stream_telemetry::{BodyEnd, CloseReason, Contract},
    HttpAttemptEffect, HttpBodyEffect, HttpBodyPoll, HttpBodyPollAction,
};
use axum::{
    body::{Body, Bytes},
    extract::{MatchedPath, Request},
    http::header,
    middleware::Next,
    response::Response,
};
use http_body::{Body as _, Frame, SizeHint};
use std::{
    pin::Pin,
    task::{Context, Poll},
    time::Instant,
};

mod context;
pub use context::RuntimePolicy as ContextRuntimePolicy;

// formal: core — Observe the original header and status, then apply the response observation plan. | http_observation_rules::http_event_stream_observation
pub async fn observe<A>(
    mut request: Request,
    next: Next,
    attribution: A,
    consumer: fn(&A) -> &'static str,
    protocol: fn(&str) -> &'static str,
) -> Response
where
    A: Clone + Send + Sync + 'static,
{
    let route = request
        .extensions()
        .get::<MatchedPath>()
        .map_or("unmatched", MatchedPath::as_str)
        .to_owned();
    let method = crate::http_observation_method(request.method().as_str());
    request.extensions_mut().insert(attribution.clone());
    let protocol = protocol(&route);
    let started = Instant::now();
    let mut attempt = Attempt {
        route: route.clone(),
        method,
        started,
        responded: false,
        attribution: attribution.clone(),
        consumer,
        protocol,
    };
    metrics::counter!("cma_http_attempts_total", "route" => route.clone(), "method" => method)
        .increment(1);
    metrics::gauge!("cma_http_in_flight", "route" => route.clone(), "method" => method)
        .increment(1.);
    let mut context_read = context::Read::start(&mut request, &route);
    let response = if let Some(read) = &context_read {
        read.scope(next.run(request)).await
    } else {
        next.run(request).await
    };
    if let Some(read) = &mut context_read {
        read.status = Some(response.status().as_u16());
    }
    attempt.responded = true;
    let status = response.status().as_u16().to_string();
    let consumer = consumer(&attribution);
    metrics::counter!("cma_http_classified_responses_total", "route" => route.clone(), "method" => method, "status" => status.clone(), "consumer" => consumer, "protocol" => protocol).increment(1);
    metrics::histogram!("cma_http_classified_headers_seconds", "route" => route.clone(), "method" => method, "consumer" => consumer, "protocol" => protocol).record(started.elapsed().as_secs_f64());
    metrics::counter!("cma_http_responses_total", "route" => route.clone(), "method" => method, "status" => status).increment(1);
    metrics::histogram!("cma_http_response_headers_seconds", "route" => route.clone(), "method" => method).record(started.elapsed().as_secs_f64());
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::as_bytes);
    let (sse, contract_observed) =
        crate::http_event_stream_observation(content_type, response.status().as_u16());
    let contract = response.extensions().get::<Contract>().cloned();
    let stream_kind = contract
        .as_ref()
        .map_or("unclassified_stream", |value| value.kind().label());
    if contract_observed {
        metrics::counter!("cma_sse_contract_opened_total", "stream_kind" => stream_kind, "consumer" => consumer, "protocol" => protocol).increment(1);
    }
    let (parts, body) = response.into_parts();
    let bytes = metrics::counter!("cma_http_response_body_bytes_total", "route" => route.clone(), "method" => method);
    let mut observed = ObservedBody {
        body,
        bytes,
        route,
        method,
        sse,
        contract_observed,
        contract,
        consumer,
        protocol,
        started,
        finished: false,
    };
    observed.observe_end();
    Response::from_parts(parts, Body::new(observed))
}

struct Attempt<A> {
    route: String,
    method: &'static str,
    started: Instant,
    responded: bool,
    attribution: A,
    consumer: fn(&A) -> &'static str,
    protocol: &'static str,
}
impl<A> Drop for Attempt<A> {
    // formal: core — Send the ordered metric observations using the existing consumer and clock. | http_observation_rules::http_attempt_finish
    fn drop(&mut self) {
        for effect in crate::http_attempt_finish(self.responded).into_iter().flatten() {
            match effect {
                HttpAttemptEffect::Classify => {
                    metrics::counter!("cma_http_classified_attempts_total", "route" => self.route.clone(), "method" => self.method, "consumer" => (self.consumer)(&self.attribution), "protocol" => self.protocol).increment(1);
                }
                HttpAttemptEffect::ReleaseInFlight => {
                    metrics::gauge!("cma_http_in_flight", "route" => self.route.clone(), "method" => self.method).decrement(1.);
                }
                HttpAttemptEffect::CountCancellation => {
                    metrics::counter!("cma_http_before_headers_cancelled_total", "route" => self.route.clone(), "method" => self.method).increment(1);
                }
                HttpAttemptEffect::ObserveCancellationTime => {
                    metrics::histogram!("cma_http_cancelled_before_headers_seconds", "route" => self.route.clone(), "method" => self.method).record(self.started.elapsed().as_secs_f64());
                }
            }
        }
    }
}

struct ObservedBody {
    body: Body,
    // Resolve the label set once, not on each SSE frame.
    bytes: metrics::Counter,
    route: String,
    method: &'static str,
    sse: bool,
    contract_observed: bool,
    contract: Option<Contract>,
    consumer: &'static str,
    protocol: &'static str,
    started: Instant,
    finished: bool,
}
impl ObservedBody {
    // formal: core — Observe the underlying body's terminal signal. | http_observation_rules::http_body_end_signal
    fn observe_end(&mut self) {
        if let Some(end) = crate::http_body_end_signal(self.body.is_end_stream()) {
            self.finish(end);
        }
    }

    // formal: core — Apply the proved metric order using the response evidence and observed clock. | http_observation_rules::http_body_finish_plan
    fn finish(&mut self, end: BodyEnd) {
        let Some((reason, effects)) =
            crate::http_body_finish_plan(self.finished, end, self.contract_observed, self.sse)
        else {
            return;
        };
        self.finished = true;
        for effect in effects.into_iter().flatten() {
            match effect {
                HttpBodyEffect::ContractClosed => {
                    let kind = self
                        .contract
                        .as_ref()
                        .map_or("unclassified_stream", |value| value.kind().label());
                    let semantic = self
                        .contract
                        .as_ref()
                        .map_or(CloseReason::UnclassifiedStream, |value| value.close_reason(end));
                    metrics::counter!("cma_sse_contract_closed_total", "stream_kind" => kind, "consumer" => self.consumer, "protocol" => self.protocol, "reason" => semantic.label()).increment(1);
                }
                HttpBodyEffect::BodyClosed => {
                    metrics::counter!("cma_http_body_closed_total", "route" => self.route.clone(), "method" => self.method, "reason" => reason).increment(1);
                }
                HttpBodyEffect::BodyLifetime => {
                    metrics::histogram!("cma_http_body_lifetime_seconds", "route" => self.route.clone(), "method" => self.method).record(self.started.elapsed().as_secs_f64());
                }
                HttpBodyEffect::SseClosed => {
                    metrics::counter!("cma_sse_observation_closed_total", "route" => self.route.clone(), "method" => self.method, "reason" => reason).increment(1);
                }
            }
        }
    }
}
impl http_body::Body for ObservedBody {
    type Data = Bytes;
    type Error = axum::Error;
    // formal: core — Read the HTTP frame and apply the poll plan in order. | http_observation_rules::http_body_poll
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let result = Pin::new(&mut self.body).poll_frame(cx);
        let observed = match &result {
            Poll::Pending => HttpBodyPoll::Pending,
            Poll::Ready(Some(Ok(frame))) => HttpBodyPoll::Frame {
                bytes: frame.data_ref().map(Bytes::len),
            },
            Poll::Ready(Some(Err(_))) => HttpBodyPoll::Error,
            Poll::Ready(None) => HttpBodyPoll::Exhausted,
        };
        let (bytes, action) = crate::http_body_poll(observed);
        if let Some(bytes) = bytes {
            self.bytes.increment(bytes as u64);
        }
        match action {
            HttpBodyPollAction::Wait => {}
            HttpBodyPollAction::CheckEnd => self.observe_end(),
            HttpBodyPollAction::FinishEof => self.finish(BodyEnd::Eof),
            HttpBodyPollAction::FinishError => self.finish(BodyEnd::Error),
        }
        result
    }
    // formal: no decision — Forward the underlying HTTP body's own EOF indication.
    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }
    // formal: no decision — Forward the underlying HTTP body's size hint unchanged.
    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}
impl Drop for ObservedBody {
    // formal: core — Execute the proved once-only metric plan for a dropped HTTP body. | http_observation_rules::http_body_finish_plan
    fn drop(&mut self) {
        self.finish(BodyEnd::Dropped);
    }
}

#[cfg(test)]
mod tests;
