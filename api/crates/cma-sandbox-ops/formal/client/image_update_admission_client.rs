use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_ops::worker::lifecycle::image_update_admission::*;
use vstd::prelude::*;

verus! {

pub fn check_image_update_leg_admitted_rule(kind: MajorOpKind, phase: OpExecPhase, leg: ImageUpdateLeg) {
    let admitted = image_update_leg_admitted(kind, phase, leg);
    assert(admitted ==> kind is UpdateSandboxImage); // checks image_update_leg_admitted_rule with image_update_admission_client::check_image_update_leg_admitted_rule in image_update_admission::image_update_requires_the_right_leg_and_operation
    assert(admitted ==> ((leg is Target && phase is Executing) || (leg is Rollback && phase is FencingRollback)));
    let target = image_update_leg_admitted(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, ImageUpdateLeg::Target);
    let rollback = image_update_leg_admitted(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, ImageUpdateLeg::Rollback);
    let wrong = image_update_leg_admitted(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, ImageUpdateLeg::Target);
    assert(target && rollback && !wrong);
}

pub fn check_image_update_refusal_rule(fault: ImageUpdateFault) {
    let refusal = image_update_refusal(fault);
    assert(fault is Unavailable ==> refusal == ImageUpdateRefusal::RetryAfterSeconds(1)); // checks image_update_refusal_rule with image_update_admission_client::check_image_update_refusal_rule in image_update_admission::image_update_refusal_preserves_custody_and_retry_delay
    assert((refusal is CustodyLost) <==> (fault is LostCustody));
    let retry = image_update_refusal(ImageUpdateFault::Unavailable);
    let lost = image_update_refusal(ImageUpdateFault::LostCustody);
    let fatal = image_update_refusal(ImageUpdateFault::Other);
    assert(retry == ImageUpdateRefusal::RetryAfterSeconds(1));
    assert(lost == ImageUpdateRefusal::CustodyLost);
    assert(fatal == ImageUpdateRefusal::Fatal);
}

pub fn check_image_update_confirmation_rule(observed: ImageUpdateConfirmation<u64>) {
    let accepted = image_update_confirmed(observed);
    assert(match observed { ImageUpdateConfirmation::Replayed(value) => accepted == Some(value), _ => true }); // checks image_update_confirmation_rule with image_update_admission_client::check_image_update_confirmation_rule in image_update_admission::confirmation_preserves_exact_values_and_absence
    assert(match observed {
        ImageUpdateConfirmation::Applied(value) => accepted == Some(value),
        _ => true,
    });
    assert((observed is StaleFence || observed is Superseded) <==> accepted.is_none());
    let empty = image_update_confirmed(ImageUpdateConfirmation::Replayed(None::<u64>));
    let stale = image_update_confirmed(ImageUpdateConfirmation::<u64>::StaleFence);
    assert(empty == Some(None));
    assert(stale.is_none());
}

pub fn check_image_rollback_finality_rule(
    allocation: bool, admitted: ImageRollbackIdentity<'_>, finality: ImageRollbackIdentity<'_>,
) {
    let current = image_rollback_finality_current(allocation, admitted, finality);
    assert(current ==> finality.origin_fence == admitted.origin_fence); // checks image_rollback_finality_rule with image_update_admission_client::check_image_rollback_finality_rule in image_update_admission::rollback_finality_requires_the_admitted_allocation_identity
    assert(current ==> allocation && finality.operation_id@ == admitted.operation_id@);
    assert(current ==> finality.target_generation == admitted.target_generation);
    let exact = image_rollback_finality_current(true, admitted, admitted);
    let wrong_target = image_rollback_finality_current(false, admitted, admitted);
    assert(exact && !wrong_target);
}

} // verus!
