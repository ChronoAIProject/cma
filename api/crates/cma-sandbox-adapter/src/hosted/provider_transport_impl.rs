//! Decisions shared by the concrete Hosted transport's Layer 3 trait methods.

use super::native_http_lane::NativeHttpLane;
use super::native_status_policy::native_status_identity_bound;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_transport_impl_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures hosted_status_lane_rule(status_request, lane)))]
pub fn hosted_status_lane(status_request: bool) -> NativeHttpLane {
    if status_request {
        NativeHttpLane::Status
    } else {
        NativeHttpLane::Control
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_attachment_authority_rule(fence, absolute, allowed)))]
pub fn retained_attachment_authorized(fence: u64, absolute: bool) -> bool {
    fence != 0 && absolute
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures capacity_recovery_prompt_rule(has_turn, has_prompt, allowed)))]
pub fn capacity_recovery_prompt_confirmed(has_turn: bool, has_prompt: bool) -> bool {
    !has_turn || has_prompt
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures hosted_attached_conversation_rule(observed, expected, matches)))]
pub fn hosted_attached_conversation(observed: Option<&str>, expected: &str) -> bool {
    observed == Some(expected)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures hosted_bound_file_rule(bound_runtime, runtime, same_pod, bound_sandbox, sandbox, bound_digest, digest, matches)))]
pub fn hosted_bound_file_matches(
    bound_runtime: Option<&str>,
    runtime: &str,
    same_pod: bool,
    bound_sandbox: Option<&str>,
    sandbox: &str,
    bound_digest: Option<&str>,
    digest: &str,
) -> bool {
    bound_runtime == Some(runtime)
        && same_pod
        && native_status_identity_bound(bound_sandbox, bound_digest, sandbox, digest)
}
