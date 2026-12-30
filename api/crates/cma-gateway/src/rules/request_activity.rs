//! Classify request telemetry and plan its final persistence.
use super::provider_keys::key_name_field;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("request_activity_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestAction {
    Authenticate,
    Read,
    Create,
    Update,
    Delete,
}

// Rule — Authentication routes take priority over method classification, except for the session read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_action_rule(method, path, path_bytes@, control_receipt_path, result)))]
pub fn request_action(
    method: &str,
    path: &str,
    path_bytes: &[u8],
    control_receipt_path: &str,
) -> RequestAction {
    #[allow(
        clippy::byte_char_slices,
        reason = "Verus checks the prefix byte by byte"
    )]
    let auth: &[u8] = &[b'/', b'a', b'u', b't', b'h', b'/'];
    proof! { assert(auth@ =~= seq![b'/', b'a', b'u', b't', b'h', b'/']); }
    if key_name_field(path_bytes, 0, auth).is_some() && path != "/auth/session" {
        return RequestAction::Authenticate;
    }
    if method == "POST" {
        if path == "/api/v1/profile-authoring/repositories/resolve"
            || path == "/api/v1/admin/usage/metrics/options"
            || path == control_receipt_path
        {
            RequestAction::Read
        } else {
            RequestAction::Create
        }
    } else if method == "PUT" || method == "PATCH" {
        RequestAction::Update
    } else if method == "DELETE" {
        RequestAction::Delete
    } else {
        RequestAction::Read
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestOutcome {
    Succeeded,
    Refused,
    Failed,
}

// Rule — HTTP 101 and statuses in the success or redirect ranges succeed. Client errors are refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_outcome_rule(status, result)))]
pub fn request_outcome(status: u16) -> RequestOutcome {
    if status == 101 || (200..400).contains(&status) {
        RequestOutcome::Succeeded
    } else if (400..500).contains(&status) {
        RequestOutcome::Refused
    } else {
        RequestOutcome::Failed
    }
}

// Rule — Preserve the supplied matched route, using the legacy unknown route only when absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_route_rule(route, result)))]
pub fn request_route(route: Option<&str>) -> &str {
    route.unwrap_or("unknown")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RequestWrite<T> {
    pub sink: Option<T>,
    pub details: bool,
}

// Rule — A retained record keeps its exact destination and carries HTTP detail only for the six supported methods.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_write_rule(retained, sink, method, result)))]
pub fn request_write<T>(retained: bool, sink: Option<T>, method: &str) -> Option<RequestWrite<T>> {
    if !retained {
        return None;
    }
    let details = method == "GET"
        || method == "HEAD"
        || method == "POST"
        || method == "PUT"
        || method == "PATCH"
        || method == "DELETE";
    Some(RequestWrite { sink, details })
}
