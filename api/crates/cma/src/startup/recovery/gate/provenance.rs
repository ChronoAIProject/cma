use super::{unavailable, Gate, Generation, Service};
use axum::{extract::Request, http::Method, response::Response};
use std::{sync::Arc, time::Duration};
use tokio::{
    task::JoinHandle,
    time::{self, Instant, MissedTickBehavior},
};

pub(super) const PATH: &str = "/api/v1/agents/provenance";
pub(super) const REQUEST_LIMIT: usize = 16;
const HEADER_BUDGET: Duration = Duration::from_secs(8);
// Poll only local state. The dependency monitor owns the probe notification.
const HEALTH_INTERVAL: Duration = Duration::from_millis(100);

pub(super) fn matches(request: &Request) -> bool {
    matches!(*request.method(), Method::GET | Method::HEAD) && request.uri().path() == PATH
}

pub(super) fn record_outcome(outcome: &'static str) {
    metrics::counter!("cma_provenance_gate_responses_total", "outcome" => outcome).increment(1);
}

pub(super) fn refuse(reason: &'static str) -> Response {
    record_outcome(reason);
    unavailable(reason)
}

fn unavailability(gate: &Gate, admitted: &Arc<Generation>) -> Option<&'static str> {
    match &*gate.state.lock().unwrap() {
        Service::Serving(current) if Arc::ptr_eq(current, admitted) => {
            (!admitted.available()).then_some("store")
        }
        Service::Draining(_) => Some("draining"),
        _ => Some("startup"),
    }
}

pub(super) async fn wait_for_headers(
    gate: &Gate,
    generation: &Arc<Generation>,
    started: Instant,
    mut handler: JoinHandle<Response>,
) -> Response {
    let deadline = started + HEADER_BUDGET;
    let timeout = time::sleep_until(deadline);
    tokio::pin!(timeout);
    // The 1.5-second boundary falls on this schedule. Local checks also catch
    // an expired readiness observation when there was no new probe result.
    let mut health = time::interval_at(started + HEALTH_INTERVAL, HEALTH_INTERVAL);
    health.set_missed_tick_behavior(MissedTickBehavior::Skip);
    loop {
        let result = tokio::select! {
            biased;
            () = &mut timeout => return refuse("deadline"),
            () = gate.stopped() => None,
            _ = health.tick() => None,
            result = &mut handler => Some(result),
        };
        if Instant::now() >= deadline {
            return refuse("deadline");
        }
        if let Some(reason) = unavailability(gate, generation) {
            return refuse(reason);
        }
        if let Some(result) = result {
            return match result {
                Ok(response) => {
                    record_outcome("handler");
                    response
                }
                Err(_) => refuse("request"),
            };
        }
    }
}
