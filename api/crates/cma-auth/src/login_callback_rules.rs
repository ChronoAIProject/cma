//! Decisions over the provider's parsed callback parameters.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("login_callback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackCode<'a> {
    Cancelled,
    Missing,
    Exchange(&'a str),
}

// Rule — A provider error takes precedence over the code. Otherwise carry the original nonblank code.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures login_callback_code_rule(error, code, result),
))]
pub fn select_callback_code<'a>(error: Option<&str>, code: Option<&'a str>) -> CallbackCode<'a> {
    if error.is_some() {
        return CallbackCode::Cancelled;
    }
    match code {
        Some(original) if cma_types::text::nonblank(original) => CallbackCode::Exchange(original),
        _ => CallbackCode::Missing,
    }
}
