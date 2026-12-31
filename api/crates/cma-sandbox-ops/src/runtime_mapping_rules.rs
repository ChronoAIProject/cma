//! Decisions for materializing the runtime specification from durable authorities.

use cma_runtime_wire::agent::{PermissionLevel as RuntimePermission, ReasoningEffort};
use cma_sandbox_domain::profiles::{
    ModelAccess as ProfileModelAccess, PermissionLevel as ProfilePermission, ThinkingEffort,
};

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

// Rule — A custom image wins outright. An existing pool or retained claim permits the binding override, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_materialized_image_rule(custom, pool, claim, binding, result)))]
pub fn materialized_image<'a>(
    custom: Option<&'a str>,
    pool: Option<&'a str>,
    claim: Option<&'a str>,
    binding: Option<&'a str>,
) -> Option<&'a str> {
    match image_source(custom, pool) {
        ImageSource::Custom(image) => Some(image),
        ImageSource::NativePool(image) => Some(crate::rules::retained_pool_image(image, binding)),
        ImageSource::RetainedClaim => match claim {
            Some(image) => Some(crate::rules::retained_pool_image(image, binding)),
            None => None,
        },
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

// Rule — Translate the actual profile effort and permission to their exact wire counterparts and grant own credentials only for the owner's model access.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_profile_options_rule(effort, permission, access, result)))]
pub fn profile_options(
    effort: ThinkingEffort,
    permission: ProfilePermission,
    access: ProfileModelAccess,
) -> (ReasoningEffort, RuntimePermission, bool) {
    let effort = match effort {
        ThinkingEffort::Minimal => ReasoningEffort::Minimal,
        ThinkingEffort::Low => ReasoningEffort::Low,
        ThinkingEffort::Medium => ReasoningEffort::Medium,
        ThinkingEffort::High => ReasoningEffort::High,
        ThinkingEffort::XHigh => ReasoningEffort::XHigh,
    };
    let permission = match permission {
        ProfilePermission::Guarded => RuntimePermission::Guarded,
        ProfilePermission::Autonomous => RuntimePermission::Autonomous,
    };
    (
        effort,
        permission,
        matches!(access, ProfileModelAccess::OwnCredentials),
    )
}
