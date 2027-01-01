use crate::sandbox_operation::sandbox_operation_owns_work;

verus! {

pub open spec fn managed_image_lane_rule(
    origin: Option<ImageOrigin>, profile_image: bool, lane: Option<ImageLane>,
) -> bool {
    &&& (lane == Some(ImageLane::Machine)) == (origin == Some(ImageOrigin::ManagedMachine))
    &&& (lane == Some(ImageLane::Agent)) == (origin == Some(ImageOrigin::ManagedDesktop)
        || (origin is None && !profile_image))
    &&& (lane is None) == (origin == Some(ImageOrigin::UserSelected) || (origin is None && profile_image))
}

pub open spec fn admitted_update_target_rule(
    status: SandboxStatus, kind: Option<MajorOpKind>, request: Option<UpdateRequest<'_>>,
    target: Option<&str>,
) -> bool {
    let admitted = status is Rotating && kind is Some && sandbox_operation_owns_work(status, kind->0, true)
        && request is Some && request->0.started_at is Some
        && request->0.completed_at is None && request->0.failed_at is None;
    &&& (target is Some) == admitted
    &&& (target is Some ==> target->0@ == request->0.target@)
}

} // verus!
