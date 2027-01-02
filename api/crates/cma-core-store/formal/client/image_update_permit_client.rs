use cma_core_store::sandbox_transactions::image_update_permit::{
    anchor_rollback_deadline_ms, next_rollback_generation, predecessor_matches, quiescence_write,
    replay_stored_permit,
    closed_launch_matches, rollback_reservation_valid, transition_predecessor, ClosedLaunch,
    image_target_read_matches, same_rollback_leg, same_target_finality, target_finality_matches,
    ImageTargetCustody, ImageTargetIdentity, RollbackLeg, TargetFinality,
    ImageUpdateEffect,
    PermitDeadline, PermitRoute, PredecessorIdentity, RefreshFields, TransitionIdentity,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use cma_sandbox_contract::runtime::RuntimeTransitionAction;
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


fn refresh_blocks_at_the_exact_later_keys() {
    let target = ImageUpdateEffect::SuspendTarget.refresh_fields(true, None);
    let original = ImageUpdateEffect::SuspendOriginal.refresh_fields(false, Some((false, true)));
    let prior = ImageUpdateEffect::SuspendRollbackSource.refresh_fields(false, Some((false, true)));
    let booted = ImageUpdateEffect::SuspendRollbackSource.refresh_fields(false, Some((true, true)));
    let still_bound = ImageUpdateEffect::SuspendOriginal.refresh_fields(true, Some((false, true)));
    let active = ImageUpdateEffect::SuspendOriginal.refresh_fields(false, Some((false, false)));
    let missing = ImageUpdateEffect::SuspendOriginal.refresh_fields(false, None);
    let launch = ImageUpdateEffect::StartTarget.refresh_fields(false, Some((false, true)));
    assert((target matches Some(fields) && fields.first@ == "op_image_update_rollback"@ && fields.second@ == "op_image_update_start_anchor"@) && (original matches Some(fields) && fields.first@ == "op_image_update_start_target"@ && fields.second@ == "op_image_update_start_anchor"@) && prior is Some && booted is None && still_bound is None && active is None && missing is None && launch is None); // checks image_update_refresh_fields_result with image_update_permit_client::refresh_blocks_at_the_exact_later_keys in image_update_permit::refresh_tracks_the_original_later_fields_and_quiescence
}

fn refresh_reuses_the_tested_fields(fields: RefreshFields) {
    let open = fields.without_later_steps(false, false);
    let first = fields.without_later_steps(true, false);
    let second = fields.without_later_steps(false, true);
    let both = fields.without_later_steps(true, true);
    assert(open == Some(fields) && first is None && second is None && both is None); // checks image_update_refresh_open_result with image_update_permit_client::refresh_reuses_the_tested_fields in image_update_permit::refresh_tracks_the_original_later_fields_and_quiescence
}

fn replay_rejects_a_different_proposal() {
    let read = replay_stored_permit(None);
    let retry = replay_stored_permit(Some(true));
    let different = replay_stored_permit(Some(false));
    assert(read && retry && !different); // checks image_update_replay_result with image_update_permit_client::replay_rejects_a_different_proposal in image_update_permit::store_replays_reads_and_exact_proposals
}


fn transition_requires_exact_custody_and_predecessor(version: &str, predecessor: Option<&u64>) {
    proof { reveal_strlit(""); reveal_strlit("9"); }
    let start = TransitionIdentity { operation: "op", action: RuntimeTransitionAction::Resume, runtime: "provider", generation: 7, uid: "uid" };
    let other = TransitionIdentity { operation: "other", action: RuntimeTransitionAction::Resume, runtime: "provider", generation: 7, uid: "uid" };
    let stop = TransitionIdentity { operation: "op", action: RuntimeTransitionAction::Suspend, runtime: "provider", generation: 7, uid: "uid" };
    let marker = 44u64;
    let allowed = transition_predecessor(start, start, version, predecessor);
    let valid = transition_predecessor(start, start, "9", Some(&marker));
    let wrong_op = transition_predecessor(start, other, "9", Some(&marker));
    let invalid_empty = transition_predecessor(start, start, "", Some(&marker));
    let no_source = transition_predecessor::<u64>(start, start, "9", None);
    let unexpected_stop_source = transition_predecessor(stop, stop, "9", Some(&marker));
    let valid_stop = transition_predecessor::<u64>(stop, stop, "9", None);
    let wrong_action = transition_predecessor(start, stop, "9", Some(&marker));
    assert((allowed is Ok) <==> (version@.len() > 0 && predecessor is Some));
    assert(valid matches Ok(Some(source)) && *source == 44);
    assert(wrong_op is Err);
    assert(invalid_empty is Err); // checks image_update_transition_result with image_update_permit_client::transition_requires_exact_custody_and_predecessor in image_update_permit::transition_matches_every_field_and_has_the_required_predecessor
    assert(no_source is Err);
    assert(unexpected_stop_source is Err);
    assert(valid_stop == Ok(None));
    assert(wrong_action is Err);
}

fn predecessor_checks_home_and_selects_image(expected: PredecessorIdentity, version: &str) {
    let retained = PredecessorIdentity { uid: "uid", version: "8", generation: 7, home: "original-home" };
    let foreign = PredecessorIdentity { uid: "uid", version: "8", generation: 7, home: "other-home" };
    let wrong_version = PredecessorIdentity { uid: "uid", version, generation: 7, home: "original-home" };
    let exact_target = predecessor_matches(retained, retained, "new", 7, "new", "old");
    let exact_original = predecessor_matches(retained, retained, "old", 8, "new", "old");
    let wrong_image = predecessor_matches(retained, retained, "old", 7, "new", "old");
    let wrong_home = predecessor_matches(retained, foreign, "new", 7, "new", "old");
    let checked_version = predecessor_matches(retained, wrong_version, "old", 8, "new", "old");
    let identity = predecessor_matches(expected, retained, "old", 8, "new", "old");
    assert(exact_target && exact_original && !wrong_image && !wrong_home && (checked_version <==> version@ == "8"@) && (identity ==> retained.home@ == expected.home@ && retained.uid@ == expected.uid@ && retained.generation == expected.generation)); // checks image_update_predecessor_result with image_update_permit_client::predecessor_checks_home_and_selects_image in image_update_permit::predecessor_retains_home_and_original_or_target_image
}


fn generation_tracks_the_provider_leg(effect: ImageUpdateEffect) {
    let source = effect.generation_source();
    let suspend_original = ImageUpdateEffect::SuspendOriginal.generation_source();
    let suspend_rollback_source = ImageUpdateEffect::SuspendRollbackSource.generation_source();
    let start_target = ImageUpdateEffect::StartTarget.generation_source();
    let stop_target = ImageUpdateEffect::SuspendTarget.generation_source();
    let start_anchor = ImageUpdateEffect::StartAnchor.generation_source();
    let stop_anchor = ImageUpdateEffect::SuspendAnchor.generation_source();
    assert((source is Original) <==> (effect is SuspendOriginal || effect is SuspendRollbackSource || effect is StartTarget));
    assert(suspend_original is Original && suspend_rollback_source is Original && start_target is Original && stop_target is Target && start_anchor is StoppedTarget && stop_anchor is Anchor); // checks image_update_generation_result with image_update_permit_client::generation_tracks_the_provider_leg in image_update_permit::generation_source_is_exact_for_all_six_provider_legs
}

fn rollback_bounds_require_the_next_generation_and_positive_deadline(target: u64, reserved: u64, cutoff: i64) {
    let result = rollback_reservation_valid(target, reserved, cutoff);
    let positive = rollback_reservation_valid(u64::MAX - 1, u64::MAX, 1);
    let expired = rollback_reservation_valid(7, 8, 0);
    let gap = rollback_reservation_valid(7, 9, 1);
    let overflow = rollback_reservation_valid(u64::MAX, 0, 1);
    assert((result <==> (reserved as int == target as int + 1 && cutoff > 0)) && positive && !expired && !gap && !overflow); // checks image_update_rollback_bounds_result with image_update_permit_client::rollback_bounds_require_the_next_generation_and_positive_deadline in image_update_permit::rollback_reservation_requires_exact_successor_and_positive_deadline
}


fn target_finality_requires_the_admitted_provider_and_closed_launch(
    admitted: ImageTargetIdentity, observed: ImageTargetIdentity,
    suspended: u64, original: u64, launch: bool,
) {
    let valid = target_finality_matches(admitted, observed, suspended, original, launch);
    assert(valid ==> admitted.operation@ == observed.operation@ && admitted.origin_fence == observed.origin_fence && admitted.runtime@ == observed.runtime@ && admitted.target_generation == observed.target_generation);
    let target = ImageTargetIdentity { operation: "operation", origin_fence: 4, runtime: "provider", target_generation: 8 };
    let new_owner = ImageTargetIdentity { operation: "operation", origin_fence: 5, runtime: "provider", target_generation: 8 };
    let original_stopped = target_finality_matches(target, target, 7, 7, false);
    let target_stopped = target_finality_matches(target, target, 8, 7, true);
    let target_without_launch = target_finality_matches(target, target, 8, 7, false);
    let unrelated = target_finality_matches(target, target, 9, 7, true);
    let different_owner = target_finality_matches(target, new_owner, 8, 7, true);
    assert(original_stopped && target_stopped && !target_without_launch && !unrelated && !different_owner); // checks image_update_target_finality_result with image_update_permit_client::target_finality_requires_the_admitted_provider_and_closed_launch in image_update_permit::target_finality_binds_the_admission_and_closed_launch
}


fn target_read_requires_original_rollback_image(
    expected: ImageTargetCustody, stored: ImageTargetCustody, rollback_image: Option<&str>,
) {
    proof { reveal_strlit("original"); reveal_strlit("other"); }
    let admitted = ImageTargetCustody { operation: "op", origin_fence: 4, generation: 8 };
    let exact = image_target_read_matches(admitted, admitted, "original", Some("original"));
    let missing = image_target_read_matches(admitted, admitted, "original", None);
    let different = image_target_read_matches(admitted, admitted, "original", Some("other"));
    let actual = image_target_read_matches(expected, stored, "original", rollback_image);
    assert(exact && !missing && !different); // checks image_update_target_read_result with image_update_permit_client::target_read_requires_original_rollback_image in image_update_permit::target_read_requires_exact_original_image_and_lease_identity
    assert(actual ==> expected.operation@ == stored.operation@ && expected.origin_fence == stored.origin_fence && expected.generation == stored.generation);
}


fn successor_never_wraps(target: u64) {
    let result = next_rollback_generation(target);
    let normal = next_rollback_generation(7);
    let last = next_rollback_generation(u64::MAX - 1);
    let overflow = next_rollback_generation(u64::MAX);
    assert(normal == Some(8) && last == Some(u64::MAX) && overflow is None); // checks image_update_successor_result with image_update_permit_client::successor_never_wraps in image_update_permit::successor_preserves_the_last_representable_generation
    assert((result is None) <==> target == u64::MAX);
}

fn anchor_window_uses_the_exact_reserve() {
    let early = anchor_rollback_deadline_ms(1_010_000, 1_120_000);
    let late = anchor_rollback_deadline_ms(1_080_000, 1_120_000);
    let tiny = anchor_rollback_deadline_ms(1, 1);
    let zero_lease = anchor_rollback_deadline_ms(7, 0);
    let negative_now = anchor_rollback_deadline_ms(-1, 30_000);
    let overflow = anchor_rollback_deadline_ms(i64::MAX, i64::MAX);
    assert(early == Some(1_070_000) && late == Some(1_105_000) && tiny == Some(1) && zero_lease is None && negative_now is None && overflow is None); // checks image_update_anchor_deadline_result with image_update_permit_client::anchor_window_uses_the_exact_reserve in image_update_permit::anchor_window_reserves_cleanup_and_refuses_overflow
}


fn closed_launch_binds_the_original_resource_version(
    stored: Option<ClosedLaunch>, requested: Option<ClosedLaunch>,
) {
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let identity = TransitionIdentity { operation: "key", action: RuntimeTransitionAction::Resume, runtime: "vm", generation: 8, uid: "uid" };
    let initial = ClosedLaunch { identity, version: "1" };
    let refreshed = ClosedLaunch { identity, version: "2" };
    let accepted = closed_launch_matches(stored, requested);
    let absent = closed_launch_matches(None, None);
    let replay = closed_launch_matches(Some(initial), Some(initial));
    let wrong_version = closed_launch_matches(Some(initial), Some(refreshed));
    let missing = closed_launch_matches(None, Some(initial));
    assert(absent && replay && !wrong_version && !missing); // checks image_update_closed_launch_result with image_update_permit_client::closed_launch_binds_the_original_resource_version in image_update_permit::closed_launch_matches_all_six_fields_and_exact_absence
    assert(accepted ==> ((stored is None && requested is None) || (stored is Some && requested is Some)));
}


fn finality_replay_refuses_the_wrong_suspended_generation(actual: TargetFinality, expected: TargetFinality) {
    let target = ImageTargetIdentity { operation: "op", origin_fence: 4, runtime: "vm", target_generation: 8 };
    let original = TargetFinality { target, suspended_generation: 7, launch: None };
    let stale = TargetFinality { target, suspended_generation: 6, launch: None };
    let exact = same_target_finality(original, original);
    let wrong_generation = same_target_finality(stale, original);
    let checked = same_target_finality(actual, expected);
    assert(exact && !wrong_generation && (checked ==> actual.suspended_generation == expected.suspended_generation)); // checks image_update_finality_equality_result with image_update_permit_client::finality_replay_refuses_the_wrong_suspended_generation in image_update_permit::rollback_replay_and_park_keep_the_complete_original_reservation
}

fn park_requires_the_original_rollback_deadline(observed: Option<RollbackLeg>, expected: RollbackLeg) {
    let target = ImageTargetIdentity { operation: "op", origin_fence: 4, runtime: "vm", target_generation: 8 };
    let finality = TargetFinality { target, suspended_generation: 7, launch: None };
    let original = RollbackLeg { finality, generation: 9, deadline: 50 };
    let refreshed = RollbackLeg { finality, generation: 9, deadline: 51 };
    let exact = same_rollback_leg(Some(original), original);
    let wrong_deadline = same_rollback_leg(Some(refreshed), original);
    let absent = same_rollback_leg(None, original);
    let checked = same_rollback_leg(observed, expected);
    assert(exact && !wrong_deadline && !absent && (checked ==> (observed matches Some(row) && row.deadline == expected.deadline && row.generation == expected.generation))); // checks image_update_leg_equality_result with image_update_permit_client::park_requires_the_original_rollback_deadline in image_update_permit::rollback_replay_and_park_keep_the_complete_original_reservation
}


fn quiescence_uses_the_current_fence_and_retained_origin() {
    let exact = quiescence_write("sandbox", "sandbox", MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 4, Some(4), 7);
    let missing = quiescence_write("sandbox", "sandbox", MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 4, None, 7);
    let displaced = quiescence_write("sandbox", "sandbox", MajorOpKind::UpdateSandboxImage, OpExecPhase::Executing, 4, Some(7), 7);
    let rollback = quiescence_write("sandbox", "sandbox", MajorOpKind::UpdateSandboxImage, OpExecPhase::FencingRollback, 4, Some(4), 7);
    assert((exact matches Some(plan) && plan.sandbox@ == "sandbox"@ && plan.status@ == "rotating"@ && plan.phase is Executing && plan.write_fence == 7 && plan.deadline_field@ == "$op_lease.deadline_at_ms"@) && missing is None && displaced is None && rollback is None); // checks image_update_quiescence_filter_result with image_update_permit_client::quiescence_uses_the_current_fence_and_retained_origin in image_update_permit::quiescence_write_keeps_the_original_selector_coordinates
}

}
