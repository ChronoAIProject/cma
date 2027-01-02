use super::PlatformServiceRoute;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("route_spec.rs");

// Rule — Accept one through 128 ASCII alphanumeric, hyphen or underscore bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == proxy_selector_rule(id.spec_bytes())))]
pub fn valid_proxy_selector(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == proxy_selector_byte(*byte)))]
            |byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'_'),
        )
}

// Rule — Require bounded alternatives that do not reuse the primary GitHub service, slug or catalog.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == alternative_service_routes_rule(service, catalog, alternatives@)))]
pub fn other_services_valid(
    service: &str,
    catalog: &str,
    alternatives: &[PlatformServiceRoute],
) -> bool {
    if alternatives.len() > 32 {
        return false;
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==>
            alternative_route_rule(service, catalog, #[trigger] &alternatives@[i]),
    ))]
    for index in 0..alternatives.len() {
        let route = &alternatives[index];
        if !valid_proxy_selector(&route.service_id)
            || !valid_proxy_selector(&route.slug)
            || route.service_id.as_str() == service
            || route.slug.as_str() == "api-github"
        {
            return false;
        }
        if let Some(id) = route.catalog_id.as_ref() {
            if !valid_proxy_selector(id) || id.as_str() == catalog {
                return false;
            }
        }
    }
    true
}

// Rule — Require both primary selectors, the observed repository check for this service when attached and at most 32 valid alternatives.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires scope is Some ==> check.requires((scope->0, service)),
    ensures credential_route_rule(service, catalog, scope, alternatives@, check, result),
))]
pub fn credential_route_valid<'a, T>(
    service: &'a str,
    catalog: &str,
    scope: Option<&'a T>,
    alternatives: &[PlatformServiceRoute],
    check: impl FnOnce(&'a T, &'a str) -> bool,
) -> bool {
    if !valid_proxy_selector(service) || !valid_proxy_selector(catalog) {
        return false;
    }
    if let Some(repository) = scope {
        if !check(repository, service) {
            return false;
        }
    }
    other_services_valid(service, catalog, alternatives)
}
