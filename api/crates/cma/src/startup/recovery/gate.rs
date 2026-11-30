//! Publish a router and take request custody under the same process-drain latch.
use crate::{
    agent_manager::{relay::Relay, AgentManager, DrainCause},
    startup::admission::unavailable,
};
use axum::{
    body::{Body, Bytes},
    extract::{Request, State},
    http::{Method, StatusCode},
    response::Response,
    Router,
};
use http_body::{Frame, SizeHint};
use std::{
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

const HEADER_BUDGET: Duration = Duration::from_millis(1500);
const BOUNDED_REQUESTS: usize = 64;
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
    Serving(Arc<Generation>),
    Draining(Option<Arc<Relay>>),
}

pub(super) struct Generation {
    app: Router,
    manager: Option<Arc<AgentManager>>,
    relay: Option<Arc<Relay>>,
    requests: Arc<Semaphore>,
    dependency: Option<super::Dependency>,
    startup: Option<(u64, std::time::Instant)>,
    ready_observed: AtomicBool,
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

    pub(super) fn router(&self) -> Router {
        Router::new().fallback(dispatch).with_state(self.clone())
    }

    pub(super) fn publish(&self, generation: Arc<Generation>) -> bool {
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, Service::Waiting) || !generation.available() {
            return false;
        }
        *state = Service::Serving(generation);
        true
    }

    pub(super) fn withdraw(&self) {
        let mut state = self.state.lock().unwrap();
        if matches!(*state, Service::Serving(_)) {
            *state = Service::Waiting;
        }
    }

    pub(super) fn close(&self) {
        self.close_for(DrainCause::Shutdown);
    }

    pub(super) fn close_for(&self, cause: DrainCause) {
        let mut state = self.state.lock().unwrap();
        if !matches!(*state, Service::Draining(_)) {
            let relay = match &*state {
                Service::Serving(generation) => {
                    if let Some(manager) = &generation.manager {
                        manager.stop_admission();
                    }
                    generation.relay.clone()
                }
                _ => None,
            };
            *state = Service::Draining(relay);
            self.stop.send_replace(Some(Stop {
                deadline: Instant::now() + super::PRESTOP_LIMIT,
                cause,
            }));
        }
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

    pub(super) async fn drain(&self) -> Result<(), String> {
        self.close_for(DrainCause::PreStop);
        let mut done = self.done.subscribe();
        let confirmed = async {
            done.wait_for(Option::is_some)
                .await
                .is_ok_and(|result| *result == Some(true))
        };
        if matches!(
            tokio::time::timeout(super::PRESTOP_LIMIT, confirmed).await,
            Ok(true)
        ) {
            Ok(())
        } else {
            Err("Agent Manager shutdown did not confirm drain".into())
        }
    }

    pub(super) fn drained(&self, result: &Result<(), String>) {
        self.done.send_replace(Some(result.is_ok()));
    }

    fn admit(&self) -> Result<(Arc<Generation>, OwnedSemaphorePermit), &'static str> {
        let state = self.state.lock().unwrap();
        let generation = match &*state {
            Service::Waiting => return Err("startup"),
            Service::Draining(_) => return Err("draining"),
            Service::Serving(generation) => generation,
        };
        if !generation.available() {
            return Err("store");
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
            startup: None,
            ready_observed: AtomicBool::new(false),
        })
    }

    pub(super) fn with_startup(
        mut self: Arc<Self>,
        startup: (u64, std::time::Instant),
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("unpublished generation")
            .startup = Some(startup);
        self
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

async fn dispatch(State(gate): State<Gate>, request: Request) -> Response {
    let started = Instant::now();
    let inventory_route = inventory::route(&request);
    let (generation, permit) = match gate.admit() {
        Ok(admitted) => admitted,
        Err(reason) => {
            if let Some(route) = inventory_route {
                inventory::record_outcome(route, reason);
            }
            return gate.refuse(&request, reason);
        }
    };
    if matches!(*request.method(), Method::GET | Method::HEAD)
        && matches!(request.uri().path(), "/ready" | "/readyz")
    {
        let response = dispatch_admitted(generation.clone(), request, permit).await;
        let state = gate.state.lock().unwrap();
        return match &*state {
            Service::Serving(current)
                if Arc::ptr_eq(current, &generation) && current.available() =>
            {
                if response.status() == StatusCode::OK {
                    super::first_ready(generation.startup, &generation.ready_observed);
                }
                response
            }
            Service::Draining(_) => unavailable("draining"),
            _ => unavailable("store"),
        };
    }
    if generation.dependency.is_none() || !(inventory_route.is_some() || covered(&request)) {
        return dispatch_admitted(generation, request, permit).await;
    }
    let inventory_slot = if let Some(route) = inventory_route {
        let Ok(slot) = gate.inventory.clone().try_acquire_owned() else {
            return inventory::refuse(route, "capacity");
        };
        Some(slot)
    } else {
        None
    };
    let Ok(slot) = gate.bounded.clone().try_acquire_owned() else {
        if let Some(route) = inventory_route {
            return inventory::refuse(route, "capacity");
        }
        return unavailable("capacity");
    };
    // Retain generation custody through a disconnect so durable writes can settle.
    let inventory_generation = inventory_route.map(|route| (route, generation.clone()));
    let mut request = tokio::spawn(async move {
        let _slot = slot;
        let _inventory_slot = inventory_slot;
        dispatch_admitted(generation, request, permit).await
    });
    if let Some((route, generation)) = inventory_generation {
        return inventory::wait_for_headers(&gate, &generation, route, started, request).await;
    }
    match tokio::time::timeout_at(started + HEADER_BUDGET, &mut request).await {
        Ok(Ok(response)) => response,
        Ok(Err(_)) => unavailable("request"),
        Err(_) => unavailable("deadline"),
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
            let serve = layer1_public::request_custody::scope(permit.clone(), serve);
            super::dependency::SERVING
                .scope(dependency.clone(), serve)
                .await
        }
        None => serve.await,
    }
    .expect("router is infallible");
    if response.status().is_server_error() && !generation.available() {
        return unavailable("store");
    }
    let (parts, body) = response.into_parts();
    Response::from_parts(
        parts,
        Body::new(TrackedBody {
            body,
            _permit: permit,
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
}

impl http_body::Body for TrackedBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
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
mod tests {
    use super::*;
    use axum::{
        http::{HeaderMap, StatusCode},
        routing::{get, post},
    };
    use tokio::sync::Notify;

    async fn request(app: &Router, path: &str) -> Response {
        app.clone()
            .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test(start_paused = true)]
    async fn a_probe_in_flight_during_loss_cannot_reopen_admission() {
        let gate = Gate::new();
        let app = gate.router();
        let dependency = super::super::Dependency::default();
        let started = Instant::now();
        dependency.checked(started, true);
        let generation = Generation::new(
            Router::new().route("/api/v1/sandboxes", get(|| async { "ok" })),
            None,
            None,
            Some(dependency.clone()),
        );
        assert!(gate.publish(generation.clone()));
        assert_eq!(
            request(&app, "/api/v1/sandboxes").await.status(),
            StatusCode::OK
        );
        tokio::time::advance(Duration::from_millis(1)).await;
        dependency.connectivity_lost();
        dependency.checked(started, true);
        assert_eq!(
            request(&app, "/api/v1/sandboxes").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        dependency.checked(Instant::now(), true);
        assert_eq!(
            request(&app, "/api/v1/sandboxes").await.status(),
            StatusCode::OK
        );
        gate.close();
        assert!(!gate.publish(generation));
        assert_eq!(
            request(&app, "/api/v1/sandboxes").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test(start_paused = true)]
    async fn first_header_deadline_retains_work_and_a_response_body_retains_its_generation() {
        let gate = Gate::new();
        let app = gate.router();
        let dep = super::super::Dependency::default();
        dep.checked(Instant::now(), true);
        let complete = Arc::new(Notify::new());
        let work = complete.clone();
        let generation = Generation::new(
            Router::new()
                .route(
                    "/api/v1/agents",
                    post(move |headers: HeaderMap| async move {
                        assert_eq!(headers["idempotency-key"], "original-create-key");
                        work.notified().await;
                        "finished"
                    }),
                )
                .route("/stream", get(|| async { "body" })),
            None,
            None,
            Some(dep),
        );
        assert!(gate.publish(generation.clone()));
        let stream = request(&app, "/stream").await;
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method(Method::POST)
                    .uri("/api/v1/agents")
                    .header("idempotency-key", "original-create-key")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        gate.withdraw();
        assert!(generation.join(Instant::now()).await.is_err());
        complete.notify_one();
        tokio::task::yield_now().await;
        assert!(generation.join(Instant::now()).await.is_err());
        drop(stream);
        generation
            .join(Instant::now() + Duration::from_millis(10))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn quarantine_router_keeps_its_own_discovery_and_readiness_responses() {
        let gate = Gate::new();
        let app = gate.router();
        let generation = Generation::new(
            Router::new()
                .route("/api/v1/conformance", get(|| async { "discovery" }))
                .route("/ready", get(|| async { StatusCode::SERVICE_UNAVAILABLE })),
            None,
            None,
            None,
        );
        assert!(gate.publish(generation));
        assert_eq!(
            request(&app, "/api/v1/conformance").await.status(),
            StatusCode::OK
        );
        assert_eq!(
            request(&app, "/ready").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
}
