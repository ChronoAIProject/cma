//! The response selected from the existing browser diagnostic rate check.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_diagnostics_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BrowserAdmission {
    Accept,
    Limited(&'static str),
}

/// Use the rate limiter's original outcome for this request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures browser_admission_rule(check, result)))]
pub fn browser_admission<T, E>(check: Result<T, E>) -> BrowserAdmission {
    match check {
        Ok(_) => BrowserAdmission::Accept,
        Err(_) => BrowserAdmission::Limited("1"),
    }
}
