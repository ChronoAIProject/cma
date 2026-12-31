//! Classify request telemetry and plan its final persistence.
use super::provider_keys::key_name_field;
use cma_types::ActivityAction;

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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_action_rule(method, path, control_receipt_path, result)))]
pub fn request_action(method: &str, path: &str, control_receipt_path: &str) -> RequestAction {
    #[allow(
        clippy::byte_char_slices,
        reason = "Verus checks the prefix byte by byte"
    )]
    let auth: &[u8] = &[b'/', b'a', b'u', b't', b'h', b'/'];
    proof! { assert(auth@ =~= seq![b'/', b'a', b'u', b't', b'h', b'/']); }
    if key_name_field(path.as_bytes(), 0, auth).is_some() && path != "/auth/session" {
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
    Refused(u16),
    Failed(u16),
}

// Rule — HTTP 101 and statuses in the success or redirect ranges succeed. Client errors are refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_outcome_rule(status, result)))]
pub fn request_outcome(status: u16) -> RequestOutcome {
    if status == 101 || (200..400).contains(&status) {
        RequestOutcome::Succeeded
    } else if (400..500).contains(&status) {
        RequestOutcome::Refused(status)
    } else {
        RequestOutcome::Failed(status)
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

// Rule — Skip generic activity for health probes, the creation lookup and account deletion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_exclusion_rule(route, creation_lookup, result)))]
pub fn request_excluded(route: &str, creation_lookup: &str) -> bool {
    route == "/livez"
        || route == "/ready"
        || route == "/readyz"
        || route == creation_lookup
        || route == "/api/v1/account/deletion"
}

// Rule — Only a typed unavailable usage view at its exact route and method is suppressed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures usage_view_probe_rule(method, route, status, marked, result)))]
pub fn usage_view_probe(method: &str, route: Option<&str>, status: u16, marked: bool) -> bool {
    if status != 501 || !marked {
        return false;
    }
    let Some(route) = route else {
        return false;
    };
    (method == "GET"
        && (route == "/api/v1/admin/usage/metrics/view" || route == "/api/v1/usage/metrics/view"))
        || (method == "POST"
            && (route == "/api/v1/admin/usage/metrics/initial/view"
                || route == "/api/v1/usage/metrics/initial/view"))
}

// Rule — An audit target accepts only the path parameter belonging to its resource collection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_target_prefix_rule(parent, parameter, result)))]
#[allow(
    clippy::byte_char_slices,
    reason = "Verus checks each prefix byte explicitly"
)]
pub fn audit_target_prefix(parent: &str, parameter: &str) -> Option<[u8; 4]> {
    if parent == "agents" && (parameter == "{id}" || parameter == "{agent_id}") {
        Some([b'a', b'g', b't', b'_'])
    } else if parent == "sandboxes" && (parameter == "{id}" || parameter == "{sandbox_id}") {
        Some([b's', b'b', b'x', b'_'])
    } else if parent == "workspaces" && (parameter == "{id}" || parameter == "{workspace_id}") {
        Some([b'w', b'k', b's', b'_'])
    } else {
        None
    }
}

// Rule — A resource identifier has the selected prefix and exactly 32 lowercase hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_target_value_rule(value@, prefix@, result)))]
pub fn audit_target_value(value: &[u8], prefix: &[u8; 4]) -> bool {
    if value.len() != 36 || key_name_field(value, 0, prefix).is_none() {
        return false;
    }
    let mut index = 4;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 4 <= index <= value.len(), value.len() == 36,
                  forall |i: int| 4 <= i < index ==> audit_target_hex_byte(#[trigger] value@[i]),
        decreases value.len() - index
    ))]
    while index < value.len() {
        let byte = value[index];
        if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(&byte) {
            proof! { assert(exists |i: int| 4 <= i < value.len() && !audit_target_hex_byte(#[trigger] value@[i])); }
            return false;
        }
        index += 1;
    }
    true
}

/// Select the earliest resource identifier in aligned matched-route and request-path segments.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures audit_target_first_rule(segments@, result),
))]
pub fn first_audit_target(segments: &[(&str, &str)]) -> Option<usize> {
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            1 <= index <= segments.len() as int + 1,
            forall |i: int| 1 <= i < index ==> !audit_target_candidate(segments@, i),
        decreases segments.len() as int + 1 - index,
    ))]
    while index < segments.len() {
        let (parameter, value) = segments[index];
        if let Some(prefix) = audit_target_prefix(segments[index - 1].0, parameter) {
            if audit_target_value(value.as_bytes(), &prefix) {
                return Some(index);
            }
        }
        proof! { assert(!audit_target_candidate(segments@, index as int)); }
        index += 1;
    }
    None
}

/// Map the classified request to the retained activity action.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_activity_action_rule(classified, result)))]
pub fn retained_activity_action(classified: RequestAction) -> ActivityAction {
    match classified {
        RequestAction::Authenticate => ActivityAction::Authenticate,
        RequestAction::Read => ActivityAction::Read,
        RequestAction::Create => ActivityAction::Create,
        RequestAction::Update => ActivityAction::Update,
        RequestAction::Delete => ActivityAction::Delete,
    }
}
