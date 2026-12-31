//! Admission and publication decisions for NyxID service evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_evidence_rules_spec.rs");

// Rule — The public management endpoint requires the unadorned HTTPS root.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == management_root_rule(scheme, path, username, password, query, fragment)))]
pub fn management_root_is_allowed(
    scheme: &str,
    path: &str,
    username: &str,
    password: Option<&str>,
    query: Option<&str>,
    fragment: Option<&str>,
) -> bool {
    scheme == "https"
        && path == "/"
        && username.is_empty()
        && password.is_none()
        && query.is_none()
        && fragment.is_none()
}

// Rule — At most 100 required service keys may reach the provider.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == service_evidence_limit(count)))]
pub fn service_evidence_is_bounded(count: usize) -> bool {
    count <= 100
}

// Rule — Only an exact match of the request issuer and configured issuer admits evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == evidence_issuer_rule(requested, configured)))]
pub fn evidence_issuer_matches(requested: &str, configured: &str) -> bool {
    requested == configured
}

// Rule — An exchange token must be nonempty and fit within the existing introspection budget.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == exchanged_token_rule(token)))]
pub fn exchanged_token_is_bounded(token: &str) -> bool {
    let size = token.as_bytes().len();
    size != 0 && size <= 64 * 1024
}

// Rule — Publish the original retirement version only when service evidence has no missing key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_coverage_rule(&version, missing, &result)))]
pub fn retire_for_complete_services<V>(version: V, missing: usize) -> Option<V> {
    if missing == 0 {
        Some(version)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportedGrant {
    Unsupported,
    Missing,
    Listed {
        live: bool,
        legacy: bool,
        whole: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountEvidence {
    Unsupported,
    NotGranted,
    Expired,
    Authorized,
    Partial,
    Unavailable,
}

// Rule — Keep unavailable credential evidence distinct from a missing grant and let expiry precede legacy rejection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == account_consent_rule(observed)))]
pub fn account_consent_evidence(observed: ReportedGrant) -> AccountEvidence {
    match observed {
        ReportedGrant::Unsupported => AccountEvidence::Unsupported,
        ReportedGrant::Missing => AccountEvidence::NotGranted,
        ReportedGrant::Listed { live: false, .. } => AccountEvidence::Expired,
        ReportedGrant::Listed { legacy: true, .. } => AccountEvidence::Unavailable,
        ReportedGrant::Listed { whole: true, .. } => AccountEvidence::Authorized,
        ReportedGrant::Listed { .. } => AccountEvidence::Partial,
    }
}

// Rule — Require a nonempty request that equals the entire ordered authoritative missing selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == exact_requested_services_rule(requested, missing)))]
pub fn exact_requested_services(requested: &[&str], missing: &[&str]) -> bool {
    if requested.is_empty() || requested.len() != missing.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= requested.len(),
            requested.len() == missing.len(),
            requested.len() > 0,
            forall |i: int| 0 <= i < index ==> #[trigger] requested@[i]@ == missing@[i]@,
        decreases requested.len() - index,
    ))]
    while index < requested.len() {
        if requested[index] != missing[index] {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — A complete retirement version needs another provider read only for a nonempty required set.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == retirement_service_read_rule(required)))]
pub fn retirement_requires_service_evidence(required: usize) -> bool {
    required != 0
}

// Rule — A presented review must match current evidence, while an omitted review leaves no comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == reviewed_consent_rule(reviewed, observed)))]
pub fn reviewed_consent_matches(reviewed: Option<&str>, observed: Option<&str>) -> bool {
    match reviewed {
        None => true,
        Some(reviewed) => match observed {
            Some(observed) => reviewed == observed,
            None => false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ConsentQueryScope<'a> {
    pub scope: &'a str,
    pub incremental: bool,
}

// Rule — Keep the live scope verbatim for incremental requests, with the existing fallback otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_query_scope_rule(current, &result)))]
pub fn consent_query_scope(current: Option<&str>) -> ConsentQueryScope<'_> {
    match current {
        Some(scope) => ConsentQueryScope {
            scope,
            incremental: true,
        },
        None => ConsentQueryScope {
            scope: "openid profile email roles proxy",
            incremental: false,
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RedemptionEvidence<'a, T> {
    Listed(&'a T),
    ConfirmedToken,
    Absent,
}

// Rule — Only the provider's unsupported-credential response can use token evidence as a fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redemption_evidence_rule(read, &result)))]
pub fn redemption_evidence<T>(
    read: &crate::service_consent_rules::ConsentRead<T>,
) -> RedemptionEvidence<'_, T> {
    use crate::service_consent_rules::ConsentRead;
    match read {
        ConsentRead::Available(Some(grant)) => RedemptionEvidence::Listed(grant),
        ConsentRead::Available(None) => RedemptionEvidence::Absent,
        ConsentRead::UnsupportedCredential => RedemptionEvidence::ConfirmedToken,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderClient<'a> {
    pub base_url: &'a str,
    pub client_id: &'a str,
    pub client_secret: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderClientPlan<'a> {
    pub client: ProviderClient<'a>,
    pub base_end: usize,
}

// Rule — Select only the configured provider client and remove exactly its trailing ASCII slashes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_client_rule(&configured, &result)))]
pub fn provider_client(configured: Option<ProviderClient<'_>>) -> Option<ProviderClientPlan<'_>> {
    let client = configured?;
    let bytes = client.base_url.as_bytes();
    let mut end = bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= bytes.len(),
            bytes@ == client.base_url.spec_bytes(),
            forall |at: int| end <= at < bytes.len() ==> #[trigger] bytes@[at] == 47u8,
        decreases end,
    ))]
    while end > 0 && bytes[end - 1] == b'/' {
        end -= 1;
    }
    Some(ProviderClientPlan {
        client,
        base_end: end,
    })
}

// Rule — Mark only the exact unsupported provider response as unsupported scope evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == unsupported_scope_rule(read)))]
pub fn unsupported_scope<T>(read: &crate::service_consent_rules::ConsentRead<T>) -> bool {
    matches!(
        read,
        crate::service_consent_rules::ConsentRead::UnsupportedCredential
    )
}

// Rule — Keep the original successful credential and treat any failed read as unavailable evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_observation_rule(&read, &result)))]
pub fn credential_observation<T, E>(read: Result<T, E>) -> Option<T> {
    read.ok()
}

// Rule — Inspect the original endpoints in browser authorization, API token and API introspection order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_endpoint_rule(authorization, token, introspection, browser, api, &result)))]
pub fn discovery_endpoint_plan<'a, Endpoint, Origin>(
    authorization: &'a Endpoint,
    token: &'a Endpoint,
    introspection: &'a Endpoint,
    browser: &'a Origin,
    api: &'a Origin,
) -> [(&'a Endpoint, &'a Origin); 3] {
    [(authorization, browser), (token, api), (introspection, api)]
}
