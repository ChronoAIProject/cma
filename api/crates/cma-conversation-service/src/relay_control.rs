//! Local preStop drain uses the existing deployment signing authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_control_spec.rs");

// Rule — An unavailable manager refuses readiness before dispatch. Other routes retain normal routing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ready_membership_rule(path, ready, result)))]
pub fn ready_membership(path: &str, ready: bool) -> bool {
    path == "/ready" && !ready
}

// Rule — Only the original private path handles a local drain request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_path_rule(path, result)))]
pub fn drain_path(path: &str) -> bool {
    path == "/internal/agent-manager/v1/drain"
}

// Rule — The POST may reach the existing verifier only on loopback with one proof header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admit_drain_request_rule(method, loopback, count, result)))]
pub fn admit_drain_request(method: &str, loopback: bool, count: usize) -> bool {
    method == "POST" && loopback && count == 1
}

// Rule — After existing verification, both identities, epoch zero and the original current protocol must agree.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures exact_drain_custody_rule(sender, agent, instance, epoch, protocol, current, result)))]
pub fn exact_drain_custody(
    sender: &str,
    agent: &str,
    instance: &str,
    epoch: u64,
    protocol: u32,
    current: u32,
) -> bool {
    sender == "prestop"
        && agent == "manager-drain"
        && instance == "prestop"
        && epoch == 0
        && protocol == current
}

// Rule — The local tool succeeds only after the drain completes with HTTP 204.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_client_status_rule(status, result)))]
pub fn drain_client_status(status: u16) -> bool {
    status == 204
}

// Rule — A completed drain reports HTTP 204. Every failed drain reports HTTP 503.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_completion_rule(completed, result)))]
pub fn drain_completion(completed: bool) -> u16 {
    if completed {
        204
    } else {
        503
    }
}

// Rule — Prefer an admission handle captured for this request and otherwise retain the manager fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures drain_scope_rule(admission, fallback, result)))]
pub fn drain_scope<T>(admission: Option<T>, fallback: T) -> T {
    match admission {
        Some(scope) => scope,
        None => fallback,
    }
}

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{OwnershipToken, PROTOCOL_VERSION},
    AgentId,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};

pub const DRAIN: &str = "/internal/agent-manager/v1/drain";

/// The application supplies readiness, existing request verification, and the captured drain effect.
pub trait DrainHost: Send + Sync + 'static {
    fn is_ready(&self) -> bool;
    fn observe_verified(&self, raw: &str, request: &Request) -> Option<(String, OwnershipToken)>;
    fn drain<'a>(&'a self, request: &'a Request) -> BoxFuture<'a, Result<(), String>>;
}

// formal: no decision — Register the local control route with its existing host.
pub fn router<H: DrainHost>(
    router: axum::Router,
    host: Arc<H>,
    proof_header: &'static str,
) -> axum::Router {
    router.layer(axum::middleware::from_fn_with_state(
        (host, proof_header),
        admission::<H>,
    ))
}

// formal: core — Admit readiness and the local control path before reading a verified peer. | relay_control::ready_membership
async fn admission<H: DrainHost>(
    State((host, proof_header)): State<(Arc<H>, &'static str)>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    if ready_membership(path, path != "/ready" || host.is_ready()) {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            axum::Json(serde_json::json!({"status":"not-ready", "reason":"membership"})),
        )
            .into_response();
    }
    if !drain_path(path) {
        return next.run(request).await;
    }
    if !verify_drain(&request, proof_header, |raw, request| {
        host.observe_verified(raw, request)
    }) {
        return StatusCode::FORBIDDEN.into_response();
    }
    drain_response(host.drain(&request)).await
}

// formal: no decision — Register the same local drain-only handler and its original dependencies.
pub fn process_drain(
    proof_header: &'static str,
    verify: impl Fn(&str, &Request) -> Option<(String, OwnershipToken)> + Clone + Send + Sync + 'static,
    drain: impl Fn() -> BoxFuture<'static, Result<(), String>> + Clone + Send + Sync + 'static,
) -> axum::Router {
    axum::Router::new().route(
        DRAIN,
        axum::routing::any(move |request: Request| {
            drain_request(request, proof_header, verify, drain)
        }),
    )
}

// formal: core — Run the original local drain only after the same request and custody checks. | relay_control::admit_drain_request
async fn drain_request(
    request: Request,
    proof_header: &'static str,
    verify: impl FnOnce(&str, &Request) -> Option<(String, OwnershipToken)> + Send,
    drain: impl FnOnce() -> BoxFuture<'static, Result<(), String>> + Send,
) -> Response {
    if verify_drain(&request, proof_header, verify) {
        drain_response(drain()).await
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

// formal: core — Project the transport's loopback flag and exact owner proof fields before invoking the original drain. | relay_control::exact_drain_custody
fn verify_drain(
    request: &Request,
    proof_header: &'static str,
    verify: impl FnOnce(&str, &Request) -> Option<(String, OwnershipToken)>,
) -> bool {
    let loopback = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .is_some_and(|peer| peer.0.ip().is_loopback());
    if !admit_drain_request(
        request.method().as_str(),
        loopback,
        request.headers().get_all(proof_header).iter().count(),
    ) {
        tracing::warn!(
            status = 403_u16,
            reason = "invalid_request",
            "local Agent Manager drain refused"
        );
        return false;
    }
    let proof = request
        .headers()
        .get(proof_header)
        .and_then(|value| value.to_str().ok())
        .and_then(|raw| verify(raw, request));
    let valid = match proof {
        Some((sender, owner)) => exact_drain_custody(
            &sender,
            &owner.agent_id.0,
            &owner.instance_id,
            owner.epoch,
            owner.protocol,
            PROTOCOL_VERSION,
        ),
        None => false,
    };
    if !valid {
        tracing::warn!(
            status = 403_u16,
            reason = "invalid_proof",
            "local Agent Manager drain refused"
        );
        return false;
    }
    true
}

// formal: core — Read one completion result and publish its exact status and original trace. | relay_control::drain_completion
async fn drain_response(result: impl std::future::Future<Output = Result<(), String>>) -> Response {
    let started = std::time::Instant::now();
    let completed = result.await.is_ok();
    let status = drain_completion(completed);
    if completed {
        tracing::info!(
            status,
            elapsed_ms = started.elapsed().as_millis(),
            "local Agent Manager drain completed"
        );
    } else {
        tracing::warn!(
            status,
            reason = "incomplete_drain",
            elapsed_ms = started.elapsed().as_millis(),
            "local Agent Manager drain refused"
        );
    }
    StatusCode::from_u16(status)
        .expect("fixed drain status")
        .into_response()
}

// formal: no decision — Build the existing local drain identity for the external signer.
pub fn drain_token() -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId("manager-drain".into()),
        instance_id: "prestop".into(),
        epoch: 0,
        protocol: PROTOCOL_VERSION,
    }
}

// formal: no decision — Use the application's existing signer with the exact method, URI, token and empty body.
pub fn signed_drain_headers(
    sign: impl FnOnce(&str, &OwnershipToken, &Method, &Uri, HeaderMap, &[u8]) -> Result<HeaderMap, ()>,
) -> Result<HeaderMap, String> {
    let uri: Uri = DRAIN.parse().unwrap();
    sign(
        "prestop",
        &drain_token(),
        &Method::POST,
        &uri,
        HeaderMap::new(),
        &[],
    )
    .map_err(|_| "cannot sign drain request".into())
}

// formal: core — Preserve construction and transport failures and accept only a completed HTTP status. | relay_control::drain_client_status
pub async fn drain_local(port: u16, headers: HeaderMap) -> Result<(), String> {
    let client = cma_kit_http::outgoing::no_redirect_client()
        .no_proxy()
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| "cannot construct drain client")?;
    let response = client
        .post(format!("http://127.0.0.1:{port}{DRAIN}"))
        .headers(headers)
        .send()
        .await
        .map_err(|_| "local Agent Manager drain failed")?;
    if drain_client_status(response.status().as_u16()) {
        Ok(())
    } else {
        Err(format!(
            "local Agent Manager rejected drain (HTTP {})",
            response.status().as_u16()
        ))
    }
}
