#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_rotation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialReceiptDisposition {
    AuthorityMismatch,
    NotInstalled,
    Installed,
}

// Rule — Inspect every supplied route using that same route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_inspection_rule(route, result)))]
pub fn credential_route_to_inspect<T>(route: &Option<T>) -> Option<&T> {
    match route {
        Some(route) => Some(route),
        None => None,
    }
}

// Rule — Require the exact named route and any repository scope actually requested.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures credential_route_rule(scoped, exact_route, repository_scope, allowed)))]
pub fn credential_route_allowed(scoped: bool, exact_route: bool, repository_scope: bool) -> bool {
    exact_route && (!scoped || repository_scope)
}

// Rule — Match both original receipt coordinates before referring to its installed state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_receipt_rule(expected, observed, installed, result)))]
pub fn credential_receipt_disposition(
    expected: (u64, &str),
    observed: (u64, &str),
    installed: bool,
) -> CredentialReceiptDisposition {
    if expected.0 != observed.0 || expected.1 != observed.1 {
        CredentialReceiptDisposition::AuthorityMismatch
    } else if !installed {
        CredentialReceiptDisposition::NotInstalled
    } else {
        CredentialReceiptDisposition::Installed
    }
}
