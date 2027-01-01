//! Admission and signalling for safe file-read handoff.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_read_spec.rs");

// Rule — Only GET and HEAD are eligible, and the first slash after the Agent component begins one exact file operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_route_rule(method, operation, result)))]
pub fn read_route(method: &str, operation: Option<&str>) -> bool {
    if method != "GET" && method != "HEAD" {
        return false;
    }
    match operation {
        Some(path) => path == "files/tree" || path == "files/content" || path == "files/download",
        None => false,
    }
}

// Rule — Only failed owner membership, a missing owner or one of the four observed authority losses proves a handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures destination_changed_rule(reason, authority, result)))]
pub fn destination_changed(reason: &str, authority: Option<&str>) -> bool {
    if reason == "owner_missing" || reason == "owner_member_unavailable" {
        return true;
    }
    if reason != "authority_changed" {
        return false;
    }
    let Some(check) = authority else {
        return false;
    };
    check == "lease_deadline"
        || check == "local_authority_unavailable"
        || check == "resolved_authority_current"
        || check == "resolved_owner_token"
}

// Rule — Signed read handoff starts only after route admission with an exact empty body and one proof.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures can_consider_handoff_rule(read, bytes, proofs, result)))]
pub fn can_consider_handoff(read: bool, bytes: Option<u64>, proofs: usize) -> bool {
    read && bytes == Some(0) && proofs == 1
}

// Rule — The verified proof opts into handoff for the exact Agent, instance and current protocol.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirms_handoff_rule(reports, agent, owner, instance, receiver, protocol, current, result)))]
pub fn confirms_handoff(
    reports: bool,
    agent: &str,
    owner: &str,
    instance: &str,
    receiver: &str,
    protocol: u32,
    current: u32,
) -> bool {
    reports && owner == agent && receiver == instance && protocol == current
}

// Rule — Only one handoff header whose exact byte value is 1 requests retry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reported_handoff_rule(first, number, result)))]
pub fn reported_handoff(first: Option<&str>, number: usize) -> bool {
    matches!(first, Some(value) if value == "1") && number == 1
}

// Rule — The retry observation selects the receiver scope. A public dispatch uses the unscoped handler.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_scope_rule(retry, result)))]
pub fn read_scope(retry: bool) -> bool {
    retry
}

use axum::{
    body::HttpBody as _,
    extract::Request,
    http::{HeaderMap, HeaderValue, Method},
    response::Response,
};
use layer2_core::{
    agent_ownership::{OwnershipToken, PROTOCOL_VERSION},
    AgentId,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HANDOFF_HEADER: &str = "x-cma-file-owner-handoff";

// formal: core — Decode only the URI component boundaries and let the checked operation rule select the route. | file_read::read_route
pub fn eligible(path: &str, method: &Method) -> bool {
    let operation = path
        .strip_prefix("/api/v1/agents/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, operation)| operation);
    read_route(method.as_str(), operation)
}

// formal: core — Select the retry scope before polling the response future. | file_read::read_scope
pub async fn run<F, G>(response: F, retry: bool, scope: impl FnOnce(F) -> G) -> Response
where
    F: std::future::Future<Output = Response>,
    G: std::future::Future<Output = Response>,
{
    if read_scope(retry) {
        scope(response).await
    } else {
        response.await
    }
}

// Rule — A read handoff replaces the owner marker with its exact acknowledgement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_read_marker_rule(result)))]
pub fn file_read_marker() -> (&'static str, &'static str) {
    (HANDOFF_HEADER, "1")
}

// formal: core — Attach the exact owner marker to the supplied response. | file_read::file_read_marker
pub fn refusal(mut response: Response) -> Response {
    mark(&mut response);
    response
}

// formal: core — Apply the checked acknowledgement to the supplied receiver response. | file_read::file_read_marker
fn mark(response: &mut Response) {
    let (header, value) = file_read_marker();
    response
        .headers_mut()
        .insert(header, HeaderValue::from_static(value));
}

/// A receiver whose admission has closed may attest to an authenticated empty read.
// formal: core — Decode the original header once, then check the current coordinator against the receiver's recorded proof before recording a refusal. | file_read::confirms_handoff
pub fn mark_draining_file_read(
    request: &Request,
    response: &mut Response,
    proof_header: &'static str,
    instance: &str,
    agent_path: fn(&str, bool) -> Option<AgentId>,
    verify: impl FnOnce(&str) -> Option<(bool, OwnershipToken)>,
    record: impl FnOnce(&[u8]),
) {
    if !can_consider_handoff(
        eligible(request.uri().path(), request.method()),
        request.body().size_hint().exact(),
        request.headers().get_all(proof_header).iter().count(),
    ) {
        return;
    }
    let Some(agent) = agent_path(request.uri().path(), false) else {
        return;
    };
    let raw = &request.headers()[proof_header];
    let Some((reports, owner)) = raw.to_str().ok().and_then(verify) else {
        return;
    };
    if confirms_handoff(
        reports,
        &agent.0,
        &owner.agent_id.0,
        instance,
        &owner.instance_id,
        owner.protocol,
        PROTOCOL_VERSION,
    ) {
        mark(response);
        record(raw.as_bytes());
    }
}

// formal: core — Preserve the value and actual multiplicity of the received header. | file_read::reported_handoff
pub fn reported(headers: &HeaderMap) -> bool {
    let values = headers.get_all(HANDOFF_HEADER);
    let number = values.iter().take(2).count();
    reported_handoff(values.iter().next().and_then(|v| v.to_str().ok()), number)
}
