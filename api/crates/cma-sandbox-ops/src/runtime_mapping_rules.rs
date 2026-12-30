//! Decisions for materializing the runtime specification from durable authorities.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_mapping_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageSource<'a> {
    Custom(&'a str),
    NativePool(&'a str),
    RetainedClaim,
}

/// The admitted custom image wins, otherwise the native reservation wins over
/// the detached retained claim. Inspect the retained claim only as a fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_image_source_rule(custom, pool, result)))]
pub fn image_source<'a>(custom: Option<&'a str>, pool: Option<&'a str>) -> ImageSource<'a> {
    match (custom, pool) {
        (Some(image), _) => ImageSource::Custom(image),
        (None, Some(image)) => ImageSource::NativePool(image),
        (None, None) => ImageSource::RetainedClaim,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource<'a> {
    Managed,
    ManagedConnection,
    Provided,
    Binding(Option<&'a str>),
}

/// Only a binding supplies an endpoint, and its absent endpoint stays absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_tool_endpoint_rule(source, result)))]
pub fn tool_endpoint(source: CredentialSource<'_>) -> Option<&str> {
    match source {
        CredentialSource::Binding(endpoint) => endpoint,
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelAccess {
    ChronoaiManaged,
    OwnCredentials,
}

/// Only the owner's model access grants runtime use of the owner's credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_own_credentials_rule(access, result)))]
pub fn own_credentials(access: ModelAccess) -> bool {
    matches!(access, ModelAccess::OwnCredentials)
}
