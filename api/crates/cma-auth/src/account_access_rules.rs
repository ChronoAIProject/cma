//! Authority checks for direct personal keys on account and Bot routes.

use cma_types::SubjectId;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("account_access_rules_spec.rs");

// Rule — Expose the exact key ID only for an independent, unbound and fully identified key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_key_identity_rule(independent_expiry, bound, id, has_digest, result)))]
pub fn account_key_identity<T>(
    independent_expiry: Option<Option<T>>,
    bound: bool,
    id: Option<&str>,
    has_digest: bool,
) -> Option<(&str, Option<T>)> {
    match (independent_expiry, id) {
        (Some(expiry), Some(id)) if !bound && has_digest => Some((id, expiry)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AccountReadRoute {
    Refuse,
    Session,
    Audit,
}

// Rule — A direct key may read only the exact GET account routes, and export requires Sandbox access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures account_read_route_rule(method, path, verified_proxy, direct_key, can_export, result)))]
pub fn account_read_route(
    method: &str,
    path: &str,
    verified_proxy: bool,
    direct_key: bool,
    can_export: bool,
) -> AccountReadRoute {
    if method != "GET" || verified_proxy || !direct_key {
        return AccountReadRoute::Refuse;
    }
    if path == "/auth/session" {
        AccountReadRoute::Session
    } else if path == "/api/v1/account/quota"
        || path == "/api/v1/account/legal-consent"
        || path == "/api/v1/account/deletion"
        || can_export
            && (path == "/api/v1/account/privacy-export"
                || path == "/api/v1/account/privacy-export/agents/{id}/transcript")
    {
        AccountReadRoute::Audit
    } else {
        AccountReadRoute::Refuse
    }
}

// Rule — Only owner sessions can supply deletion write authority. An eligible key may read deletion status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_read_access_rule(owner, key_read, method, path, result)))]
pub fn deletion_read_access(owner: bool, key_read: bool, method: &str, path: &str) -> bool {
    owner || (key_read && method == "GET" && path == "/api/v1/account/deletion")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BotKeyRoute {
    Refuse,
    ReadLocally,
    VerifyLogin,
    AttachLogin,
}

// Rule — Management capability is required, and only inline creation carries the renewable login.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_key_route_rule(method, route, can_manage, result)))]
pub fn bot_key_route(method: &str, route: &str, can_manage: bool) -> BotKeyRoute {
    if !can_manage {
        BotKeyRoute::Refuse
    } else if (method == "GET" || method == "HEAD")
        && (route == "/api/v1/bots" || route == "/api/v1/bots/{bot_id}")
    {
        BotKeyRoute::ReadLocally
    } else if method == "POST" && route == "/api/v1/bots" {
        BotKeyRoute::AttachLogin
    } else {
        BotKeyRoute::VerifyLogin
    }
}

// Rule — A stored or resolved subject must match the exact identity that requested the lookup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lookup_subject_rule(expected, observed, result)))]
pub fn matches_lookup_subject(expected: &SubjectId, observed: &SubjectId) -> bool {
    expected.as_str() == observed.as_str()
}

// Rule — A creation outcome may only be returned under the same owner, same key and live Sandbox capability.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_key_readback_rule(owner, observed_owner, key_id, observed_key, sandbox_access, result)))]
pub fn creation_key_readback(
    owner: &SubjectId,
    observed_owner: &SubjectId,
    key_id: &str,
    observed_key: Option<&str>,
    sandbox_access: bool,
) -> bool {
    let key_matches = match observed_key {
        Some(observed) => observed == key_id,
        None => false,
    };
    matches_lookup_subject(owner, observed_owner) && key_matches && sandbox_access
}

// Rule — Show export only to the same eligible caller under current owner or account-read authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures privacy_export_visible_rule(caller, owner, reader, erasing, enabled, sandbox_access, result)))]
pub fn privacy_export_visible(
    caller: &SubjectId,
    owner: Option<&SubjectId>,
    reader: Option<&SubjectId>,
    erasing: bool,
    enabled: bool,
    sandbox_access: bool,
) -> bool {
    let owner_matches = match owner {
        Some(owner) => owner.as_str() == caller.as_str(),
        None => false,
    };
    let reader_matches = match reader {
        Some(reader) => reader.as_str() == caller.as_str(),
        None => false,
    };
    !erasing && enabled && sandbox_access && (owner_matches || reader_matches)
}

// Rule — Attribute subscription decisions to the exact scoped caller and carry only an agent-key ID for hashing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures subscription_audit_rule(person, signed, key_id, result)))]
pub fn subscription_audit(
    person: bool,
    signed: bool,
    key_id: Option<&str>,
) -> Option<(&'static str, Option<&str>)> {
    if person {
        Some((if signed { "signed_person" } else { "owner" }, None))
    } else if let Some(id) = key_id {
        Some(("agent_key", Some(id)))
    } else {
        None
    }
}

// Rule — No expiry stays live; an expiry must be strictly later than the observed time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_expiry_rule(remaining, result)))]
pub fn optional_expiry_live(remaining: Option<Option<u128>>) -> bool {
    match remaining {
        None => true,
        Some(Some(nanos)) => nanos > 0,
        Some(None) => false,
    }
}

// Rule — An absent capability ceiling leaves the owner check to the live credential.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_ceiling_rule(live, ceiling, result)))]
pub fn creation_ceiling_allows(live: bool, ceiling: Option<bool>) -> bool {
    live && ceiling != Some(false)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreationRecheck {
    None,
    Standing,
    StandingAndKey,
}

// Rule — Recheck standing after successful and conflicting readbacks. A key must also be re-resolved.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures creation_recheck_rule(status, key, result)))]
pub fn creation_recheck(status: u16, key: bool) -> CreationRecheck {
    if matches!(status, 200..=299 | 409) {
        if key {
            CreationRecheck::StandingAndKey
        } else {
            CreationRecheck::Standing
        }
    } else {
        CreationRecheck::None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ApprovalScopeRefusal {
    ConnectionRequired,
    OwnerRequired,
    Unavailable,
    Forbidden,
}

// Rule — Keep a missing scope connection, missing owner authority and retryable issuer refusal distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures approval_scope_refusal_rule(missing_grant, unavailable, status, result)))]
pub fn approval_scope_refusal(
    missing_grant: bool,
    unavailable: bool,
    status: Option<u16>,
) -> ApprovalScopeRefusal {
    if missing_grant || status == Some(409) {
        ApprovalScopeRefusal::ConnectionRequired
    } else if status == Some(401) {
        ApprovalScopeRefusal::OwnerRequired
    } else if unavailable || matches!(status, Some(429 | 500..=599)) {
        ApprovalScopeRefusal::Unavailable
    } else {
        ApprovalScopeRefusal::Forbidden
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BotScopeOutcome {
    Allow,
    Forbidden,
    Unavailable,
}

// Rule — Scope refusal denies Bot admission; transient authority failure and timeout remain retryable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_scope_outcome_rule(provider_result, result)))]
pub fn bot_scope_outcome(provider_result: Option<Result<(), bool>>) -> BotScopeOutcome {
    match provider_result {
        Some(Ok(())) => BotScopeOutcome::Allow,
        Some(Err(false)) => BotScopeOutcome::Forbidden,
        Some(Err(true)) | None => BotScopeOutcome::Unavailable,
    }
}

// formal: core — Convert the clock observation to the exact remaining duration. | account_access_rules::optional_expiry_live
pub(crate) fn observed_expiry_live(expires_at: Option<std::time::SystemTime>) -> bool {
    optional_expiry_live(expires_at.map(|end| {
        end.duration_since(std::time::SystemTime::now())
            .ok()
            .map(|remaining| remaining.as_nanos())
    }))
}

// Rule — A direct key may use only the grant status read and the owner link request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_key_route_rule(method, path, result)))]
pub fn owner_link_key_route(method: &str, path: &str) -> bool {
    (method == "GET" && path == "/auth/service-authorization")
        || (method == "POST" && path == "/auth/service-authorization/start")
}

// Rule — An owner link carries one full SHA-256 digest and at most the skills catalog purpose.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_selectors_rule(digest_bytes, purpose, result)))]
pub fn owner_link_selectors(digest_bytes: usize, purpose: Option<&str>) -> bool {
    let known_purpose = match purpose {
        Some(purpose) => purpose == "skill_catalog",
        None => true,
    };
    digest_bytes == 64 && known_purpose
}

// Rule — Unreadable consent is unknown, and authorized means that no service is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_link_status_rule(unreadable, missing, result)))]
pub fn owner_link_status(unreadable: bool, missing: bool) -> &'static str {
    if unreadable {
        "unknown"
    } else if missing {
        "authorization_required"
    } else {
        "authorized"
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerReview {
    Changed,
    Show,
    Begin,
}

// Rule — Consent begins only on a current link, when the owner confirms the exact services shown and one is still missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_review_rule(link_current, confirmed, missing, result)))]
pub fn owner_review(link_current: bool, confirmed: Option<bool>, missing: bool) -> OwnerReview {
    if !link_current {
        return OwnerReview::Changed;
    }
    match confirmed {
        None => OwnerReview::Show,
        Some(true) if missing => OwnerReview::Begin,
        Some(_) => OwnerReview::Changed,
    }
}

// Rule — A person whom NyxID vouches for, with no Agent binding, may read only the exact account limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures signed_person_quota_rule(verified_proxy, person, bound, method, path, result)))]
pub fn signed_person_reads_quota(
    verified_proxy: bool,
    person: bool,
    bound: bool,
    method: &str,
    path: &str,
) -> bool {
    verified_proxy && person && !bound && method == "GET" && path == "/api/v1/account/quota"
}

// Rule — Read owner-link provider evidence only for a nonempty required service set.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures owner_link_requires_services_rule(required_count, allowed),
))]
pub fn owner_link_has_required_services(required_count: usize) -> bool {
    required_count > 0
}

// Rule — A supplied previous link must equal the newly constructed link.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures owner_link_previous_matches_rule(current, previous, matches),
))]
pub fn owner_link_previous_matches(current: &str, previous: Option<&str>) -> bool {
    match previous {
        Some(previous) => previous == current,
        None => true,
    }
}

// Rule — A retained key can read grants only with verified owner authority and Sandbox access.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures retained_owner_access_rule(owner_authority, sandbox_access, allowed),
))]
pub fn allows_retained_owner_access(owner_authority: bool, sandbox_access: bool) -> bool {
    owner_authority && sandbox_access
}

// Rule — Require the complete ordered provider key selection and only missing keys from that selection.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures owner_link_service_scope_rule(required@, reported@, missing@, accepted),
))]
pub fn owner_link_service_scope(required: &[&str], reported: &[&str], missing: &[&str]) -> bool {
    if required.is_empty() || required.len() != reported.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= required.len(),
            required.len() == reported.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] reported@[i]@ == required@[i]@,
        decreases required.len() - index,
    ))]
    while index < required.len() {
        if required[index] != reported[index] {
            return false;
        }
        index += 1;
    }
    missing.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(found: bool => ensures found == has_service_key(required@, key)))]
        |key: &&str| -> bool {
            required.iter().any(
                #[cfg_attr(verus_keep_ghost, verus_spec(same: bool => ensures same == (candidate@ == key@)))]
                |candidate: &&str| -> bool { *candidate == *key },
            )
        },
    )
}

// Rule — The parsed root is the exact HTTPS origin in the configured public URL.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures owner_link_public_origin_rule(scheme, path, serialized_origin, configured_origin, accepted),
))]
pub fn owner_link_public_origin(
    scheme: &str,
    path: &str,
    serialized_origin: &str,
    configured_origin: &str,
) -> bool {
    scheme == "https" && path == "/" && serialized_origin == configured_origin
}

// Rule — A rendered owner link fits in the 7500-byte public link budget.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures owner_link_length_rule(bytes, accepted),
))]
pub fn owner_link_length_allowed(bytes: usize) -> bool {
    // Leave room for the method and HTTP version on an 8 KiB request line.
    const MAX_OWNER_LINK_BYTES: usize = 7500;
    bytes <= MAX_OWNER_LINK_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ServiceAccountRead {
    DirectKey,
    RetainedOwner,
    Forbidden,
}

// Rule — Read a direct key through its bound reader; a browser read needs its own retained authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_account_read_rule(has_key_reader, retained, subject, owner_authority, result),
))]
pub fn service_account_read(
    has_key_reader: bool,
    retained: bool,
    subject: &str,
    owner_authority: Option<&str>,
) -> ServiceAccountRead {
    if has_key_reader {
        return ServiceAccountRead::DirectKey;
    }
    match owner_authority {
        Some(owner) if retained && owner == subject => ServiceAccountRead::RetainedOwner,
        _ => ServiceAccountRead::Forbidden,
    }
}

// Rule — A direct key sees only the plain provider consent settings destination.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures service_account_management_path_rule(for_key, path, query, fragment, allowed),
))]
pub fn service_account_management_path(
    for_key: bool,
    path: &str,
    query: Option<&str>,
    fragment: Option<&str>,
) -> bool {
    !for_key || (path == "/settings/consents" && query.is_none() && fragment.is_none())
}

// Rule — The login belongs to the requested subject and has not reached its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(live =>
    ensures service_account_session_rule(subject, stored_subject, remaining_nanos, live),
))]
pub fn service_account_session(
    subject: &str,
    stored_subject: &str,
    remaining_nanos: Option<u128>,
) -> bool {
    subject == stored_subject && crate::rules::browser_expiry_is_live(remaining_nanos)
}

/// The tuple fields of a parsed URL origin.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ServiceOrigin<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub port: u16,
}

// Rule — The provider target is HTTPS, has no user information and matches the full configured origin.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures service_account_provider_origin_rule(actual, configured, username, password, allowed),
))]
pub fn service_account_provider_origin(
    actual: &ServiceOrigin<'_>,
    configured: &ServiceOrigin<'_>,
    username: &str,
    password: Option<&str>,
) -> bool {
    actual.scheme == "https"
        && username.is_empty()
        && password.is_none()
        && actual.scheme == configured.scheme
        && actual.host == configured.host
        && actual.port == configured.port
}
