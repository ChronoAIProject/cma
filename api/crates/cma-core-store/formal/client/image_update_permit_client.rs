use cma_core_store::sandbox_transactions::image_update_permit::{
    ImageUpdateEffect, PermitDeadline, PermitRoute,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn route_keeps_effect_identity(effect: ImageUpdateEffect) {
    let route = effect.route();
    assert((route.action is Resume) <==> (effect is StartTarget || effect is StartAnchor));
    assert((route.phase is Executing) <==> (effect is SuspendOriginal || effect is StartTarget));
    assert((route.deadline is Operation) <==> (effect is SuspendOriginal || effect is StartTarget));
    assert((route.deadline is Rollback) <==> (effect is StartAnchor));
    let original = ImageUpdateEffect::SuspendOriginal.route();
    let rollback_source = ImageUpdateEffect::SuspendRollbackSource.route();
    let start_target = ImageUpdateEffect::StartTarget.route();
    let suspend_target = ImageUpdateEffect::SuspendTarget.route();
    let start_anchor = ImageUpdateEffect::StartAnchor.route();
    let suspend_anchor = ImageUpdateEffect::SuspendAnchor.route();
    assert(original.key@ == "update.suspend_original"@ && original.field@ == "op_image_update_suspend_original"@); // checks image_update_route_result with image_update_permit_client::route_keeps_effect_identity in image_update_permit::routes_keep_exact_provider_keys_and_bson_fields
    assert(rollback_source.key@ == "update.rollback_suspend_source"@ && rollback_source.field@ == "op_image_update_suspend_rollback_source"@);
    assert(start_target.key@ == "update.start_target"@ && start_target.field@ == "op_image_update_start_target"@);
    assert(suspend_target.key@ == "update.suspend_target"@ && suspend_target.field@ == "op_image_update_suspend_target"@);
    assert(start_anchor.key@ == "update.start_anchor"@ && start_anchor.field@ == "op_image_update_start_anchor"@);
    assert(suspend_anchor.key@ == "update.suspend_anchor"@ && suspend_anchor.field@ == "op_image_update_suspend_anchor"@);
}

fn rollback_reads_only_launches(phase: OpExecPhase, route: PermitRoute) {
    let allowed = route.rollback_read_allowed(phase);
    let launch = ImageUpdateEffect::StartTarget.route();
    let suspend = ImageUpdateEffect::SuspendTarget.route();
    let rollback_allowed = launch.rollback_read_allowed(OpExecPhase::FencingRollback);
    let forward_allowed = launch.rollback_read_allowed(OpExecPhase::Executing);
    let suspend_allowed = suspend.rollback_read_allowed(OpExecPhase::FencingRollback);
    assert((allowed <==> (phase is FencingRollback && route.action is Resume)) && rollback_allowed && !forward_allowed && !suspend_allowed); // checks image_update_rollback_read_result with image_update_permit_client::rollback_reads_only_launches in image_update_permit::rows_require_image_operation_and_rollback_reads_require_launch
}

fn writes_obey_the_selected_phase(route: PermitRoute, kind: MajorOpKind, phase: OpExecPhase, rollback: bool) {
    let allowed = route.row_access_allowed(kind, phase, rollback);
    let target = ImageUpdateEffect::StartTarget.route();
    let forward = target.row_access_allowed(MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, false);
    let invalid = target.row_access_allowed(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, false);
    let other_kind = target.row_access_allowed(MajorOpKind::RetireSandbox, OpExecPhase::FencingRollback, true);
    let readback = target.row_access_allowed(MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, true);
    assert((allowed <==> (kind is UpdateSandboxImage && (rollback || phase == route.phase))) && forward && !invalid && !other_kind && readback); // checks image_update_row_access_result with image_update_permit_client::writes_obey_the_selected_phase in image_update_permit::rows_require_image_operation_and_rollback_reads_require_launch
}

fn deadline_is_selected_from_the_original_cutoffs(route: PermitRoute, lease: i64, leg: Option<i64>, rollback: bool) {
    let deadline = route.enforced_deadline(lease, leg, rollback);
    let original = ImageUpdateEffect::SuspendOriginal.route();
    let anchor = ImageUpdateEffect::StartAnchor.route();
    let suspend_anchor = ImageUpdateEffect::SuspendAnchor.route();
    let forward_deadline = original.enforced_deadline(17, Some(42), false);
    let anchor_deadline = anchor.enforced_deadline(17, Some(42), false);
    let missing_leg = anchor.enforced_deadline(17, None, false);
    let no_deadline = suspend_anchor.enforced_deadline(17, Some(42), false);
    let rollback_deadline = anchor.enforced_deadline(17, Some(42), true);
    assert(((rollback || route.deadline is None) ==> deadline is None) && ((!rollback && route.deadline is Operation) ==> deadline == Some(lease)) && ((!rollback && route.deadline is Rollback) ==> deadline == leg) && forward_deadline == Some(17) && anchor_deadline == Some(42) && missing_leg is None && no_deadline is None && rollback_deadline is None); // checks image_update_deadline_result with image_update_permit_client::deadline_is_selected_from_the_original_cutoffs in image_update_permit::deadline_preserves_optional_rollback_cutoff_and_expired_launch_reads
}

}
