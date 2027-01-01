//! Public relay admission and refusal policy.

use cma_types::resource_access::{AccessError, AccessPurpose, MembershipError, ResourceCapability};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_public_access_policy_spec.rs");

// RFC 9110, sections 15.5.1–15.5.6 and 15.5.10.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_BAD_REQUEST: u16 = 400;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_UNAUTHORIZED: u16 = 401;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_FORBIDDEN: u16 = 403;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_NOT_FOUND: u16 = 404;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_METHOD_NOT_ALLOWED: u16 = 405;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_CONFLICT: u16 = 409;

// RFC 6585, section 4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_TOO_MANY_REQUESTS: u16 = 429;

// Rule — Each public relay refusal status uses its original problem code.
#[cfg_attr(verus_keep_ghost, verus_spec(code => ensures relay_public_refusal_code_rule(status, code)))]
pub fn relay_public_refusal_code(status: u16) -> &'static str {
    match status {
        HTTP_UNAUTHORIZED => "authentication_required",
        HTTP_FORBIDDEN => "resource_forbidden",
        HTTP_NOT_FOUND => "resource_not_found",
        HTTP_METHOD_NOT_ALLOWED => "method_not_allowed",
        HTTP_CONFLICT => "resource_access_changed",
        HTTP_BAD_REQUEST => "invalid_resource_operation",
        HTTP_TOO_MANY_REQUESTS => "share_capacity",
        _ => "resource_access_unavailable",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicOperation {
    Preferences,
    Settings,
    Models,
    Skills,
    Recovery,
    Attachment,
    Files(ResourceCapability, bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicRoute {
    Operation(RelayPublicOperation),
    BrowserControlRead,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicRefusal {
    MissingAgentRoute,
    UnsupportedOperation,
}

// Rule — Qualify the exact public method and operation before any access effects.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_public_route_rule(method, operation, &result)))]
pub fn relay_public_route(
    method: &str,
    operation: Option<&str>,
) -> Result<RelayPublicRoute, RelayPublicRefusal> {
    use RelayPublicOperation::*;
    use ResourceCapability::*;

    let Some(suffix) = operation else {
        return Err(RelayPublicRefusal::MissingAgentRoute);
    };
    let read = method == "GET" || method == "HEAD";
    let post = method == "POST";
    let delete = method == "DELETE";
    let patch = method == "PATCH";
    let selected = if patch && suffix == "preferences" {
        Preferences
    } else if patch && suffix == "settings" {
        Settings
    } else if read && suffix == "models" {
        Models
    } else if (read || post) && suffix == "skills" {
        Skills
    } else if post && suffix == "recover-worktree" {
        Recovery
    } else if post && suffix == "attachments" {
        Attachment
    } else if read && suffix == "environment" {
        Files(ViewDetails, false)
    } else if read
        && (suffix == "files/tree" || suffix == "files/content" || suffix == "files/download")
    {
        Files(ViewFiles, false)
    } else if ((post || delete) && suffix == "files") || (post && suffix == "files/rename") {
        Files(OperateAgent, true)
    } else if (read || delete) && suffix == "browser" {
        Files(ViewHistory, false)
    } else if (method == "PUT" && suffix == "browser") || (post && suffix == "browser/control") {
        Files(ManageSharing, true)
    } else if read && suffix == "browser/control" {
        return Ok(RelayPublicRoute::BrowserControlRead);
    } else {
        return Err(RelayPublicRefusal::UnsupportedOperation);
    };
    Ok(RelayPublicRoute::Operation(selected))
}

// Rule — Only the decoded operation_id key requests browser-control authority.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures relay_browser_query_key_rule(key, found)))]
pub fn relay_browser_query_key(key: &str) -> bool {
    key == "operation_id"
}

// Rule — Browser-control reads with an operation ID need ManageSharing and other reads need ViewHistory.
#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures relay_browser_read_rule(operation_id_present, &operation)))]
pub fn relay_browser_read(operation_id_present: bool) -> RelayPublicOperation {
    let capability = if operation_id_present {
        ResourceCapability::ManageSharing
    } else {
        ResourceCapability::ViewHistory
    };
    RelayPublicOperation::Files(capability, false)
}

// Rule — Browser control history uses ManageSharing exactly when a decoded operation_id key appears.
#[cfg_attr(verus_keep_ghost, verus_spec(operation => ensures relay_browser_query_rule(keys@, &operation)))]
pub fn relay_browser_query(keys: &[&str]) -> RelayPublicOperation {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            0 <= index <= keys.len(),
            forall |i: int| 0 <= i < index ==> !relay_browser_query_key_rule(#[trigger] keys@[i], true),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if relay_browser_query_key(keys[index]) {
            return relay_browser_read(true);
        }
        index += 1;
    }
    relay_browser_read(false)
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicEntryRefusal {
    Unavailable,
    MissingRequester,
}

// Rule — Missing authorization configuration takes precedence. Otherwise carry the exact port and request into authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_public_entry_rule(&access, &request, &result)))]
pub fn relay_public_entry<Access, Request>(
    access: Option<Access>,
    request: Option<Request>,
) -> Result<(Access, Request), RelayPublicEntryRefusal> {
    let Some(access) = access else {
        return Err(RelayPublicEntryRefusal::Unavailable);
    };
    let Some(request) = request else {
        return Err(RelayPublicEntryRefusal::MissingRequester);
    };
    Ok((access, request))
}

// Rule — A supplied mismatched proof refuses. An absent proof or an exact match proceeds.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures relay_browser_matches_rule(observed, allowed)))]
pub fn relay_browser_matches(observed: Option<bool>) -> bool {
    !matches!(observed, Some(false))
}

// formal: core — Check the browser proof before asking for peer evidence and stop at the first mismatch. | relay_public_access_policy::relay_browser_matches
pub fn relay_browser_match_order(
    browser: Option<bool>,
    observe_peer: impl FnOnce() -> Option<bool>,
) -> bool {
    relay_browser_matches(browser) && relay_browser_matches(observe_peer())
}

// RFC 9110, section 15.6.4.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const HTTP_SERVICE_UNAVAILABLE: u16 = 503;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayAccessStoreFailure {
    ShareRecipientUnavailable,
    NotFound,
    Conflict,
    Corrupt,
    AgentSandboxAbsent,
    Unavailable,
    UnsafeInteractiveShare,
    Capacity,
    Invalid,
    IdempotencyConflict,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayAccessFailure {
    AccountDeletionInProgress,
    OwnerAgentSandboxMissing,
    Access(AccessError),
    Store(RelayAccessStoreFailure),
    Membership(MembershipError),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayReadFailure {
    Access(RelayAccessFailure),
    Forbidden,
    NotFound,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicFailure {
    AccountDeletionInProgress,
    Status(u16),
}

// Rule — Preserve each public access refusal family and the distinct account-deletion response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_access_failure_rule(&failure, &result)))]
pub fn relay_access_failure(failure: RelayAccessFailure) -> RelayPublicFailure {
    use RelayAccessFailure::*;
    use RelayAccessStoreFailure as StoreFailure;

    let status = match failure {
        AccountDeletionInProgress => return RelayPublicFailure::AccountDeletionInProgress,
        Store(StoreFailure::ShareRecipientUnavailable | StoreFailure::NotFound)
        | Access(AccessError::NotFound) => HTTP_NOT_FOUND,
        Access(AccessError::Forbidden) | Membership(MembershipError::NotMember) => HTTP_FORBIDDEN,
        Access(AccessError::UnsafeInteractiveShare)
        | Store(
            StoreFailure::UnsafeInteractiveShare
            | StoreFailure::Conflict
            | StoreFailure::IdempotencyConflict,
        ) => HTTP_CONFLICT,
        Store(StoreFailure::Invalid) => HTTP_BAD_REQUEST,
        Store(StoreFailure::Capacity) => HTTP_TOO_MANY_REQUESTS,
        Access(AccessError::RevalidationRequired)
        | Membership(_)
        | OwnerAgentSandboxMissing
        | Store(
            StoreFailure::Unavailable | StoreFailure::Corrupt | StoreFailure::AgentSandboxAbsent,
        ) => HTTP_SERVICE_UNAVAILABLE,
    };
    RelayPublicFailure::Status(status)
}

// Rule — Agent read failures keep their own status mapping and preserve the nested account-deletion response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_read_failure_rule(&failure, &result)))]
pub fn relay_read_failure(failure: RelayReadFailure) -> RelayPublicFailure {
    match failure {
        RelayReadFailure::Access(RelayAccessFailure::AccountDeletionInProgress) => {
            RelayPublicFailure::AccountDeletionInProgress
        }
        RelayReadFailure::NotFound => RelayPublicFailure::Status(HTTP_NOT_FOUND),
        RelayReadFailure::Forbidden => RelayPublicFailure::Status(HTTP_FORBIDDEN),
        RelayReadFailure::Access(_) | RelayReadFailure::Other => {
            RelayPublicFailure::Status(HTTP_SERVICE_UNAVAILABLE)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicNonFile {
    PreferencesOrSettings,
    Models,
    Skills,
    Recovery,
    Attachment,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RelayPublicAction {
    Files(ResourceCapability, bool),
    NonFile(RelayPublicNonFile),
}

// Rule — Keep the original file capability and mutation flag, or dispatch the original non-file authority action.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures relay_public_action_rule(&operation, &action)))]
pub fn relay_public_action(operation: RelayPublicOperation) -> RelayPublicAction {
    use RelayPublicOperation::*;

    let action = match operation {
        Preferences | Settings => RelayPublicNonFile::PreferencesOrSettings,
        Models => RelayPublicNonFile::Models,
        Skills => RelayPublicNonFile::Skills,
        Recovery => RelayPublicNonFile::Recovery,
        Attachment => RelayPublicNonFile::Attachment,
        Files(capability, mutation) => return RelayPublicAction::Files(capability, mutation),
    };
    RelayPublicAction::NonFile(action)
}

// Rule — Only a verified principal with the required capability may enter mutation authorization.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures relay_mutation_principal_rule(observed_permission, allowed)))]
pub fn relay_mutation_principal(observed_permission: Option<bool>) -> bool {
    matches!(observed_permission, Some(true))
}

// Rule — The original mutation timestamp is carried into authorization. Reads have no mutation timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(purpose => ensures relay_file_purpose_rule(&started_at, &purpose)))]
pub fn relay_file_purpose<Time>(started_at: Option<Time>) -> AccessPurpose<Time> {
    match started_at {
        Some(started_at) => AccessPurpose::Mutation { started_at },
        None => AccessPurpose::Read,
    }
}

// Rule — A wrapped access failure keeps its original refusal. Other lower failures are unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_wrapped_access_failure_rule(&failure, &result)))]
pub fn relay_wrapped_access_failure(failure: Option<RelayAccessFailure>) -> RelayPublicFailure {
    match failure {
        Some(failure) => relay_access_failure(failure),
        None => RelayPublicFailure::Status(HTTP_SERVICE_UNAVAILABLE),
    }
}
