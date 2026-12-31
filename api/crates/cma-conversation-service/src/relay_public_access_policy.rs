//! Public relay admission and refusal policy.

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
