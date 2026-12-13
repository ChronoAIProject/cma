use super::{unavailable, Gate, Generation, OwnedSemaphorePermit, Service};
use axum::{extract::Request, http::Method, response::Response};
use std::{sync::Arc, time::Duration};
use tokio::{
    task::JoinHandle,
    time::{self, Instant, MissedTickBehavior},
};

const AGENTS: &str = "/api/v1/agents";
const PROVENANCE: &str = "/api/v1/agents/provenance";
const SANDBOXES: &str = "/api/v1/sandboxes";
pub(super) const REQUEST_LIMIT: usize = 64;
const HEADER_BUDGET: Duration = Duration::from_secs(8);
// Poll only local state. The dependency monitor owns the probe notification.
const HEALTH_INTERVAL: Duration = Duration::from_millis(100);

pub(super) fn route(request: &Request) -> Option<&'static str> {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return None;
    }
    match request.uri().path() {
        AGENTS => Some(AGENTS),
        PROVENANCE => Some(PROVENANCE),
        SANDBOXES => Some(SANDBOXES),
        _ => None,
    }
}

pub(super) fn record_outcome(route: &'static str, outcome: &'static str) {
    metrics::counter!("cma_inventory_gate_responses_total", "route" => route, "outcome" => outcome)
        .increment(1);
}

pub(super) fn refuse(route: &'static str, reason: &'static str) -> Response {
    record_outcome(route, reason);
    unavailable(reason)
}

fn unavailability(gate: &Gate, admitted: &Arc<Generation>) -> Option<&'static str> {
    match &*gate.state.lock().unwrap() {
        Service::Serving(current, _) if Arc::ptr_eq(current, admitted) => {
            (!admitted.available()).then_some("store")
        }
        Service::Draining(_) => Some("draining"),
        _ => Some("startup"),
    }
}

pub(super) async fn reserve(
    gate: &Gate,
    generation: &Arc<Generation>,
    started: Instant,
    list: bool,
) -> Result<(OwnedSemaphorePermit, Option<OwnedSemaphorePermit>), &'static str> {
    // Lists queue before competing with detail reads and creates. Both waits
    // share a single deadline and remain cancellable until dispatch.
    let mut drain = generation.draining.subscribe();
    let until = started + super::HEADER_BUDGET;
    let acquire = async {
        let inventory = if list {
            Some(gate.inventory.clone().acquire_owned().await.ok()?)
        } else {
            None
        };
        Some((gate.bounded.clone().acquire_owned().await.ok()?, inventory))
    };
    let slot = tokio::select! {
        biased;
        _ = drain.wait_for(|draining| *draining) => None,
        _ = time::sleep_until(until) => None,
        permits = acquire => permits,
    };
    if let Some(reason) = unavailability(gate, generation) {
        return Err(reason);
    }
    slot.ok_or("capacity")
}

pub(super) async fn wait_for_headers(
    gate: &Gate,
    generation: &Arc<Generation>,
    route: &'static str,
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
            () = &mut timeout => return refuse(route, "deadline"),
            () = gate.stopped() => None,
            _ = health.tick() => None,
            result = &mut handler => Some(result),
        };
        if Instant::now() >= deadline {
            return refuse(route, "deadline");
        }
        if let Some(reason) = unavailability(gate, generation) {
            return refuse(route, reason);
        }
        if let Some(result) = result {
            return match result {
                Ok(response) => {
                    record_outcome(route, "handler");
                    response
                }
                Err(_) => refuse(route, "request"),
            };
        }
    }
}
