//! Preserve admitted setup event evidence and transport fields.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("setup_attestation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SetupContextRequest<T> {
    Fetch,
    Submit(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_context_request_rule(activity, &result)))]
pub fn setup_context_request<T>(activity: Option<T>) -> SetupContextRequest<T> {
    match activity {
        Some(activity) => SetupContextRequest::Submit(activity),
        None => SetupContextRequest::Fetch,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SetupReplyTargetRequest<'a> {
    pub gateway: &'a str,
    pub prefix: &'static str,
    pub reference: &'a str,
    pub suffix: &'static str,
    pub credential: &'a str,
    pub body: &'static str,
}

/// Prepare the reply-target request for the already admitted event.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_reply_target_request_rule(gateway, reference, credential, result)))]
pub fn setup_reply_target_request<'a>(
    gateway: &'a str,
    reference: &'a str,
    credential: &'a str,
) -> SetupReplyTargetRequest<'a> {
    SetupReplyTargetRequest {
        gateway,
        prefix: "/v1/events/",
        reference,
        suffix: "/reply-target",
        credential,
        body: "{}",
    }
}

/// A verified event publishes the original platform and timestamp only when both exist.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures setup_verified_event_fields_rule(platform, occurred_at, result)))]
pub fn setup_verified_event_fields<'a>(
    platform: Option<&'a str>,
    occurred_at: Option<&'a str>,
) -> Option<(&'a str, &'a str)> {
    match (platform, occurred_at) {
        (Some(platform), Some(occurred_at)) => Some((platform, occurred_at)),
        _ => None,
    }
}
