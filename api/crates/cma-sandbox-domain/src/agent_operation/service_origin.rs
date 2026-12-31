#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_origin_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ServiceOriginParts<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
}

/// A service origin is an HTTPS root URL with its original spelling bounded.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_service_origin_rule(
    original, parts, valid
)))]
pub fn valid_operation_service_origin(original: &str, parts: ServiceOriginParts<'_>) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("https");
        reveal_strlit("/");
    }
    if parts.scheme != "https"
        || parts.host.is_none()
        || !parts.username.is_empty()
        || parts.password.is_some()
        || parts.path != "/"
        || parts.query.is_some()
        || parts.fragment.is_some()
        || original.as_bytes().len() > 2048
    {
        return false;
    }
    let mut chars = original.chars();
    match chars.next() {
        None => true,
        Some(first) => {
            !first.is_whitespace() && !chars.next_back().unwrap_or(first).is_whitespace()
        }
    }
}
