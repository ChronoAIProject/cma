//! Check original desktop receiver authority, readiness and diagnostics.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_desktop_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct DesktopSessionRef<'a> {
    pub sandbox: &'a str,
    pub runtime: &'a str,
    pub session: &'a str,
    pub boot: Option<&'a str>,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopBootRoute { Ready, ProveLegacy, Refuse }

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopReadyRoute { Ready, Starting, Failed, Refuse }

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_challenge_room_rule(initial, count, duplicate,result)))]
pub fn desktop_challenge_room(initial: bool, count: usize, duplicate: bool) -> bool {
    count < (if initial { 128 } else { 16 }) && !duplicate
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_challenge_duration_rule(duration_ms,result)))]
pub fn desktop_challenge_duration(duration_ms: u64) -> bool {
    duration_ms == 10_000
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_same_session_rule(left, right,result)))]
pub fn desktop_same_session(left: DesktopSessionRef<'_>, right: DesktopSessionRef<'_>) -> bool {
    let boot = match (left.boot,right.boot) { (Some(a),Some(b)) => a == b, (None,None) => true, _ => false };
    left.sandbox == right.sandbox && left.runtime == right.runtime && left.session == right.session && boot && left.epoch == right.epoch
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_renewal_allowed_rule(retired,left,right,held,offered,result)))]
pub fn desktop_renewal_allowed(retired: bool, left: DesktopSessionRef<'_>, right: DesktopSessionRef<'_>, held: (i64,i64), offered: (i64,i64)) -> bool {
    !retired && desktop_same_session(left,right) && offered.0 >= held.0 && offered.1 >= held.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_pending_matches_rule(challenge,observed,runtime,captured,owner_runtime,sandbox,owner_sandbox,result)))]
pub fn desktop_pending_matches(challenge: (&str,u64), observed: (&str,u64), runtime: &str, captured: &str, owner_runtime: &str, sandbox: Option<&str>, owner_sandbox: &str) -> bool {
    desktop_challenge_matches(challenge, observed) && runtime == captured && runtime == owner_runtime && matches!(sandbox, Some(value) if value == owner_sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_boot_route_rule(status,expected,observed,result)))]
pub fn desktop_boot_route(status: Option<&str>, expected: Option<&str>, observed: Option<Option<&str>>) -> DesktopBootRoute {
    if !matches!(status, Some(value) if value == "ready") { return DesktopBootRoute::Refuse; }
    match (expected,observed) {
        (None,_) => DesktopBootRoute::Ready,
        (Some(_),None) => DesktopBootRoute::ProveLegacy,
        (Some(boot),Some(Some(value))) if boot == value => DesktopBootRoute::Ready,
        _ => DesktopBootRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_ready_route_rule(observed,result)))]
pub fn desktop_ready_route(observed: Option<Option<&str>>) -> DesktopReadyRoute {
    match observed {
        None => DesktopReadyRoute::Ready,
        Some(Some(value)) if value == "ready" => DesktopReadyRoute::Ready,
        Some(Some(value)) if value == "starting" || value == "restarting" => DesktopReadyRoute::Starting,
        Some(Some(value)) if value == "failed" => DesktopReadyRoute::Failed,
        _ => DesktopReadyRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_http_refusal_rule(state,challenge,result)))]
pub fn desktop_http_refusal(state: Option<&str>, challenge: bool) -> DesktopReadyRoute {
    match state {
        Some(value) if value == "failed" => DesktopReadyRoute::Failed,
        Some(value) if value == "starting" && challenge => DesktopReadyRoute::Starting,
        _ => DesktopReadyRoute::Refuse,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_handshake_failed_rule(status,failed_header,result)))]
pub fn desktop_handshake_failed(status: Option<u16>, failed_header: bool) -> bool {
    status == Some(503) && failed_header
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_diagnostic_body_allowed_rule(length,result)))]
pub fn desktop_diagnostic_body_allowed(length: usize) -> bool {
    length <= 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_diagnostic_code_rule(code,result)))]
pub fn desktop_diagnostic_code(code: Option<&str>) -> Option<&'static str> {
    match code {
        Some(value) if value == "desktop_unavailable" => Some("desktop_unavailable"),
        Some(value) if value == "desktop_ownership_stale" => Some("desktop_ownership_stale"),
        Some(value) if value == "desktop_ownership_unavailable" => Some("desktop_ownership_unavailable"),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_native_pod_ready_rule(container,restarts,result)))]
pub fn desktop_native_pod_ready(container: Option<&str>, restarts: Option<i32>) -> bool {
    matches!(container, Some(value) if !value.is_empty()) && matches!(restarts, Some(value) if value >= 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures desktop_revocation_released_rule(result,allowed)))]
pub fn desktop_revocation_released(result: Option<bool>) -> bool {
    result == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_challenge_matches_rule(held, observed, result)))]
pub fn desktop_challenge_matches(held: (&str,u64), observed: (&str,u64)) -> bool {
    held.0 == observed.0 && held.1 == observed.1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures desktop_live_observation_rule(retired, deadline_live, result)))]
pub fn desktop_live_observation(retired: bool, deadline_live: Option<bool>) -> bool {
    !retired && deadline_live == Some(true)
}
