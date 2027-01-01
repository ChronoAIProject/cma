use cma_sandbox_contract::sandbox_metrics::MAX_RESPONSE_BYTES;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transport_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MonitoringBase<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

// Rule — Permit only the originally configured HTTP(S) tenant 0 base.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures monitoring_base_rule(base, result)))]
pub fn monitoring_base_allowed(base: MonitoringBase<'_>) -> bool {
    (base.scheme == "http" || base.scheme == "https")
        && base.host.is_some()
        && base.username.is_empty()
        && base.password.is_none()
        && base.path == "/select/0/prometheus/"
        && base.query.is_none()
        && base.fragment.is_none()
}

// HTTP success means status codes 200–299 under RFC 9110 §15.3, https://www.rfc-editor.org/rfc/rfc9110.html#section-15.3.
// Rule — Admit successful responses with an absent or bounded declared length.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures monitoring_response_rule(status, declared, result)))]
pub fn monitoring_response_allowed(status: u16, declared: Option<u64>) -> bool {
    200 <= status && status < 300
        && match declared {
            Some(length) => length <= MAX_RESPONSE_BYTES as u64,
            None => true,
        }
}

// Rule — Admit the observed chunk only when the full retained body stays within the limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures monitoring_chunk_rule(retained, incoming, result)))]
pub fn monitoring_chunk_fits(retained: usize, incoming: usize) -> bool {
    match retained.checked_add(incoming) {
        Some(total) => total <= MAX_RESPONSE_BYTES,
        None => false,
    }
}
