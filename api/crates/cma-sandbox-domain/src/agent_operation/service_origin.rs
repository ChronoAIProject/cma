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

/// Select the actual optional parser input, refusing an invalid revision first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures refresh_origin_parse_input_rule(revision, original, result)))]
pub fn refresh_origin_parse_input(
    revision: u64,
    original: Option<&str>,
) -> Result<Option<&str>, crate::SandboxModelError> {
    if revision == 0 {
        return Err(crate::SandboxModelError::InvalidValue {
            field: "agent.operation.intent",
        });
    }
    Ok(original)
}

/// The original supplied text and what the URL parser observed for that text.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedServiceOrigin<'a> {
    pub original: &'a str,
    pub parts: Option<ServiceOriginParts<'a>>,
}

/// Distinguish missing input from malformed input and check each parsed origin.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures observed_service_origin_rule(observed, allowed)))]
pub fn valid_observed_service_origin(observed: Option<ObservedServiceOrigin<'_>>) -> bool {
    match observed {
        None => true,
        Some(ObservedServiceOrigin {
            original,
            parts: Some(parts),
        }) => valid_operation_service_origin(original, parts),
        Some(ObservedServiceOrigin { parts: None, .. }) => false,
    }
}
