//! Publish a router and take request custody under the same process-drain latch.
use crate::{
    agent_manager::{relay::Relay, shard_router::ShardRouter, AgentManager, DrainCause},
    startup::admission::{unavailable, PostDispatch, HEADER_BUDGET},
};
use axum::{
    body::{Body, Bytes},
    extract::{Request, State},
    http::{header::CONTENT_TYPE, Method, StatusCode},
    response::Response,
    Router,
};
use http_body::{Frame, SizeHint};
use std::{
    future::Future,
    pin::Pin,
    sync::{atomic::AtomicBool, Arc, Mutex},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    sync::{watch, OwnedSemaphorePermit, Semaphore},
    time::Instant,
};
use tower::ServiceExt as _;

mod inventory;
#[cfg(test)]
mod inventory_tests;
mod prestop;

const BOUNDED_REQUESTS: usize = 128;
const GENERATION_REQUESTS: u32 = 65_536;

#[derive(Clone)]
pub(super) struct Gate {
    state: Arc<Mutex<Service>>,
    done: watch::Sender<Option<bool>>,
    stop: watch::Sender<Option<Stop>>,
    bounded: Arc<Semaphore>,
    inventory: Arc<Semaphore>,
}

#[derive(Clone, Copy)]
struct Stop {
    deadline: Instant,
    cause: DrainCause,
}

enum Service {
    Waiting,
    Withdrawn,
    Serving(Arc<Generation>, Option<Instant>),
    Draining(Option<Arc<Relay>>),
}

pub(super) struct Generation {
    app: Router,
    manager: Option<Arc<AgentManager>>,
    relay: Option<Arc<Relay>>,
    requests: Arc<Semaphore>,
    dependency: Option<super::Dependency>,
    execution: Option<Execution>,
    ready_observed: AtomicBool,
    draining: watch::Sender<bool>,
}

struct Execution {
    startup: (u64, std::time::Instant),
    shard_router: Arc<ShardRouter>,
}

impl Gate {
    pub(super) fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(Service::Waiting)),
            done: watch::channel(None).0,
            stop: watch::channel(None).0,
            bounded: Arc::new(Semaphore::new(BOUNDED_REQUESTS)),
            inventory: Arc::new(Semaphore::new(inventory::REQUEST_LIMIT)),
        }
    }

    pub(super) fn router_for(&self, auth: &crate::auth::AuthMode) -> Router {
        let verification_budget = match auth {
            crate::auth::AuthMode::Provider { .. } => crate::auth::identity_retry::DEADLINE,
            crate::auth::AuthMode::Trusted { .. } => Duration::ZERO,
        };
        Router::new()
            .fallback(dispatch)
            .with_state((self.clone(), verification_budget))
    }

    #[cfg(test)]
    pub(super) fn router(&self) -> Router {
        self.router_for(&crate::auth::AuthMode::Trusted {
            subject: "fixture".into(),
        })
    }

    pub(super) fn publish(&self, generation: Arc<Generation>) -> bool {
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, Service::Waiting | Service::Withdrawn) || !generation.available() {
            return false;
        }
        *state = Service::Serving(generation, None);
        true
    }

    pub(super) fn withdraw(&self) {
        let mut state = self.state.lock().unwrap();
        if let Service::Serving(_, Some(_)) = &*state {
            self.close_locked(&mut state, DrainCause::PreStop);
        } else if let Service::Serving(generation, None) = &*state {
            generation.drain_placement();
            *state = Service::Withdrawn;
        }
    }

    pub(super) fn close(&self) {
        self.close_for(DrainCause::Shutdown);
    }

    pub(super) fn close_for(&self, cause: DrainCause) {
        self.close_locked(&mut self.state.lock().unwrap(), cause);
    }

    fn close_locked(&self, state: &mut Service, cause: DrainCause) {
        let (relay, announced) = match state {
            Service::Draining(_) => return,
            Service::Waiting | Service::Withdrawn => (None, None),
            Service::Serving(generation, announced) => {
                generation.drain_placement();
                if let Some(manager) = &generation.manager {
                    manager.stop_admission();
                }
                (generation.relay.clone(), *announced)
            }
        };
        *state = Service::Draining(relay);
        self.stop.send_replace(Some(Stop {
            deadline: announced.unwrap_or_else(Instant::now) + super::PRESTOP_LIMIT,
            cause,
        }));
    }

    pub(super) fn stopping(&self) -> bool {
        self.stop_deadline().is_some()
    }

    pub(super) fn stop_deadline(&self) -> Option<Instant> {
        self.stop.borrow().map(|stop| stop.deadline)
    }

    pub(super) fn stop_cause(&self) -> Option<DrainCause> {
        self.stop.borrow().map(|stop| stop.cause)
    }

    pub(super) async fn stopped(&self) {
        let _ = self.stop.subscribe().wait_for(Option::is_some).await;
    }

    pub(super) fn drained(&self, result: &Result<(), String>) {
        self.done.send_replace(Some(result.is_ok()));
    }

    fn admit(
        &self,
        readiness: bool,
    ) -> Result<(Arc<Generation>, OwnedSemaphorePermit), &'static str> {
        let mut state = self.state.lock().unwrap();
        let (generation, announced) = match &*state {
            Service::Waiting => return Err("startup"),
            Service::Withdrawn => return Err("withdrawn"),
            Service::Draining(_) => return Err("draining"),
            Service::Serving(generation, announced) => (generation, announced),
        };
        if !generation.available() {
            if announced.is_some() {
                self.close_locked(&mut state, DrainCause::PreStop);
            }
            return Err("store");
        }
        if let Some(at) = announced {
            if Instant::now() >= *at + prestop::PROPAGATION {
                self.close_locked(&mut state, DrainCause::PreStop);
                return Err("draining");
            }
            if readiness {
                return Err("draining");
            }
        }
        let permit = generation
            .requests
            .clone()
            .try_acquire_owned()
            .map_err(|_| "capacity")?;
        Ok((generation.clone(), permit))
    }

    fn refuse(&self, request: &Request, reason: &'static str) -> Response {
        let mut response = unavailable(reason);
        if let Service::Draining(Some(relay)) = &*self.state.lock().unwrap() {
            relay.mark_draining_file_read(request, &mut response);
        }
        response
    }
}

impl Generation {
    pub(super) fn new(
        app: Router,
        manager: Option<Arc<AgentManager>>,
        relay: Option<Arc<Relay>>,
        dependency: Option<super::Dependency>,
    ) -> Arc<Self> {
        Arc::new(Self {
            app,
            manager,
            relay,
            requests: Arc::new(Semaphore::new(GENERATION_REQUESTS as usize)),
            dependency,
            execution: None,
            ready_observed: AtomicBool::new(false),
            draining: watch::channel(false).0,
        })
    }

    pub(super) fn with_execution(
        mut self: Arc<Self>,
        startup: (u64, std::time::Instant),
        shard_router: Arc<ShardRouter>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("unpublished generation")
            .execution = Some(Execution {
            startup,
            shard_router,
        });
        self
    }

    pub(super) fn drain_placement(&self) {
        self.draining.send_replace(true);
        if let Some(execution) = &self.execution {
            execution.shard_router.drain();
        }
    }

    pub(super) async fn join(&self, until: Instant) -> Result<(), String> {
        if let Some(relay) = &self.relay {
            relay.drain_generation_tasks(until).await?;
        }
        // Withdrawal keeps admission closed while existing streams finish.
        let _all = tokio::time::timeout_at(until, self.requests.acquire_many(GENERATION_REQUESTS))
            .await
            .map_err(|_| "Generation requests did not quiesce")?;
        Ok(())
    }

    pub(super) fn available(&self) -> bool {
        self.dependency
            .as_ref()
            .is_none_or(super::Dependency::available)
            && self
                .manager
                .as_ref()
                .is_none_or(|manager| manager.is_ready())
    }
}

async fn dispatch(
    State((gate, verification_budget)): State<(Gate, Duration)>,
    mut request: Request,
) -> Response {
    let started = Instant::now();
    let inventory_route = inventory::route(&request);
    let readiness = matches!(*request.method(), Method::GET | Method::HEAD)
        && matches!(request.uri().path(), "/ready" | "/readyz");
    let (generation, permit) = match gate.admit(readiness) {
        Ok(admitted) => admitted,
        Err(reason) => {
            let route = if readiness {
                "readiness"
            } else if request.uri().path() == "/auth/session" {
                "session"
            } else {
                "other"
            };
            metrics::counter!("cma_generation_gate_refusals_total", "route" => route, "reason" => reason).increment(1);
            if !readiness && matches!(reason, "startup" | "withdrawn") {
                tracing::info!(parent: None, stage = "generation_admission", route, reason,
                    "Agent Manager refused a request before dispatch");
            }
            // Keep the established public refusal identical during recovery.
            let reason = if reason == "withdrawn" {
                "startup"
            } else {
                reason
            };
            if let Some(route) = inventory_route {
                inventory::record_outcome(route, reason);
            }
            return gate.refuse(&request, reason);
        }
    };
    if readiness {
        let response = dispatch_admitted(generation.clone(), request, permit).await;
        let state = gate.state.lock().unwrap();
        return match &*state {
            Service::Serving(current, None)
                if Arc::ptr_eq(current, &generation) && current.available() =>
            {
                if response.status() == StatusCode::OK {
                    super::first_ready(
                        generation
                            .execution
                            .as_ref()
                            .map(|execution| execution.startup),
                        &generation.ready_observed,
                    );
                }
                response
            }
            Service::Draining(_) | Service::Serving(_, Some(_)) => unavailable("draining"),
            _ => unavailable("store"),
        };
    }
    if generation.dependency.is_none() || !(inventory_route.is_some() || covered(&request)) {
        return dispatch_admitted(generation, request, permit).await;
    }
    let mut until = started + verification_budget + HEADER_BUDGET;
    // Lists have their own longer response deadline. Other provider routes
    // leave the handler budget intact even after waiting for a shared slot.
    let queue_until = if inventory_route.is_some() {
        until
    } else {
        started + verification_budget.max(HEADER_BUDGET)
    };
    let slots = match inventory::reserve(&gate, &generation, queue_until, inventory_route.is_some())
        .await
    {
        Ok(slots) => slots,
        Err(reason) => {
            if let Some(route) = inventory_route {
                return inventory::refuse(route, reason);
            }
            return unavailable(reason);
        }
    };
    let mut post_wait = None;
    if inventory_route.is_none() {
        if matches!(*request.method(), Method::GET | Method::HEAD) {
            // Single-resource reads and list reads share a response budget.
            // The handler uses the same absolute deadline to release its permit.
            until = started + inventory::HEADER_BUDGET;
            request
                .extensions_mut()
                .insert(crate::activity::ReadDeadline(until));
        } else if !verification_budget.is_zero() {
            post_wait = Some(PostDispatch::track(&mut request, until));
        }
    }
    // Retain generation custody through a disconnect so durable writes can settle.
    let inventory_generation = inventory_route.map(|route| (route, generation.clone()));
    let submission = post_wait.as_ref().map(Arc::downgrade);
    let mut request = tokio::spawn(async move {
        let _slots = slots;
        let dispatch = dispatch_admitted(generation, request, permit);
        match submission {
            Some(waiting) => {
                crate::auth::identity_retry::SubmissionDeadline::scope(waiting, dispatch).await
            }
            None => dispatch.await,
        }
    });
    if let Some((route, generation)) = inventory_generation {
        return inventory::wait_for_headers(&gate, &generation, route, started, request).await;
    }
    let deadline = async {
        match post_wait.as_ref() {
            Some(waiting) => {
                if let Some(dispatched) = waiting.expired().await {
                    tokio::time::sleep_until(dispatched + inventory::HEADER_BUDGET).await;
                }
            }
            None => tokio::time::sleep_until(until).await,
        }
    };
    tokio::select! {
        biased;
        response = &mut request => response.unwrap_or_else(|_| unavailable("request")),
        _ = deadline => unavailable("deadline"),
    }
}

async fn dispatch_admitted(
    generation: Arc<Generation>,
    request: Request,
    permit: OwnedSemaphorePermit,
) -> Response {
    let permit = Arc::new(permit);
    let serve = generation.app.clone().oneshot(request);
    let response = match &generation.dependency {
        Some(dependency) => {
            let serve = layer1_public::request_custody::scope_with_drain(
                permit.clone(),
                generation.draining.subscribe(),
                serve,
            );
            super::dependency::SERVING
                .scope(dependency.clone(), serve)
                .await
        }
        None => {
            layer1_public::request_custody::scope_with_drain(
                permit.clone(),
                generation.draining.subscribe(),
                serve,
            )
            .await
        }
    }
    .expect("router is infallible");
    if response.status().is_server_error() && !generation.available() {
        return unavailable("store");
    }
    let (parts, body) = response.into_parts();
    let is_sse = parts
        .headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().starts_with("text/event-stream"));
    let draining = is_sse.then(|| {
        let mut rx = generation.draining.subscribe();
        Box::pin(async move {
            let _ = rx.wait_for(|draining| *draining).await;
        }) as Pin<Box<dyn Future<Output = ()> + Send>>
    });
    Response::from_parts(
        parts,
        Body::new(TrackedBody {
            body,
            _permit: permit,
            draining,
        }),
    )
}

fn covered(request: &Request) -> bool {
    let path = request.uri().path();
    match *request.method() {
        Method::GET | Method::HEAD => {
            ["/api/v1/agents/", "/api/v1/agent-lifecycle/"]
                .iter()
                .any(|prefix| {
                    path.strip_prefix(prefix)
                        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
                })
        }
        Method::POST => matches!(
            path,
            "/api/v1/agents" | layer1_public::rest::creation_outcomes::LOOKUP_PATH
        ),
        _ => false,
    }
}

struct TrackedBody {
    body: Body,
    _permit: Arc<OwnedSemaphorePermit>,
    draining: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl http_body::Body for TrackedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        if let Some(draining) = self.draining.as_mut() {
            if draining.as_mut().poll(cx).is_ready() {
                return Poll::Ready(None);
            }
        }
        Pin::new(&mut self.body).poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod tests;

#[cfg(test)]
mod authenticated_read_tests;
