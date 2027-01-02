//! Select the capture required to pin a native Workspace initialization.

use super::displacement::{native_workspace_pin, NativeWorkspacePin, WorkspaceCapturedPod};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_pin_spec.rs");

// Rule — Read and preserve a native capture only for an initialization sent to a parent with native Home authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_capture_required_result(sends_initialization, retained_member, result)))]
pub fn native_capture_required(sends_initialization: bool, retained_member: Option<&str>) -> bool {
    sends_initialization && retained_member.is_some()
}

/// The newly observed Pod and whether it matches the effect target being pinned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativePinObservation<'a> {
    pub pod: WorkspaceCapturedPod<'a>,
    pub matches_target: bool,
}

// Rule — A captured Pod can be reused without a new observation. A present fresh observation must match the complete saved Pod and also qualify for the exact target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures select_native_workspace_pin_result(target, stored, fresh, result)))]
pub fn select_native_workspace_pin(
    target: Option<bool>,
    stored: Option<WorkspaceCapturedPod<'_>>,
    fresh: Option<NativePinObservation<'_>>,
) -> NativeWorkspacePin {
    let compatible = match (stored, fresh) {
        (None, _) => None,
        (Some(_), None) => Some(true),
        (Some(stored), Some(NativePinObservation { pod, .. })) => Some(
            stored.operation == pod.operation
                && stored.runtime.sandbox_id == pod.runtime.sandbox_id
                && stored.runtime.runtime_id == pod.runtime.runtime_id
                && stored.runtime.generation == pod.runtime.generation
                && stored.runtime.boot_id == pod.runtime.boot_id
                && stored.runtime.home_identity == pod.runtime.home_identity
                && stored.member_uid == pod.member_uid
                && stored.pod_uid == pod.pod_uid
                && stored.request_digest == pod.request_digest,
        ),
    };
    let qualifies = match fresh {
        Some(fresh) => Some(fresh.matches_target),
        None => None,
    };
    native_workspace_pin(target, compatible, qualifies)
}
