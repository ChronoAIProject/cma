#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("http_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyTotalTimeout<T> {
    DefaultSeconds(u64),
    Explicit(T),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyHttpPolicy<T> {
    NoRedirects {
        connect_timeout_seconds: u64,
        total_timeout: KeyTotalTimeout<T>,
    },
}

/// Rule — Disable redirects, connect within one second, and preserve an explicit request timeout or use three seconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_http_policy_rule(total_timeout, result)))]
pub fn key_http_policy<T>(total_timeout: Option<T>) -> KeyHttpPolicy<T> {
    KeyHttpPolicy::NoRedirects {
        connect_timeout_seconds: 1,
        total_timeout: match total_timeout {
            Some(timeout) => KeyTotalTimeout::Explicit(timeout),
            None => KeyTotalTimeout::DefaultSeconds(3),
        },
    }
}
