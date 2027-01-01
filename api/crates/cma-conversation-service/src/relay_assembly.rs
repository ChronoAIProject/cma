//! Resolve current relay authority and assemble the existing owner and wake routes.

use crate::ownership::stamp;
use crate::relay_assembly_rules::{
    OwnerRead, ResolvedAuthority, relay_first_live_member, relay_owner_diagnostic,
    relay_owner_expiry, relay_owner_lifetime, relay_owner_read, relay_resolved_authority,
    relay_sample_clock,
};
use crate::relay_diagnostics::{AuthorityCheck, Refusal, peer_live_request_hash};
use crate::relay_live_policy::live_owner_is_local;
use crate::relay_maintenance::Destination;
use layer2_core::AgentId;
use layer2_core::agent_ownership::{
    Authority, Membership, MembershipUpdate, OwnershipCoordinator, OwnershipError, OwnershipLease,
    bounded,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

pub type MembershipSample = (Instant, Membership);

// formal: core — Forward compatible, exact live membership, sampling the Store only after the local watch misses. | crate::relay_assembly_rules::relay_sample_clock
pub async fn verify_peer_sender(
    coordinator: &OwnershipCoordinator,
    sender: &str,
) -> Result<bool, OwnershipError> {
    let confirmed_locally = {
        let now = Instant::now();
        let snapshot = coordinator.subscribe_membership();
        let live = match &*snapshot.borrow() {
            MembershipUpdate::Confirmed(view) if now < view.valid_until => {
                let now_ms = relay_sample_clock(
                    view.membership.now_ms,
                    now.saturating_duration_since(view.sample_started_at)
                        .as_millis(),
                );
                live_sender(&view.membership, now_ms, sender)
            }
            _ => false,
        };
        live
    };
    if confirmed_locally {
        return Ok(true);
    }
    let membership = bounded(coordinator.store.membership()).await?;
    Ok(live_sender(&membership, membership.now_ms, sender))
}

// formal: core — Refuse incompatible membership before checking the complete ordered replica sample. | crate::relay_assembly_rules::relay_first_live_member
pub fn live_sender(membership: &Membership, now_ms: i64, sender: &str) -> bool {
    if membership.require_compatible().is_err() {
        return false;
    }
    first_live_member(membership, now_ms, sender).is_some()
}

// formal: core — Borrow each member's identity, expiry and draining flag in the original sample order. | crate::relay_assembly_rules::relay_first_live_member
fn first_live_member(membership: &Membership, now_ms: i64, instance: &str) -> Option<usize> {
    let observed: Vec<_> = membership.members.iter()
        .map(|member| (member.instance_id.as_str(), member.expires_at_ms, member.draining))
        .collect();
    relay_first_live_member(instance, now_ms, &observed)
}

// formal: core — Return the first error of owner read or authority resolution and preserve the membership sample. | relay_assembly::read_owner
pub async fn destination_for_request(
    coordinator: &OwnershipCoordinator,
    id: &AgentId,
    peer_live_id: Option<uuid::Uuid>,
    verified: Option<MembershipSample>,
) -> Result<Destination, Refusal> {
    let (started, membership, owner) = read_owner(coordinator, id, verified).await?;
    destination_for_owner(coordinator, id, owner, membership, started, peer_live_id).await
}

// formal: core — Require readiness and carry the original membership sample, then return the first Store error. | crate::relay_assembly_rules::relay_owner_read
pub async fn read_owner(
    coordinator: &OwnershipCoordinator,
    id: &AgentId,
    verified: Option<MembershipSample>,
) -> Result<(Instant, Membership, OwnershipLease), Refusal> {
    // Sender and receiver must belong to the same fresh membership view.
    // Keep the original sample time and always read the actual owner.
    let (started, membership) = match relay_owner_read(coordinator.is_ready(), verified) {
        OwnerRead::Refuse => return Err(Refusal::CoordinatorNotReady),
        OwnerRead::UseMembership(sample) => sample,
        OwnerRead::ReadMembership => (
            Instant::now(),
            bounded(coordinator.store.membership())
                .await
                .map_err(|_| Refusal::MembershipUnavailable)?,
        ),
    };
    membership
        .require_compatible()
        .map_err(|_| Refusal::MembershipUnavailable)?;
    let owner = bounded(coordinator.store.owner(id))
        .await
        .map_err(|_| Refusal::OwnerLookupUnavailable)?
        .ok_or(Refusal::OwnerMissing)?;
    Ok((started, membership, owner))
}

// formal: core — Select the exact live owner, preserve the first error and check acquired authority before using the token. | crate::relay_assembly_rules::relay_resolved_authority
pub async fn destination_for_owner(
    coordinator: &OwnershipCoordinator,
    id: &AgentId,
    owner: OwnershipLease,
    membership: Membership,
    started: Instant,
    peer_live_id: Option<uuid::Uuid>,
) -> Result<Destination, Refusal> {
    let index = first_live_member(&membership, membership.now_ms, &owner.token.instance_id)
        .ok_or(Refusal::OwnerMemberUnavailable)?;
    let member = membership.members.into_iter().nth(index)
        .ok_or(Refusal::OwnerMemberUnavailable)?;
    let expiry = relay_owner_expiry(owner.expires_at_ms, member.expires_at_ms);
    let remaining = relay_owner_lifetime(expiry - membership.now_ms)
        .ok_or(Refusal::AuthorityChanged(AuthorityCheck::LeaseDeadline))?;
    let authority = if live_owner_is_local(&member.instance_id, &coordinator.instance_id) {
        let enabled = peer_live_id.is_some() && coordinator.store.receiver_diagnostics_enabled();
        let request_sha256 = relay_owner_diagnostic(peer_live_id, enabled)
            .map(peer_live_request_hash)
            .unwrap_or_default();
        coordinator
            .acquire_observed_owner(id, &owner.token, &request_sha256)
            .await
            .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::LocalAcquireError))?
            .ok_or(Refusal::AuthorityChanged(
                AuthorityCheck::LocalAuthorityUnavailable,
            ))?
    } else {
        Authority::new(
            owner.token.clone(),
            started + Duration::from_millis(remaining),
        )
    };
    match relay_resolved_authority(
        authority.is_current(),
        stamp(&authority.token),
        stamp(&owner.token),
    ) {
        ResolvedAuthority::Stale => {
            return Err(Refusal::AuthorityChanged(
                AuthorityCheck::ResolvedAuthorityCurrent,
            ));
        }
        ResolvedAuthority::WrongToken => {
            return Err(Refusal::AuthorityChanged(
                AuthorityCheck::ResolvedOwnerToken,
            ));
        }
        ResolvedAuthority::Use => {}
    }
    Ok(Destination {
        member,
        token: owner.token,
        authority,
    })
}

// formal: no decision — Preserve the original no-redirect client, connection limit and no-proxy policy.
pub fn peer_client() -> reqwest::ClientBuilder {
    cma_kit_http::outgoing::no_redirect_client()
        .connect_timeout(Duration::from_secs(2))
        .no_proxy()
}

// formal: no decision — Construct the original absolute forwarding deadline from the one clock observation.
pub fn forward_deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
    routing::MethodRouter,
};

pub struct RelayRoutes<Host> {
    pub live: MethodRouter<Arc<Host>>,
    pub control: MethodRouter<Arc<Host>>,
    pub wake: [(&'static str, MethodRouter<Arc<Host>>); 4],
}

// formal: no decision — Forward the mounted request and relay state to the checked HTTP router.
async fn mounted_relay<Host: RelayHttpHost>(
    State(host): State<Arc<Host>>,
    request: Request,
    next: Next,
) -> Response {
    crate::relay_http::route(host, request, next).await
}

// formal: no decision — Mount live and control under the relay layer and the same wake routes outside it.
pub fn relay_routes<Host: RelayHttpHost>(
    router: Router,
    host: Arc<Host>,
    routes: RelayRoutes<Host>,
) -> Router {
    let owners = Router::new()
        .route("/internal/agent-manager/v1/live/{agent}", routes.live)
        .route("/internal/agent-manager/v1/control/{agent}", routes.control)
        .with_state(host.clone());
    let router = router
        .merge(owners)
        .route_layer(middleware::from_fn_with_state(
            host.clone(),
            mounted_relay::<Host>,
        ));
    let mut wakes = Router::new();
    for (path, handler) in routes.wake {
        wakes = wakes.route(path, handler);
    }
    router.merge(wakes.with_state(host))
}

use crate::forward;
use crate::ingress::RELAY_PROOF_HEADER as PROOF;
use crate::relay_authentication::{
    Authentication, RelayAuthenticationHost, WriteNotEntered, forwarded,
};
use crate::relay_capacity::Permit;
use crate::relay_diagnostics::{RecoveryTrigger, RelayDiagnostic};
use crate::relay_http::{self, RelayHttpHost};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkKind {
    Sandbox = 0,
    Workspace = 1,
    Agent = 2,
    Outbox = 3,
    WarmPool = 4,
    PreparedBuffer = 5,
}

impl WorkKind {
    // Generic `/poke` hints must not wake `PreparedBuffer`: prepared consumptions
    // arrive on `/internal/relay/v1/prepared` and local cutovers notify their lane directly.
    pub const GENERIC_POKE_LANES: [Self; 5] = [
        Self::Sandbox,
        Self::Workspace,
        Self::Agent,
        Self::Outbox,
        Self::WarmPool,
    ];
}

pub struct PeerTransport<'a, Host, Claim> {
    authentication: &'a Authentication<Host>,
    instance: &'a str,
    client: &'a reqwest::Client,
    claim: std::marker::PhantomData<fn(Claim)>,
}

impl<'a, Host, Claim> PeerTransport<'a, Host, Claim> {
    // formal: no decision — Borrow the existing signer, local instance and HTTP client.
    pub fn new(
        authentication: &'a Authentication<Host>,
        instance: &'a str,
        client: &'a reqwest::Client,
    ) -> Self {
        Self {
            authentication,
            instance,
            client,
            claim: std::marker::PhantomData,
        }
    }
}

impl<Host: RelayAuthenticationHost, Claim: Into<HeaderValue>> forward::Peer
    for PeerTransport<'_, Host, Claim>
{
    type Destination = Destination;
    type Claim = Claim;
    type Receipt = WriteNotEntered;
    type Diagnostic = RelayDiagnostic;
    type Trigger = RecoveryTrigger;
    type Permit = Permit;

    // formal: no decision — Pass the original header name to the existing forwarding predicate.
    fn forwarded(name: &str) -> bool {
        forwarded(name)
    }
    // formal: no decision — Call the existing signer with the same sender, owner, request metadata and body.
    fn sign(
        &self,
        destination: &Destination,
        request: &Request,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, forward::Failure> {
        self.authentication
            .signed_headers(
                self.instance,
                &destination.token,
                request.method(),
                request.uri(),
                headers,
                body,
            )
            .map_err(|_| forward::Failure::Signature)
    }
    // formal: no decision — Send the retained projection to the existing preview signer for the addressed owner.
    fn sign_preview(
        &self,
        destination: &Destination,
        request: &Request,
        headers: HeaderMap,
        claim: Self::Claim,
    ) -> Result<HeaderMap, forward::Failure> {
        self.authentication
            .signed_file_preview_headers(
                self.instance,
                &destination.token,
                request.uri(),
                headers,
                claim,
            )
            .map_err(|_| forward::Failure::Signature)
    }
    // formal: no decision — Project the proof header inserted by the signer.
    fn proof(headers: &HeaderMap) -> &[u8] {
        headers[PROOF].as_bytes()
    }
    // formal: no decision — Forward the selected proof bytes to the original diagnostics recorder.
    fn correlate(diagnostic: &mut Self::Diagnostic, proof: &[u8]) {
        diagnostic.correlate_hop(proof);
    }
    // formal: no decision — Forward the exact path and method to the checked settings route.
    fn settings(request: &Request) -> bool {
        relay_http::settings_patch(request.uri().path(), request.method())
    }
    // formal: no decision — Read the original authentication handoff flag.
    fn enabled(&self) -> bool {
        self.authentication.file_write_handoff_enabled()
    }
    // formal: no decision — Forward the original proof bytes to the paired receipt verifier.
    fn verifier(&self, proof: &[u8]) -> Self::Receipt {
        self.authentication.write_not_entered_verifier(proof)
    }
    // formal: no decision — Send the original headers to the existing paired verifier.
    fn verify(receipt: &Self::Receipt, headers: &HeaderMap) -> bool {
        receipt.verify(headers)
    }
    // formal: no decision — Borrow the selected member's existing relay address.
    fn address(destination: &Destination) -> &str {
        &destination.member.relay_address
    }
    // formal: no decision — Borrow the original HTTP client.
    fn client(&self) -> &reqwest::Client {
        self.client
    }
    // formal: no decision — Return the original connection failure trigger.
    fn connection_failed() -> Self::Trigger {
        RecoveryTrigger::PeerConnectionFailed
    }
    // formal: no decision — Return the original owner handoff trigger.
    fn owner_handoff() -> Self::Trigger {
        RecoveryTrigger::PeerOwnerHandoff
    }
    // formal: no decision — Record the original signature refusal and return the common response.
    fn signature_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response {
        relay_http::unavailable_with(diagnostic, Refusal::PeerSignature)
    }
    // formal: no decision — Record the original transport refusal and return the common response.
    fn transport_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response {
        relay_http::unavailable_with(diagnostic, Refusal::PeerTransport)
    }
    // formal: no decision — Record the original response refusal and return the common response.
    fn response_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response {
        relay_http::unavailable_with(diagnostic, Refusal::PeerResponse)
    }
    // formal: no decision — Record the original peer status without changing the response.
    fn record(diagnostic: &Self::Diagnostic, status: StatusCode) {
        diagnostic.record_status(Refusal::PeerResponse, status);
    }
}
