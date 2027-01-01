//! Status and route classification for relay diagnostics.

use crate::{file_read::read_route, file_write::route_literal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_diagnostic_policy_spec.rs");

// RFC 9110, section 15.3, Successful 2xx.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_START: u16 = 200;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SUCCESS_END: u16 = 300;

// Rule — Missing status starts recovery. The entire HTTP 2xx class recovers, and every other received status refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures relay_recovery_outcome_rule(status, outcome)))]
pub fn relay_recovery_outcome(status: Option<u16>) -> &'static str {
    match status {
        None => "started",
        Some(code) if HTTP_SUCCESS_START <= code && code < HTTP_SUCCESS_END => "recovered",
        Some(_) => "refused",
    }
}

// RFC 9110, section 15.6.4, Service Unavailable.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_UNAVAILABLE: u16 = 503;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticSurface<T> {
    Environment,
    Skills,
    Settings,
    FileRead,
    FileWrite,
    PeerLive(T),
    PeerControl,
}

// Rule — Control, Settings and Skills record only HTTP 503. Any other surface keeps its exact identity for all observed statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures relay_diagnostic_target_rule(&surface, status, &target)))]
pub fn relay_diagnostic_target<T: Copy>(
    surface: DiagnosticSurface<T>,
    status: u16,
) -> Option<DiagnosticSurface<T>> {
    if status == HTTP_UNAVAILABLE {
        return Some(surface);
    }
    match surface {
        DiagnosticSurface::PeerControl
        | DiagnosticSurface::Settings
        | DiagnosticSurface::Skills => None,
        _ => Some(surface),
    }
}

// Rule — Record only the exact public method and operation pairs for the existing diagnostic surfaces.
#[cfg_attr(verus_keep_ghost, verus_spec(surface => ensures public_diagnostic_surface_rule(method, operation, &surface)))]
pub fn public_diagnostic_surface<T>(
    method: &str,
    operation: Option<&str>,
) -> Option<DiagnosticSurface<T>> {
    let Some(suffix) = operation else {
        return None;
    };
    if method == "GET" && suffix == "environment" {
        return Some(DiagnosticSurface::Environment);
    }
    if (method == "GET" || method == "HEAD") && suffix == "skills" {
        return Some(DiagnosticSurface::Skills);
    }
    if method == "PATCH" && suffix == "settings" {
        return Some(DiagnosticSurface::Settings);
    }
    if method == "POST" && suffix == "files" {
        return Some(DiagnosticSurface::FileWrite);
    }
    if read_route(method, operation) {
        return Some(DiagnosticSurface::FileRead);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InternalDiagnostic {
    Live,
    Control,
}

// Rule — Internal live GET and control POST paths keep their own diagnostic families.
#[cfg_attr(verus_keep_ghost, verus_spec(surface => ensures internal_diagnostic_surface_rule(method, path, surface)))]
pub fn internal_diagnostic_surface(method: &str, path: &[u8]) -> Option<InternalDiagnostic> {
    if method == "GET" && route_literal(path, b"/internal/agent-manager/v1/live/", 0) {
        Some(InternalDiagnostic::Live)
    } else if method == "POST" && route_literal(path, b"/internal/agent-manager/v1/control/", 0) {
        Some(InternalDiagnostic::Control)
    } else {
        None
    }
}

// RFC 9562, section 5.4, UUID version 4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const RANDOM_UUID_VERSION: usize = 4;

// Rule — Only the version bits of a parsed random UUID qualify for request correlation.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures diagnostic_request_version_rule(version, accepted)))]
pub fn diagnostic_request_version(version: usize) -> bool {
    version == RANDOM_UUID_VERSION
}

// Rule — Keep the exact request identifier carried by the peer-live diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(id => ensures diagnostic_live_id_rule(&surface, &id)))]
pub fn diagnostic_live_id<T>(surface: DiagnosticSurface<T>) -> Option<T> {
    match surface {
        DiagnosticSurface::PeerLive(id) => Some(id),
        _ => None,
    }
}

// Rule — Only the two internal peer surfaces use the peer diagnostic path without a hop hash.
#[cfg_attr(verus_keep_ghost, verus_spec(peer => ensures diagnostic_peer_surface_rule(&surface, peer)))]
pub fn diagnostic_peer_surface<T>(surface: DiagnosticSurface<T>) -> bool {
    matches!(
        surface,
        DiagnosticSurface::PeerLive(_) | DiagnosticSurface::PeerControl
    )
}

// Rule — A verified peer write uses the operation label of its exact versioned path and method.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures peer_write_operation_rule(verified, method, path, label)))]
pub fn peer_write_operation(verified: bool, method: &str, path: &[u8]) -> Option<&'static str> {
    if !verified {
        return None;
    }
    if route_literal(path, b"/api/v1/agents/", 0) {
        if method == "PATCH" {
            if route_literal(
                path,
                b"/preferences",
                path.len().saturating_sub(b"/preferences".len()),
            ) {
                return Some("preferences");
            }
            if route_literal(
                path,
                b"/settings",
                path.len().saturating_sub(b"/settings".len()),
            ) {
                return Some("settings");
            }
        }
        if method == "POST"
            && route_literal(
                path,
                b"/skills",
                path.len().saturating_sub(b"/skills".len()),
            )
        {
            return Some("skill_install");
        }
    }
    if method == "POST" && route_literal(path, b"/api/v2/agents/", 0) {
        if route_literal(
            path,
            b"/controls",
            path.len().saturating_sub(b"/controls".len()),
        ) {
            return Some("response_control");
        }
        if route_literal(
            path,
            b"/send-now",
            path.len().saturating_sub(b"/send-now".len()),
        ) {
            return Some("queued_interrupt");
        }
    }
    None
}

// Rule — Only the file-read surface uses the read label in the file diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures diagnostic_file_label_rule(&surface, label)))]
pub fn diagnostic_file_label<T>(surface: DiagnosticSurface<T>) -> &'static str {
    if matches!(surface, DiagnosticSurface::FileRead) {
        "read"
    } else {
        "write"
    }
}

// Rule — Only Settings and Skills record failure to get authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures diagnostic_authorization_rule(&surface, record)))]
pub fn diagnostic_authorization<T>(surface: DiagnosticSurface<T>) -> bool {
    matches!(
        surface,
        DiagnosticSurface::Settings | DiagnosticSurface::Skills
    )
}
