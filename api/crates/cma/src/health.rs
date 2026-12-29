//! Process liveness and cached store/local execution capability readiness.

use layer2_core::diagnostic_context::DiagnosticContext;
use std::{sync::Arc, time::Duration};

use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use cma_kit_mongo::readiness::{classify, Readiness};
use layer2_core::StoreError;
use tokio::{sync::watch, time::Instant};

use crate::{
    readiness_diagnostics::{self, Attempt, Recorder},
    store::MongoStores,
};

// Includes server selection, checkout and ping; below the kubelet's 3 s budget.
const CHECK_DEADLINE: Duration = Duration::from_secs(2);
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
const MAX_CHECK_AGE: Duration = Duration::from_secs(5);

mod build_info;
pub(crate) use build_info::print_build_info;
pub(crate) fn build_info_router() -> Router {
    build_info::router()
}

#[async_trait::async_trait]
pub trait ReadinessProbe: Send + Sync {
    /// The read-only check must release its resources when dropped. Cancelling
    /// a write would leave an ambiguous outcome.
    async fn ping(&self) -> Result<(), StoreError>;
}

#[derive(Clone)]
pub(crate) struct CompletedCheck {
    pub(crate) started: Instant,
    completed: Instant,
    checked_at: String,
    duration_ms: u128,
    failure: Option<&'static str>,
    diagnostic_check: u64,
}

impl CompletedCheck {
    pub(crate) fn success(started: Instant) -> Self {
        let completed = Instant::now();
        Self {
            started,
            completed,
            checked_at: layer2_core::rfc3339_at(std::time::SystemTime::now()),
            duration_ms: completed.duration_since(started).as_millis(),
            failure: None,
            diagnostic_check: 0,
        }
    }
}

type CheckState = watch::Receiver<Option<CompletedCheck>>;

#[derive(Clone)]
struct HealthState {
    store: CheckState,
    workers: Option<crate::worker_supervision::Workers>,
    diagnostics: Option<Arc<Recorder>>,
    backend_free: bool,
    runtime_release: Option<Arc<releases::Proof>>,
    startup_check: Option<Instant>,
}

#[cfg(test)]
pub fn router(probe: Arc<dyn ReadinessProbe>) -> Router {
    router_with_diagnostics(probe, readiness_diagnostics::configured())
}

pub(crate) fn router_with_workers(
    probe: Arc<dyn ReadinessProbe>,
    workers: crate::worker_supervision::Workers,
    runtime_release: Option<Arc<releases::Proof>>,
) -> Router {
    monitored(
        probe,
        Some(workers),
        false,
        readiness_diagnostics::configured(),
        runtime_release,
    )
}

pub(crate) fn backend_free_router(probe: Arc<dyn ReadinessProbe>) -> Router {
    monitored(probe, None, true, readiness_diagnostics::configured(), None)
}

#[cfg(test)]
fn router_with_diagnostics(
    probe: Arc<dyn ReadinessProbe>,
    diagnostics: Option<Arc<Recorder>>,
) -> Router {
    monitored(probe, None, false, diagnostics, None)
}

fn monitored(
    probe: Arc<dyn ReadinessProbe>,
    workers: Option<crate::worker_supervision::Workers>,
    backend_free: bool,
    diagnostics: Option<Arc<Recorder>>,
    runtime_release: Option<Arc<releases::Proof>>,
) -> Router {
    let recovery = crate::startup::Dependency::current();
    let seed = recovery
        .as_ref()
        .and_then(crate::startup::Dependency::initial_check);
    let startup_check = seed.as_ref().map(|check| check.started);
    let (result, state) = watch::channel(seed);
    // The sender owns no receiver. Dropping the last router cancels the check
    // and stops the worker, including during checkout or an unanswered ping.
    tokio::spawn(
        DiagnosticContext::background("health_monitor").scope(monitor(
            probe,
            result,
            diagnostics.clone(),
            recovery,
        )),
    );
    health_routes(HealthState {
        store: state,
        workers,
        diagnostics,
        backend_free,
        runtime_release,
        startup_check,
    })
}

#[cfg(test)]
fn routes(state: CheckState, diagnostics: Option<Arc<Recorder>>) -> Router {
    health_routes(HealthState {
        store: state,
        workers: None,
        diagnostics,
        backend_free: false,
        runtime_release: None,
        startup_check: None,
    })
}

fn health_routes(state: HealthState) -> Router {
    Router::new()
        .route("/livez", get(liveness))
        .route("/ready", get(readiness))
        .route("/readyz", get(readiness))
        .with_state(state)
        .merge(build_info::router())
}

pub(crate) fn pointer_release_source(
    stores: &MongoStores,
    config: &crate::config::Config,
) -> Result<Option<Arc<releases::Proof>>, String> {
    let following = config
        .runtime
        .runtime_pointer
        .as_ref()
        .is_some_and(|pointer| pointer.can_follow());
    if !following {
        return Ok(None);
    }
    releases::Proof::configured(stores).map(|proof| proof.map(Arc::new))
}

async fn monitor(
    probe: Arc<dyn ReadinessProbe>,
    result: watch::Sender<Option<CompletedCheck>>,
    diagnostics: Option<Arc<Recorder>>,
    recovery: Option<crate::startup::Dependency>,
) {
    let mut scheduled = Instant::now();
    tokio::select! {
        biased;
        _ = result.closed() => (),
        _ = async {
            loop {
                let started = Instant::now();
                let mut attempt = Attempt::start(diagnostics.clone(), scheduled, CHECK_DEADLINE);
                let failure = match attempt.check_future(probe.ping()).await {
                    Ok(Ok(())) => None,
                    Ok(Err(StoreError::Malformed(_))) if recovery.is_some() => {
                        if let Some(recovery) = &recovery {
                            recovery.incompatible();
                        }
                        Some("unavailable")
                    }
                    Ok(Err(_)) => Some("unavailable"),
                    Err(_) => Some("deadline"),
                };
                let completed = Instant::now();
                if let Some(recovery) = &recovery {
                    recovery.checked(started, failure.is_none());
                }
                metrics::gauge!("cma_readiness_check_success").set(if failure.is_none() { 1. } else { 0. });
                metrics::gauge!("cma_readiness_check_timestamp_seconds").set(crate::telemetry::timestamp());
                metrics::histogram!("cma_readiness_check_seconds", "outcome" => failure.unwrap_or("ready"))
                    .record(completed.duration_since(started).as_secs_f64());
                let check = CompletedCheck {
                    started,
                    completed,
                    checked_at: layer2_core::rfc3339_at(std::time::SystemTime::now()),
                    duration_ms: completed.duration_since(started).as_millis(),
                    failure,
                    diagnostic_check: attempt.check(),
                };
                let changed = result.borrow().as_ref()
                    .is_none_or(|previous| previous.failure != failure);
                if changed && diagnostics.is_none() {
                    tracing::info!(
                        serving_capacity = failure.is_none(),
                        duration_ms = check.duration_ms as u64,
                        reason = failure.unwrap_or("ready"),
                        "readiness dependency state changed"
                    );
                }
                if diagnostics.is_none() { tracing::debug!(
                    duration_ms = check.duration_ms as u64,
                    reason = failure.unwrap_or("ready"),
                    "readiness dependency check completed"
                ); }
                result.send_replace(Some(check));
                attempt.finish(failure.unwrap_or("ready"));
                if changed {
                    if let Some(diagnostics) = &diagnostics {
                        diagnostics.state_changed(failure.unwrap_or("ready"), completed.duration_since(started).as_millis() as u64);
                    }
                }
                // Delay after completion: no overlapping attempts or catch-up
                // ticks, regardless of the number of incoming health requests.
                scheduled = Instant::now() + CHECK_INTERVAL;
                if let Some(recovery) = &recovery {
                    tokio::select! {
                        () = tokio::time::sleep(CHECK_INTERVAL) => (),
                        () = recovery.probe_requested() => (),
                    }
                } else {
                    tokio::time::sleep(CHECK_INTERVAL).await;
                }
            }
        } => (),
    }
}

pub(crate) async fn liveness() -> &'static str {
    "ok"
}

async fn readiness(State(state): State<HealthState>, headers: HeaderMap) -> Response {
    let check = state.store.borrow().clone();
    let age = check.as_ref().map(|check| check.completed.elapsed());
    let observation = check
        .as_ref()
        .zip(age)
        .map(|(check, age)| (age.as_nanos(), check.failure));
    let failure = match classify(observation, MAX_CHECK_AGE.as_nanos()) {
        Readiness::Pending => Some("pending"),
        Readiness::Stale => Some("stale"),
        Readiness::Failed(reason) => Some(reason),
        Readiness::Ready => None,
    };
    let workers = state
        .workers
        .as_ref()
        .map(|workers| workers.snapshot())
        .unwrap_or_default();
    let execution_available = workers.iter().all(|worker| {
        worker.available()
            || (worker.state == "starting"
                && state
                    .startup_check
                    .is_some_and(|start| start.elapsed() < MAX_CHECK_AGE))
    });
    let ready = failure.is_none() && execution_available;
    if let Some(diagnostics) = &state.diagnostics {
        // Response evidence must include worker refusal even after a healthy ping.
        // Keep a dependency failure's more specific phase reason when both fail.
        diagnostics.response(
            check.as_ref().map_or(0, |c| c.diagnostic_check),
            failure.unwrap_or(if execution_available {
                "ready"
            } else {
                "workers"
            }),
            age,
            check.as_ref().map_or(0, |c| {
                c.duration_ms.saturating_mul(1000).min(u128::from(u64::MAX)) as u64
            }),
        );
    }
    let mut body = serde_json::json!({
        "status": if ready { "ready" } else { "not-ready" },
        "reason": if failure.is_some() { Some("store") } else if !execution_available { Some("workers") } else { None },
        "workers": workers,
        "dependency": {
            "checked_at": check.as_ref().map(|check| &check.checked_at),
            "age_ms": age.map(|age| age.as_millis()),
            "duration_ms": check.as_ref().map(|check| check.duration_ms),
            "reason": failure,
        },
    });
    if state.backend_free {
        body["sandbox"] = serde_json::json!({ "available": false });
    }
    if headers.contains_key(releases::CHALLENGE) {
        return match state.runtime_release {
            Some(proof) => proof.observe(&headers, ready).await,
            None => StatusCode::NOT_FOUND.into_response(),
        };
    }
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        Json(body),
    )
        .into_response()
}

mod releases;

#[cfg(test)]
mod discovery_tests;
#[cfg(test)]
mod gateway_tests;
#[cfg(test)]
mod mongo_fixture;
#[cfg(test)]
mod mongo_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod diagnostic_tests;
