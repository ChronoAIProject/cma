//! Select the released image lane of a Sandbox and the update that its operation admitted.

use crate::lease::MajorOpKind;
use crate::sandbox_operation::operation_owns_work;
use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use crate::sandbox_operation::sandbox_operation_owns_work;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_image_spec.rs");

/// Who selected the image that the Sandbox was created with.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOrigin {
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageLane {
    Agent,
    Machine,
}

/// A managed image keeps its own lane. A record without an origin is managed only without a profile image.
#[cfg_attr(verus_keep_ghost, verus_spec(lane => ensures managed_image_lane_rule(origin, profile_image, lane)))]
pub fn managed_image_lane(origin: Option<ImageOrigin>, profile_image: bool) -> Option<ImageLane> {
    match origin {
        Some(ImageOrigin::ManagedMachine) => Some(ImageLane::Machine),
        Some(ImageOrigin::ManagedDesktop) => Some(ImageLane::Agent),
        Some(ImageOrigin::UserSelected) => None,
        None => {
            if profile_image {
                None
            } else {
                Some(ImageLane::Agent)
            }
        }
    }
}

/// The stored update request of a Sandbox.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct UpdateRequest<'a> {
    pub target: &'a str,
    pub started_at: Option<&'a str>,
    pub completed_at: Option<&'a str>,
    pub failed_at: Option<&'a str>,
}

/// Only a started and open request changes the image, and only while its rotation is in flight.
#[cfg_attr(verus_keep_ghost, verus_spec(target => ensures admitted_update_target_rule(status, kind, request, target)))]
pub fn admitted_update_target(
    status: SandboxStatus,
    kind: Option<MajorOpKind>,
    request: Option<UpdateRequest<'_>>,
) -> Option<&str> {
    let kind = kind?;
    let request = request?;
    let rotating = matches!(status, SandboxStatus::Rotating) && operation_owns_work(status, kind);
    let open = request.completed_at.is_none() && request.failed_at.is_none();
    if rotating && open && request.started_at.is_some() {
        Some(request.target)
    } else {
        None
    }
}
