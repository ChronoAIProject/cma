//! Scope evidence for a retained lifecycle operation.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Distinguish a genuinely absent ingress scope from a present but unreadable one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IngressScope<'a> {
    Legacy(Option<&'a str>),
    Scoped(Option<&'a str>),
}

// Rule — The winner belongs to the requested owner and scope; only a missing scope lets its old key identify it.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures ingress_scope_rule(stored_owner, stored_scope, owner, scope, key, matches)))]
pub fn ingress_scope_matches(
    stored_owner: Option<&str>,
    stored_scope: IngressScope<'_>,
    owner: &str,
    scope: &str,
    key: &str,
) -> bool {
    let Some(stored_owner) = stored_owner else {
        return false;
    };
    if stored_owner != owner {
        return false;
    }
    match stored_scope {
        IngressScope::Legacy(Some(stored_key)) => stored_key == key,
        IngressScope::Scoped(Some(stored_scope)) => stored_scope == scope,
        _ => false,
    }
}
