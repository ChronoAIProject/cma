//! Compose the application effects for the Conversation Service relay.
#[path = "authentication_host.rs"]
mod authentication;
mod control {
    use super::{PROOF, Relay, authentication};
    use axum::{
        extract::Request,
        http::{HeaderMap, Method},
    };
    use cma_conversation_service::relay_control::{self, DrainHost};
    use futures_util::future::BoxFuture;
    #[cfg(test)]
    pub(crate) use relay_control::DRAIN;
    use std::sync::Arc;

    struct Control {
        manager: Arc<crate::agent_manager::AgentManager>,
        relay: Arc<Relay>,
    }

    fn verified(
        authentication: &authentication::Authentication,
        raw: &str,
        request: &Request,
    ) -> Option<(String, layer2_core::agent_ownership::OwnershipToken)> {
        authentication
            .verify(raw, &Method::POST, request.uri(), request.headers(), &[])
            .ok()
            .map(|proof| (proof.sender, proof.owner))
    }

    impl DrainHost for Control {
        fn is_ready(&self) -> bool {
            self.manager.is_ready()
        }

        fn observe_verified(
            &self,
            raw: &str,
            request: &Request,
        ) -> Option<(String, layer2_core::agent_ownership::OwnershipToken)> {
            verified(&self.relay.authentication, raw, request)
        }

        fn drain<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, Result<(), String>> {
            let admission = request
                .extensions()
                .get::<crate::startup::Admission>()
                .cloned();
            let manager = self.manager.clone();
            relay_control::drain_scope(
                admission.map(|admission| {
                    Box::pin(async move { admission.drain().await })
                        as BoxFuture<'a, Result<(), String>>
                }),
                Box::pin(async move { manager.drain().await }) as BoxFuture<'a, Result<(), String>>,
            )
        }
    }

    pub(super) fn router(
        router: axum::Router,
        manager: Arc<crate::agent_manager::AgentManager>,
        relay: Arc<Relay>,
    ) -> axum::Router {
        router.layer(axum::middleware::from_fn_with_state(
            (Arc::new(Control { manager, relay }), PROOF),
            relay_control::admission::<Control>,
        ))
    }

    pub(crate) fn process_drain(
        key: ring::hmac::Key,
        drain: impl Fn() -> BoxFuture<'static, Result<(), String>> + Clone + Send + Sync + 'static,
    ) -> axum::Router {
        let authentication = Arc::new(authentication::Authentication::new(key));
        axum::Router::new().route(
            relay_control::DRAIN,
            axum::routing::any(move |request: Request| {
                relay_control::drain_request(
                    request,
                    PROOF,
                    move |raw, request| verified(&authentication, raw, request),
                    drain,
                )
            }),
        )
    }

    pub(crate) async fn prestop(config: &crate::config::Config) -> Result<(), String> {
        if config.agent_manager_replicas.is_none() {
            return Ok(());
        }
        drain_local(
            config.bind.port(),
            config
                .auth_encryption_key
                .agent_manager_signing_key(&config.deployment_id),
        )
        .await
    }

    pub(crate) fn signed_drain_headers(key: ring::hmac::Key) -> Result<HeaderMap, String> {
        let authentication = authentication::Authentication::new(key);
        relay_control::signed_drain_headers(|sender, token, method, uri, headers, body| {
            authentication.signed_headers(sender, token, method, uri, headers, body)
        })
    }

    pub(super) async fn drain_local(port: u16, key: ring::hmac::Key) -> Result<(), String> {
        relay_control::drain_local(port, signed_drain_headers(key)?).await
    }
}
#[cfg(test)]
#[path = "control_tests.rs"]
mod control_tests;
#[cfg(test)]
pub(crate) use control::DRAIN;
#[cfg(test)]
pub(crate) use control::signed_drain_headers;
pub(crate) use control::{prestop, process_drain};
#[path = "file_identity_port.rs"]
mod file_identity;
use cma_conversation_service::forward;
#[path = "http_host.rs"]
mod http;
#[path = "live_port.rs"]
mod live;
#[path = "relay_diagnostics_port.rs"]
mod relay_diagnostics;
#[cfg(test)]
pub(crate) use live::admitted_observation;
#[path = "maintenance_port.rs"]
mod maintenance;
#[path = "observation_port.rs"]
mod observation;
#[path = "poke_port.rs"]
mod poke;
pub(crate) use poke::{
    PreparedPickup, RuntimeUpdateAdmissionHint, RuntimeUpdateHandoff, WakeAfterCommit,
};
#[path = "public_access_port.rs"]
pub(crate) mod public_access;
pub(crate) use cma_conversation_service::queued_cancellation::{
    Charged as ChargedQueuedCancellation, DeferQueuedCancellationActivity,
};
pub(crate) use public_access::PublicAccess;

use cma_conversation_service::{body_intake, file_read, file_write, ingress, queued_cancellation};
use layer2_core::AgentId;
use layer2_core::agent_ownership::{
    Authority, Member, Membership, OwnershipCoordinator, OwnershipLease, OwnershipToken, bounded,
};
use layer2_core::sandbox::DurableAgentUpdateRecorder;
use relay_diagnostics::{AuthorityCheck, Refusal};
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::Semaphore;

mod capacity {
    pub(super) use cma_conversation_service::relay_capacity::{
        Class, Permit, Pools, body_intake, capacity_refusal, class, local_stop, mixed_run,
    };
    pub(super) fn refused(observer: bool) -> axum::response::Response {
        use axum::response::IntoResponse;
        capacity_refusal(
            observer,
            layer1_public::rest::HttpProblem::RelayObserverCapacityExhausted,
            layer1_public::rest::HttpProblem::RelayCapacityExhausted,
        )
        .into_response()
    }
}

pub(super) const PREFIX: &str = "/internal/agent-manager/v1";
pub(super) use cma_conversation_service::ingress::RELAY_PROOF_HEADER as PROOF;
#[cfg(test)]
pub(super) const MAX_STREAMS: usize = 384;
pub(super) const MAX_BUFFERED_BODY_BYTES: usize = 64 * 1024 * 1024;

pub(crate) use cma_conversation_service::relay_assembly::WorkKind;

pub(crate) struct Relay {
    coordinator: Arc<OwnershipCoordinator>,
    observation: std::sync::OnceLock<observation::Observation>,
    observation_open_trace: std::sync::OnceLock<Option<Arc<cma_runtime_policy::SnapshotCell>>>,
    maintenance: std::sync::OnceLock<maintenance::Maintenance>,
    updates: Weak<DurableAgentUpdateRecorder>,
    authentication: authentication::Authentication,
    public_access: std::sync::OnceLock<Arc<dyn public_access::PublicAuthorization>>,
    settings_owner_routing: std::sync::OnceLock<()>,
    file_preview_peer_identity: std::sync::OnceLock<()>,
    client: reqwest::Client,
    pools: capacity::Pools,
    poke_wake: std::sync::OnceLock<WakeAfterCommit>,
    body_budget: Arc<Semaphore>,
    control_body_budget: Arc<Semaphore>,
    run_classification_budget: Arc<Semaphore>,
    generation_tasks: crate::agent_lifecycle::LifecycleDrain,
}

use cma_conversation_service::relay_assembly::{
    self, MembershipSample, RelayRoutes, forward_deadline, peer_client,
};

pub(super) use cma_conversation_service::relay_maintenance::Destination;

impl Relay {
    pub(crate) async fn classify_audit_hop(
        &self,
        request: axum::extract::Request,
    ) -> Result<(axum::extract::Request, bool), axum::http::StatusCode> {
        ingress::classify_audit_hop(
            request,
            PROOF,
            |request| {
                let path = request.uri().path();
                let method = request.method();
                (
                    capacity::mixed_run(path, method),
                    http::body_limit(path),
                    self.body_intake(path, method),
                    self.observation.get().is_some() && observation::eligible(request),
                )
            },
            |proof, parts, bytes| {
                self.authentication
                    .verify_signature(proof, &parts.method, &parts.uri, &parts.headers, bytes)
                    .is_ok()
            },
        )
        .await
    }

    #[cfg(test)]
    pub(crate) fn new(
        coordinator: Arc<OwnershipCoordinator>,
        updates: &Arc<DurableAgentUpdateRecorder>,
        key: ring::hmac::Key,
    ) -> Result<Arc<Self>, String> {
        Self::with_capacity(coordinator, updates, key, Default::default(), None)
    }
    pub(crate) fn with_capacity(
        coordinator: Arc<OwnershipCoordinator>,
        updates: &Arc<DurableAgentUpdateRecorder>,
        key: ring::hmac::Key,
        capacity: crate::config::RelayCapacityConfig,
        concurrency: Option<
            tokio::sync::watch::Receiver<(u64, layer2_core::platform::ConcurrencySettings)>,
        >,
    ) -> Result<Arc<Self>, String> {
        Ok(Arc::new(Self {
            coordinator,
            observation: std::sync::OnceLock::new(),
            observation_open_trace: std::sync::OnceLock::new(),
            maintenance: std::sync::OnceLock::new(),
            updates: Arc::downgrade(updates),
            authentication: authentication::Authentication::new(key),
            public_access: std::sync::OnceLock::new(),
            settings_owner_routing: std::sync::OnceLock::new(),
            file_preview_peer_identity: std::sync::OnceLock::new(),
            // Forwarding, control and live streams each bound their own reads.
            // An earlier transport timeout can abandon a committed owner write.
            client: peer_client()
                .build()
                .map_err(|_| "peer relay client is unavailable")?,
            pools: capacity::Pools::new(
                cma_conversation_service::relay_capacity::RelayCapacityConfig {
                    ordinary_limit: capacity.ordinary_limit,
                    observer_limit: capacity.observer_limit,
                    control_limit: capacity.control_limit,
                },
                concurrency,
            ),
            poke_wake: std::sync::OnceLock::new(),
            generation_tasks: crate::agent_lifecycle::LifecycleDrain::new(capacity.observer_limit),
            body_budget: Arc::new(Semaphore::new(MAX_BUFFERED_BODY_BYTES)),
            control_body_budget: Arc::new(Semaphore::new(MAX_BUFFERED_BODY_BYTES)),
            run_classification_budget: Arc::new(Semaphore::new(MAX_BUFFERED_BODY_BYTES / 4)),
        }))
    }

    pub(crate) async fn drain_generation_tasks(
        &self,
        until: tokio::time::Instant,
    ) -> Result<(), String> {
        if let Some(wake) = self.poke_wake.get() {
            wake.drain(until).await?;
        }
        self.generation_tasks
            .drain(until.saturating_duration_since(tokio::time::Instant::now()))
            .await
            .map_err(|error| error.to_string())
    }

    pub(crate) fn install_public_access(&self, access: Arc<PublicAccess>) -> Result<(), String> {
        self.public_access
            .set(access)
            .map_err(|_| "public relay authorization already installed".into())
    }

    pub(crate) fn enable_settings_owner_routing(&self) {
        self.settings_owner_routing.get_or_init(|| ());
    }

    pub(crate) fn enable_file_write_handoff(&self) {
        self.authentication.enable_file_write_handoff();
    }

    pub(crate) fn enable_file_preview_peer_identity(&self) {
        self.file_preview_peer_identity.get_or_init(|| ());
    }

    async fn verify_peer_sender(
        &self,
        sender: &str,
    ) -> Result<bool, layer2_core::agent_ownership::OwnershipError> {
        relay_assembly::verify_peer_sender(&self.coordinator, sender).await
    }

    async fn destination(&self, id: &AgentId) -> Result<Destination, Refusal> {
        self.destination_for_request(id, None, None).await
    }

    async fn destination_for_request(
        &self,
        id: &AgentId,
        peer_live_id: Option<uuid::Uuid>,
        verified: Option<MembershipSample>,
    ) -> Result<Destination, Refusal> {
        relay_assembly::destination_for_request(&self.coordinator, id, peer_live_id, verified).await
    }

    async fn read_owner(
        &self,
        id: &AgentId,
        verified: Option<MembershipSample>,
    ) -> Result<(tokio::time::Instant, Membership, OwnershipLease), Refusal> {
        relay_assembly::read_owner(&self.coordinator, id, verified).await
    }

    async fn destination_for_owner(
        &self,
        id: &AgentId,
        owner: OwnershipLease,
        membership: Membership,
        started: tokio::time::Instant,
        peer_live_id: Option<uuid::Uuid>,
    ) -> Result<Destination, Refusal> {
        relay_assembly::destination_for_owner(
            &self.coordinator,
            id,
            owner,
            membership,
            started,
            peer_live_id,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) fn authenticated_routes(
        self: &Arc<Self>,
        router: axum::Router,
        auth: Arc<crate::auth::AuthState>,
    ) -> axum::Router {
        self.authenticated_control_routes(router, auth, None)
    }

    pub(crate) fn authenticated_control_routes(
        self: &Arc<Self>,
        router: axum::Router,
        auth: Arc<crate::auth::AuthState>,
        admission: Option<Arc<dyn crate::control_admission::LifecycleAdmissionPolicy>>,
    ) -> axum::Router {
        let router = router.layer(axum::middleware::from_fn_with_state(
            self.clone(),
            http::route,
        ));
        let router = match admission {
            Some(policy) => router.layer(axum::middleware::from_fn_with_state(
                policy,
                crate::control_admission::enforce,
            )),
            None => router,
        };
        let router = router
            .layer(axum::middleware::from_fn_with_state(
                auth,
                crate::auth::attach_subject,
            ))
            .layer(axum::middleware::from_fn(ingress::capture));
        if self.file_preview_peer_identity.get().is_some() {
            router.layer(axum::middleware::from_fn_with_state(
                self.clone(),
                file_identity::receive,
            ))
        } else {
            router
        }
    }

    pub(crate) fn file_preview_identity_route(router: axum::Router) -> axum::Router {
        router.layer(axum::middleware::from_fn(|request, next| {
            ingress::file_preview_identity(
                request,
                next,
                PROOF,
                crate::auth::relay::ReuseFilePreviewIdentity,
            )
        }))
    }

    pub(crate) fn internal_router(
        self: &Arc<Self>,
        router: axum::Router,
        manager: Arc<crate::agent_manager::AgentManager>,
    ) -> axum::Router {
        let router = router.merge(self.routes(axum::Router::new()));
        control::router(router, manager, self.clone())
    }

    #[cfg(test)]
    fn router(
        self: &Arc<Self>,
        router: axum::Router,
        manager: Arc<crate::agent_manager::AgentManager>,
    ) -> axum::Router {
        control::router(self.routes(router), manager, self.clone())
    }

    fn routes(self: &Arc<Self>, router: axum::Router) -> axum::Router {
        use axum::routing::{get, post};
        relay_assembly::relay_routes(
            router,
            self.clone(),
            RelayRoutes {
                live: get(live::serve),
                control: post(maintenance::serve).head(
                    |_: axum::Extension<http::VerifiedPeer>| async {
                        axum::http::StatusCode::NO_CONTENT
                    },
                ),
                wake: [
                    (poke::PATH, post(poke::serve)),
                    (poke::RECONCILE_PATH, post(poke::serve_reconcile)),
                    (poke::RUNTIME_UPDATE_PATH, post(poke::serve_runtime_update)),
                    (poke::PREPARED_PATH, post(poke::serve_prepared)),
                ],
            },
        )
    }
}

#[cfg(test)]
pub(crate) mod tests;

fn read_destination_changed(reason: Refusal) -> bool {
    file_read::destination_changed(reason.as_str(), reason.authority_check())
}

fn read_refusal(
    diagnostic: Option<&relay_diagnostics::RelayDiagnostic>,
    reason: Refusal,
) -> axum::response::Response {
    file_read::refusal(http::unavailable_with(diagnostic, reason))
}

#[test]
fn signed_read_recovers_only_a_lost_destination() {
    for check in [
        AuthorityCheck::LeaseDeadline,
        AuthorityCheck::LocalAuthorityUnavailable,
        AuthorityCheck::ResolvedAuthorityCurrent,
        AuthorityCheck::ResolvedOwnerToken,
    ] {
        assert!(
            read_destination_changed(Refusal::AuthorityChanged(check)),
            "{check:?}"
        );
    }
    for refusal in [
        Refusal::PeerSignature,
        Refusal::MembershipUnavailable,
        Refusal::OwnerLookupUnavailable,
        Refusal::AuthorityChanged(AuthorityCheck::LocalAcquireError),
        Refusal::AuthorityChanged(AuthorityCheck::SignedReceiver),
    ] {
        assert!(!read_destination_changed(refusal), "{refusal:?}");
    }
}

impl Relay {
    pub(crate) fn mark_draining_file_read(
        &self,
        request: &axum::extract::Request,
        response: &mut axum::response::Response,
    ) {
        file_read::mark_draining_file_read(
            request,
            response,
            PROOF,
            &self.coordinator.instance_id,
            http::agent_path,
            |proof| {
                self.authentication
                    .verify(
                        proof,
                        request.method(),
                        request.uri(),
                        request.headers(),
                        &[],
                    )
                    .ok()
                    .map(|verified| (verified.reports_file_handoff(), verified.owner))
            },
            |proof| {
                if let Some(mut diagnostic) = relay_diagnostics::from_request(request) {
                    diagnostic.correlate_hop(proof);
                    diagnostic.record(Refusal::AdmissionClosed);
                }
            },
        );
    }
}

struct CancellationTransport<'a>(&'a Relay);

impl queued_cancellation::CancellationRelay for CancellationTransport<'_> {
    type Permit = capacity::Permit;
    type Destination = Destination;
    type Pending = crate::activity::PendingActivity;

    fn needs_owner(response: &axum::response::Response) -> bool {
        response
            .extensions()
            .get::<layer1_public::responses::v2::QueuedCancellationNeedsOwner>()
            .is_some()
    }

    fn take_pending(response: &mut axum::response::Response) -> Option<Self::Pending> {
        response.extensions_mut().remove::<Self::Pending>()
    }

    async fn record(pending: Self::Pending, status: axum::http::StatusCode) {
        pending.record(status).await;
    }

    fn capacity_refusal() -> axum::response::Response {
        capacity::refused(false)
    }

    fn unavailable() -> axum::response::Response {
        http::unavailable()
    }

    async fn take_control(&self) -> Result<Self::Permit, ()> {
        self.0.acquire_public(capacity::Class::Control).await
    }

    async fn destination(&self, id: &AgentId) -> Result<Self::Destination, ()> {
        self.0.destination(id).await.map_err(|_| ())
    }

    fn instance(&self) -> &str {
        &self.0.coordinator.instance_id
    }

    fn owner(destination: &Self::Destination) -> &str {
        &destination.member.instance_id
    }

    async fn local(
        destination: Self::Destination,
        retry: axum::extract::Request,
        next: axum::middleware::Next,
        permit: Self::Permit,
    ) -> axum::response::Response {
        let response = destination
            .authority
            .run(next.run(retry))
            .await
            .unwrap_or_else(|_| http::unavailable());
        http::retain(response, permit)
    }

    async fn peer(
        &self,
        destination: Self::Destination,
        retry: axum::extract::Request,
        bytes: &[u8],
        permit: Self::Permit,
    ) -> axum::response::Response {
        forward::forward(
            &self.0.peer_transport(),
            destination,
            retry,
            bytes,
            permit,
            None,
            forward_deadline(),
        )
        .await
    }
}

pub(crate) type PeerTransport<'a> =
    relay_assembly::PeerTransport<'a, authentication::RelayHost, file_identity::ProjectedIdentity>;

impl Relay {
    fn peer_transport(&self) -> PeerTransport<'_> {
        relay_assembly::PeerTransport::new(
            &self.authentication,
            &self.coordinator.instance_id,
            &self.client,
        )
    }
}

impl Relay {
    pub(super) fn body_intake(&self, path: &str, method: &axum::http::Method) -> &Arc<Semaphore> {
        capacity::body_intake(
            path,
            method,
            &self.run_classification_budget,
            &self.control_body_budget,
            &self.body_budget,
        )
    }
}
impl Relay {
    pub(super) fn acquire(&self, class: capacity::Class) -> Result<capacity::Permit, ()> {
        self.pools.acquire(class)
    }
    pub(super) async fn acquire_public(
        &self,
        class: capacity::Class,
    ) -> Result<capacity::Permit, ()> {
        self.pools
            .acquire_public(class, self.coordinator.maintenance_stopped())
            .await
    }
}
#[cfg(test)]
impl Relay {
    pub(crate) fn available_test_slots(&self) -> usize {
        self.available_slots(capacity::Class::Observer)
    }

    pub(crate) fn available_test_ordinary_slots(&self) -> usize {
        self.available_slots(capacity::Class::Ordinary)
    }

    pub(super) fn available_slots(&self, class: capacity::Class) -> usize {
        self.pools.available(class)
    }

    pub(super) fn available_control_waiters(&self) -> usize {
        self.pools.available_control_waiters()
    }
}
