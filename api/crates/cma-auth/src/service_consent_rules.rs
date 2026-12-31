//! Selection of current consent evidence and its exact service scope.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_consent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientConsent {
    Absent,
    Selected(usize),
    Ambiguous { first: usize, second: usize },
}

// Rule — A consent row is usable only when exactly one row has the configured client ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures client_consent_rule(clients, configured, result)))]
pub fn select_client_consent(clients: &[&str], configured: &str) -> ClientConsent {
    let mut selected = None;
    let mut i = 0;
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(
            invariant
                i <= clients.len(),
                consent_prefix_selection(clients@, configured, i as int, selected),
            decreases clients.len() - i
        )
    )]
    while i < clients.len() {
        if clients[i] == configured {
            if let Some(first) = selected {
                return ClientConsent::Ambiguous { first, second: i };
            }
            selected = Some(i);
        }
        i += 1;
    }
    match selected {
        Some(i) => ClientConsent::Selected(i),
        None => ClientConsent::Absent,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentExpiry {
    Omitted,
    Parsed(u64),
    Malformed,
}

// Rule — An omitted expiry is live and a parsed expiry is live only strictly before its deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_expiry_rule(expiry, now, result)))]
pub fn consent_is_live(expiry: ConsentExpiry, now: u64) -> Option<bool> {
    match expiry {
        ConsentExpiry::Omitted => Some(true),
        ConsentExpiry::Malformed => None,
        ConsentExpiry::Parsed(deadline) => Some(deadline > now),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LiveConsentScope<'a> {
    pub legacy_unrestricted: bool,
    pub scope_words: &'a [&'a str],
    pub allow_all_services: bool,
    pub allowed_service_ids: &'a [&'a str],
}

// Rule — Require an exact token match. Duplicate matches still establish membership.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_list_membership(values, target)))]
pub fn consent_list_contains(values: &[&str], target: &str) -> bool {
    values.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(matches: bool => ensures matches == ((*value)@ == target@)))]
        |value: &&str| *value == target,
    )
}

// Rule — A live consent requires the proxy scope and no legacy admission. Each result bit
// reports whether its original provider service ID is missing from the checked grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures consent_service_mask_rule(scope, provider_ids, &result)))]
pub fn missing_service_mask(
    scope: Option<&LiveConsentScope<'_>>,
    provider_ids: &[&str],
) -> Option<Vec<bool>> {
    if let Some(granted) = scope {
        if granted.legacy_unrestricted || !consent_list_contains(granted.scope_words, "proxy") {
            return None;
        }
    }
    let mut missing = Vec::new();
    let mut i = 0;
    #[cfg_attr(
        verus_keep_ghost,
        verus_spec(
            invariant
                i <= provider_ids.len(),
                missing@.len() == i,
                consent_scope_is_admitted(scope),
                consent_service_mask_prefix(scope, provider_ids@, missing@),
            decreases provider_ids.len() - i
        )
    )]
    while i < provider_ids.len() {
        missing.push(match scope {
            Some(granted) => {
                !granted.allow_all_services
                    && !consent_list_contains(granted.allowed_service_ids, provider_ids[i])
            }
            None => true,
        });
        i += 1;
    }
    Some(missing)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentHttp {
    Listing,
    InspectForbidden,
    Unavailable,
}

// Rule — Read a listing only on HTTP success and inspect the typed denial only for Forbidden.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_http_rule(status)))]
pub fn consent_http_plan(status: u16) -> ConsentHttp {
    // The success class and Forbidden are defined in RFC 9110 §15.3 and §15.5.4.
    match status {
        200..=299 => ConsentHttp::Listing,
        403 => ConsentHttp::InspectForbidden,
        _ => ConsentHttp::Unavailable,
    }
}

// Rule — Only the complete NyxID unsupported OAuth-client denial permits that fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_unsupported_client_rule(error, code, reason, credential)))]
pub fn consent_is_unsupported_client(
    error: Option<&str>,
    code: Option<u64>,
    reason: Option<&str>,
    credential: Option<&str>,
) -> bool {
    let (Some(error), Some(code), Some(reason), Some(credential)) =
        (error, code, reason, credential)
    else {
        return false;
    };
    // NyxID backend/src/errors/mod.rs maps Forbidden to 1002. The structured reason
    // and credential type are pinned in backend/src/mw/auth_denial_tests.rs.
    error == "forbidden"
        && code == 1002
        && reason == "credential_type_unsupported"
        && credential == "oauth_client"
}

// Rule — Only the HTTP success class can supply a provider JSON response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_json_status_rule(status)))]
pub fn consent_json_status(status: u16) -> bool {
    matches!(consent_http_plan(status), ConsentHttp::Listing)
}

// Rule — Buffer another provider chunk only while the complete body fits in one MiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_body_budget_rule(buffered, chunk)))]
pub fn consent_body_can_append(buffered: usize, chunk: usize) -> bool {
    buffered <= 1024 * 1024 && chunk <= 1024 * 1024 - buffered
}

// Rule — Read a retirement authority only for a nonlegacy grant with both raw identity fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_fields_rule(id, granted_at, legacy, result)))]
pub fn retirement_fields<'a>(
    id: Option<&'a str>,
    granted_at: Option<&'a str>,
    legacy: bool,
) -> Option<(&'a str, &'a str)> {
    if legacy {
        None
    } else {
        Some((id?, granted_at?))
    }
}

// Rule — Accept only a parseable timestamp strictly after the Unix epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_millis_rule(parsed, result)))]
pub fn retirement_millis(parsed: Option<i64>) -> Option<u64> {
    let millis = parsed?;
    if millis > 0 {
        Some(millis as u64)
    } else {
        None
    }
}

// Rule — A confirmed token has exactly three segments, nonempty header and signature,
// and a payload of at most 64 KiB before decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_grant_payload_rule(header, payload, signature, extra, result)))]
pub fn confirmed_grant_payload<'a>(
    header: Option<&str>,
    payload: Option<&'a str>,
    signature: Option<&str>,
    extra: Option<&str>,
) -> Option<&'a str> {
    let (Some(header), Some(payload), Some(signature), None) = (header, payload, signature, extra)
    else {
        return None;
    };
    if header.as_bytes().is_empty()
        || signature.as_bytes().is_empty()
        || payload.as_bytes().len() > 64 * 1024
    {
        None
    } else {
        Some(payload)
    }
}

// Rule — Both complete introspection evidence lists must be present and fit the per-list bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_grant_rule(ids, resources, result)))]
pub fn bounded_confirmed_grant<'a, Id, Resource>(
    ids: Option<&'a [Id]>,
    resources: Option<&'a [Resource]>,
) -> Option<(&'a [Id], &'a [Resource])> {
    let (ids, resources) = (ids?, resources?);
    if ids.len() > 1024 || resources.len() > 1024 {
        None
    } else {
        Some((ids, resources))
    }
}

// Rule — A service needs both its actual provider UUID and its exact URI in the confirmed grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == confirmed_service_rule(service, resource, ids, resources)))]
pub fn confirmed_grant_covers_service(
    service: Option<u128>,
    resource: &str,
    ids: &[u128],
    resources: &[&str],
) -> bool {
    let Some(service) = service else {
        return false;
    };
    ids.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(matches: bool => ensures matches == (*id == service)))]
        |id: &u128| *id == service,
    ) && consent_list_contains(resources, resource)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ConsentRead<T> {
    Available(Option<T>),
    UnsupportedCredential,
}

// Rule — Use the listed consent for the service difference or the absent-consent path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_for_services_rule(read)))]
pub fn consent_for_services<T>(read: &ConsentRead<T>) -> Option<&T> {
    match read {
        ConsentRead::Available(consent) => consent.as_ref(),
        ConsentRead::UnsupportedCredential => None,
    }
}

// Rule — Keep the exact live consent scope; only the unsupported credential gets the proxy fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == incremental_consent_scope_rule(observed)))]
pub fn incremental_consent_scope<'a>(observed: &ConsentRead<(&'a str, bool)>) -> Option<&'a str> {
    match observed {
        ConsentRead::Available(Some((scopes, true))) => Some(*scopes),
        ConsentRead::UnsupportedCredential => Some("proxy"),
        ConsentRead::Available(_) => None,
    }
}

// Rule — A provider consent needs an actual parsed UUID for every listed service and a nonblank scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_fields_rule(ids, scope)))]
pub fn consent_fields_are_valid(ids: &[Option<u128>], scope: &str) -> bool {
    !ids.iter().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(invalid: bool => ensures invalid == (*id is None)))]
        |id: &Option<u128>| id.is_none(),
    ) && scope.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(nonblank: bool => ensures nonblank == !c.is_whitespace()))]
        |c: char| !c.is_whitespace(),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderUrl<'a> {
    pub origin: &'a str,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

// Rule — Provider endpoints must be on the expected tuple origin with no extra URL components.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_url_rule(url, expected)))]
pub fn provider_url_is_pinned(url: &ProviderUrl<'_>, expected: &str) -> bool {
    // An opaque WHATWG URL origin serializes as "null" and cannot match another origin.
    url.origin != "null"
        && url.origin == expected
        && url.username.is_empty()
        && url.password.is_none()
        && url.query.is_none()
        && url.fragment.is_none()
}

// Rule — The complete normalized issuer must equal the configured issuer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_issuer_rule(reported, expected)))]
pub fn provider_issuer_matches(reported: Option<&str>, expected: &str) -> bool {
    match reported {
        Some(reported) => reported == expected,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SERVICE_CALLBACK_PATH: &str = "/auth/service-authorization/callback";

// Rule — Only a bare HTTPS callback at an allowed tuple origin can receive a browser grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == consent_redirect_rule(scheme, path, url, origins)))]
pub fn consent_redirect_is_allowed(
    scheme: &str,
    path: &str,
    url: &ProviderUrl<'_>,
    origins: &[&str],
) -> bool {
    scheme == "https"
        && path == SERVICE_CALLBACK_PATH
        && provider_url_is_pinned(url, url.origin)
        && consent_list_contains(origins, url.origin)
}

// Rule — Admission requires an active access token for the exact subject, issuer and optional client.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == introspection_identity_rule(active, reported_subject, subject, reported_client, client, kind, issuer, expected_issuer)))]
pub fn introspection_identity_matches(
    active: bool,
    reported_subject: Option<&str>,
    subject: &str,
    reported_client: Option<&str>,
    client: &str,
    kind: Option<&str>,
    issuer: Option<&str>,
    expected_issuer: &str,
) -> bool {
    active
        && provider_issuer_matches(reported_subject, subject)
        && match reported_client {
            Some(issued) => issued == client,
            None => true,
        }
        && provider_issuer_matches(kind, "access")
        && provider_issuer_matches(issuer, expected_issuer)
}

// Rule — Introspection proves current custody only with an explicit expiry and a clock before it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == introspection_expiry_rule(expiry, now)))]
pub fn introspection_is_current(expiry: Option<u64>, now: Option<u64>) -> bool {
    matches!((expiry, now), (Some(expiry), Some(now)) if expiry > now)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderServiceKey<'a> {
    pub id: &'a str,
    pub slug: &'a str,
}

// Rule — Resolve a requested key only when exactly one provider row has its ID or slug.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_service_selection_rule(rows, requested, result)))]
pub fn select_provider_service(rows: &[ProviderServiceKey<'_>], requested: &str) -> Option<usize> {
    let mut selected = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), service_selection_prefix(rows@, requested, index as int, selected),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        if rows[index].id == requested || rows[index].slug == requested {
            if let Some(first) = selected {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(service_key_matches(rows@[first as int], requested));
                    assert(service_key_matches(rows@[index as int], requested));
                    assert(exists |i: int, j: int| 0 <= i < j < rows@.len()
                        && service_key_matches(#[trigger] rows@[i], requested)
                        && service_key_matches(#[trigger] rows@[j], requested)
                        && i == first && j == index);
                }
                let _ = first;
                return None;
            }
            selected = Some(index);
        }
        index += 1;
    }
    selected
}

// Rule — A resolved service needs active credentials, a parsed provider UUID, the exact proxy URL and a safe path segment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == provider_service_route_rule(active, organization_allowed, provider_id, url, origin, slug, resource)))]
pub fn provider_service_is_routable(
    active: bool,
    organization_allowed: Option<bool>,
    provider_id: Option<u128>,
    url: &ProviderUrl<'_>,
    origin: &str,
    slug: &str,
    resource: &str,
) -> bool {
    active && organization_allowed != Some(false) && provider_id.is_some() && provider_url_is_pinned(url, origin)
        && !slug.is_empty()
        && slug.as_bytes().iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(safe: bool => ensures safe == provider_slug_byte(*byte)))]
            |byte: &u8| matches!(*byte, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_'),
        )
        && exact_proxy_resource(resource.as_bytes(), origin.as_bytes(), slug.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == proxy_resource_rule(resource@, origin@, slug@)))]
pub fn exact_proxy_resource(resource: &[u8], origin: &[u8], slug: &[u8]) -> bool {
    let middle = b"/api/v1/proxy/s/";
    if origin.len() > resource.len() || middle.len() > resource.len() - origin.len() {
        return false;
    }
    let slug_at = origin.len() + middle.len();
    if slug.len() != resource.len() - slug_at {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= resource.len(),
            middle@ == b"/api/v1/proxy/s/"@,
            slug_at == origin.len() + middle.len(),
            resource.len() == slug_at + slug.len(),
            forall |i: int| 0 <= i < index ==>
                #[trigger] resource@[i] == proxy_resource_byte(origin@, slug@, i),
        decreases resource.len() - index,
    ))]
    while index < resource.len() {
        let expected = if index < origin.len() {
            origin[index]
        } else if index < slug_at {
            middle[index - origin.len()]
        } else {
            slug[index - slug_at]
        };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(expected == proxy_resource_byte(origin@, slug@, index as int));
        }
        if resource[index] != expected {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(resource@[index as int] != proxy_resource_byte(origin@, slug@, index as int));
            }
            return false;
        }
        index += 1;
    }
    true
}
