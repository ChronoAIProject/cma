use cma_sandbox_adapter::{home_export_job_shape::HomeClaimMode, management_target_policy::*};
use vstd::prelude::*;

verus! {

pub fn claim_fence_keeps_the_original_annotation_values() {
    let absent = native_claim_fence_annotations(None);
    let live = native_claim_fence_annotations(Some(NativeClaimFence {
        op_id: "original-op", op_fence: 73, claim_key: "original-key",
    }));
    let ghost fields = live.unwrap();
    let ghost original = fields.op_id == ("cma/op-id", "original-op")
        && fields.op_fence == ("cma/op-fence", 73)
        && fields.claim_key == ("cma/pool-claim-key", "original-key");
    assert(absent is None && live is Some && original); // checks native_claim_fence_annotations_rule with pool_management_target::claim_fence_keeps_the_original_annotation_values in pool_management_plan::native_claim_resource_keeps_request_and_original_fence
}

pub fn pool_definition_fence_preserves_absence_and_decimal_input() {
    let absent = pool_definition_fence(None);
    let zero = pool_definition_fence(Some(0));
    let held = pool_definition_fence(Some(73));
    assert(absent == None && zero == Some(("cma/pool-op-fence", 0)) && held == Some(("cma/pool-op-fence", 73))); // checks pool_definition_fence_rule with pool_management_target::pool_definition_fence_preserves_absence_and_decimal_input in pool_management_plan::pool_resource_preserves_original_template_and_fence
}

pub fn sandbox_selector_uses_the_original_name_only_with_policy() {
    let matched = pool_sandbox_selector_template(Some(&7u8), "binding-template");
    let absent = pool_sandbox_selector_template::<u8>(None, "binding-template");
    assert(matched == Some("binding-template") && absent == None); // checks pool_sandbox_selector_template_rule with pool_management_target::sandbox_selector_uses_the_original_name_only_with_policy in pool_management_plan::sandbox_projection_keeps_only_the_requested_controller_label
}

pub fn template_network_preserves_the_original_route_and_policy() {
    let static_configured = pool_template_network(true, Some(&17u8));
    let static_default = pool_template_network::<u8>(true, None);
    let managed = pool_template_network(false, Some(&23u8));
    let default = pool_template_network::<u8>(false, None);
    assert(static_configured == PoolTemplateNetwork::Static(Some(&17u8)) && static_default == PoolTemplateNetwork::Static(None) && managed == PoolTemplateNetwork::Managed(&23u8) && default == PoolTemplateNetwork::Default); // checks pool_template_network_rule with pool_management_target::template_network_preserves_the_original_route_and_policy in pool_management_plan::pool_template_network_keeps_static_legacy_and_absent_policy
}

pub fn template_home_keeps_each_layout_and_both_resource_floors() {
    let legacy = native_template_home(HomeClaimMode::LegacySnapshot, 99, 63);
    let empty = native_template_home(HomeClaimMode::NativeVctEmpty, 99, 65);
    let full = native_template_home(HomeClaimMode::NativeVctFullHome, 101, 63);
    let boundary = native_template_home(HomeClaimMode::NativeVctFullHome, 100, 64);
    let empty_initializer = empty.initializer;
    let full_initializer = full.initializer;
    let boundary_initializer = boundary.initializer;
    let ghost legacy_matches = legacy.mount_path == "/home/cma" && legacy.initializer is None;
    let ghost empty_matches = empty.mount_path == "/home/cma" && empty_initializer is Some
        && empty_initializer.unwrap().layout == "native-vct-empty-v1"
        && empty_initializer.unwrap().command == "--initialize-home"
        && empty_initializer.unwrap().cpu_millis == 100 && empty_initializer.unwrap().memory_mib == 65;
    let ghost full_matches = full.mount_path == "/home" && full_initializer is Some
        && full_initializer.unwrap().layout == "native-vct-full-home-v2"
        && full_initializer.unwrap().command == "--initialize-home-tree"
        && full_initializer.unwrap().cpu_millis == 101 && full_initializer.unwrap().memory_mib == 64;
    let ghost boundary_matches = boundary_initializer is Some
        && boundary_initializer.unwrap().cpu_millis == 100 && boundary_initializer.unwrap().memory_mib == 64;
    assert(legacy_matches && empty_matches && full_matches && boundary_matches); // checks native_template_home_rule with pool_management_target::template_home_keeps_each_layout_and_both_resource_floors in pool_management_plan::native_template_preserves_original_home_and_pod_fields
}

pub fn pool_admission_checks_both_marker_presences() {
    let open = pool_admission_is_open(false, false);
    let retiring = pool_admission_is_open(true, false);
    let cold = pool_admission_is_open(false, true);
    let both = pool_admission_is_open(true, true);
    assert(open && !retiring && !cold && !both); // checks pool_admission_open_rule with pool_management_target::pool_admission_checks_both_marker_presences in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_allows_zero_after_either_retirement_marker() {
    let open = pool_target_admission_allowed(2, (false, false));
    let retiring = pool_target_admission_allowed(2, (true, false));
    let cold = pool_target_admission_allowed(2, (false, true));
    let ordinary_zero = pool_target_admission_allowed(0, (true, false));
    let cold_zero = pool_target_admission_allowed(0, (false, true));
    assert(open && !retiring && !cold && ordinary_zero && cold_zero); // checks pool_target_admission_rule with pool_management_target::pool_target_allows_zero_after_either_retirement_marker in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_retains_exact_original_uid() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let same = pool_target_uid_matches(Some("old"), Some("old"));
    let replaced = pool_target_uid_matches(Some("old"), Some("new"));
    let missing = pool_target_uid_matches(Some("old"), None);
    let unexpectedly_present = pool_target_uid_matches(None, Some("old"));
    let both_missing = pool_target_uid_matches(None, None);
    assert(same && !replaced && !missing && !unexpectedly_present && both_missing); // checks pool_target_uid_rule with pool_management_target::pool_target_retains_exact_original_uid in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_recovery_requires_same_uid_and_verified_spec() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let exact = pool_target_recovery_matches(Some("old"), Some("old"), Some(true));
    let replaced = pool_target_recovery_matches(Some("old"), Some("new"), Some(true));
    let drift = pool_target_recovery_matches(Some("old"), Some("old"), Some(false));
    let not_verified = pool_target_recovery_matches(Some("old"), Some("old"), None);
    assert(exact && !replaced && !drift && !not_verified); // checks pool_target_recovery_rule with pool_management_target::pool_target_recovery_requires_same_uid_and_verified_spec in pool_management_target::pool_target_rules_keep_both_markers_and_original_uid
}

pub fn pool_target_only_patches_a_changed_qualified_replica_count() {
    let equal = pool_target_needs_patch(1000, 1000);
    let up = pool_target_needs_patch(2, 3);
    let down = pool_target_needs_patch(2, 0);
    assert(!equal && up && down); // checks pool_target_needs_patch_rule with pool_management_target::pool_target_only_patches_a_changed_qualified_replica_count in pool_management_target::pool_target_patch_decision_preserves_qualified_json_equality
}

pub fn resize_checks_seed_only_for_positive_target_and_relevant_resources() {
    let healthy = pool_resize_checks_seed(1, true, false);
    let drift = pool_resize_checks_seed(1, false, true);
    let other = pool_resize_checks_seed(1, false, false);
    let zero = pool_resize_checks_seed(0, true, false);
    let zero_drift = pool_resize_checks_seed(0, false, true);
    assert(healthy && drift && !other && !zero && !zero_drift); // checks pool_resize_check_seed_rule with pool_management_target::resize_checks_seed_only_for_positive_target_and_relevant_resources in pool_management_target::resize_seed_check_requires_positive_target_and_relevant_resources
}
pub fn seed_requires_exact_uid_format_and_true_ready() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); reveal_strlit("1"); reveal_strlit("2"); }
    let exact = pool_seed_matches("uid", Some("uid"), false, Some("1"), Some(true));
    let replaced = pool_seed_matches("uid", Some("other"), false, Some("1"), Some(true));
    let no_uid = pool_seed_matches("uid", None, false, Some("1"), Some(true));
    let deleting = pool_seed_matches("uid", Some("uid"), true, Some("1"), Some(true));
    let changed_format = pool_seed_matches("uid", Some("uid"), false, Some("2"), Some(true));
    let no_format = pool_seed_matches("uid", Some("uid"), false, None, Some(true));
    let unready = pool_seed_matches("uid", Some("uid"), false, Some("1"), Some(false));
    let bad_ready = pool_seed_matches("uid", Some("uid"), false, Some("1"), None);
    assert(exact && !replaced && !no_uid && !deleting && !changed_format && !no_format && !unready && !bad_ready); // checks pool_seed_identity_rule with pool_management_target::seed_requires_exact_uid_format_and_true_ready in pool_management_target::seed_rule_requires_original_live_ready_snapshot
}

pub fn pool_reconcile_create_keeps_the_original_reply() {
    let acknowledged = pool_reconcile_create_reply::<u32, u32>(Ok(17));
    let failed = pool_reconcile_create_reply::<u32, u32>(Err(504));
    assert(acknowledged == Ok(PoolReconcileCreate::Acknowledged(17)) && failed == Err(504)); // checks pool_reconcile_create_reply_rule with pool_management_target::pool_reconcile_create_keeps_the_original_reply in pool_management_target::pool_management_reconcile::reconcile_create_retains_reply_kind_error_order_and_unanswered_write
}

pub fn pool_failed_create_keeps_the_exact_readback_payload() {
    let recovered = pool_create_readback(504u32, Ok(Some(7u32)));
    let absent = pool_create_readback::<u32, u32>(504, Ok(None));
    let failed = pool_create_readback::<u32, u32>(504, Err(429));
    assert(recovered == Ok(7) && absent == Err(504) && failed == Err(429)); // checks pool_create_readback_rule with pool_management_target::pool_failed_create_keeps_the_exact_readback_payload in pool_management_target::pool_create_recovers_once_and_preserves_provider_error_order
}

pub fn original_spec_error_yields_only_to_an_actual_retirement_marker() {
    let matching = bound_pool_spec_result::<u32>(Ok(()), true, true);
    let mismatch = bound_pool_spec_result(Err(5u32), false, false);
    let ordinary = bound_pool_spec_result(Err(5u32), true, false);
    let cold = bound_pool_spec_result(Err(5u32), false, true);
    assert(matching == Ok(()) && mismatch == Err(BoundPoolSpecError::Verification(5)) && ordinary == Err(BoundPoolSpecError::Retiring) && cold == Err(BoundPoolSpecError::Retiring)); // checks bound_pool_spec_result_rule with pool_management_target::original_spec_error_yields_only_to_an_actual_retirement_marker in pool_management_target::bound_pool_spec_verification_keeps_template_and_retirement_error_priority
}

pub fn bound_pool_reads_preserve_template_priority_and_exact_observations() {
    let failed = bound_pool_read_result::<u32, u32, u32>(Err(429), Err(403));
    let original_pool_error = bound_pool_read_result::<u32, u32, u32>(Ok(Some(2)), Err(403));
    let both = bound_pool_read_result::<u32, u32, u32>(Ok(Some(2)), Ok(Some(3)));
    let absent = bound_pool_read_result::<u32, u32, u32>(Ok(None), Ok(Some(3)));
    let only_template = bound_pool_read_result::<u32, u32, u32>(Ok(Some(2)), Ok(None));
    assert(failed == Err(429) && original_pool_error == Err(403) && both == Ok((Some(2), Some(3))) && absent == Ok((None, Some(3))) && only_template == Ok((Some(2), None))); // checks bound_pool_read_order_rule with pool_management_target::bound_pool_reads_preserve_template_priority_and_exact_observations in pool_management_target::bound_pool_read_checks_original_identity_and_error_order
}

pub fn surviving_pool_respects_both_retirement_markers_when_template_is_absent() {
    let original_pair = bound_surviving_pool_allowed(true, (true, true));
    let open = bound_surviving_pool_allowed(false, (false, false));
    let retiring = bound_surviving_pool_allowed(false, (true, false));
    let cold_retiring = bound_surviving_pool_allowed(false, (false, true));
    assert(original_pair && open && !retiring && !cold_retiring); // checks bound_surviving_pool_rule with pool_management_target::surviving_pool_respects_both_retirement_markers_when_template_is_absent in pool_management_target::bound_pool_read_checks_original_identity_and_error_order
}

pub fn bound_zero_requires_both_original_live_objects() {
    let both = bound_zero_live_pair(Some((41u32, false)), Some((73u32, false)));
    let pool_missing = bound_zero_live_pair::<u32, u32>(None, Some((73u32, false)));
    let template_missing = bound_zero_live_pair::<u32, u32>(Some((41u32, false)), None);
    let pool_deleting = bound_zero_live_pair(Some((41u32, true)), Some((73u32, false)));
    let template_deleting = bound_zero_live_pair(Some((41u32, false)), Some((73u32, true)));
    assert(both == Some((41, 73)) && pool_missing == None && template_missing == None && pool_deleting == None && template_deleting == None); // checks bound_zero_live_pair_rule with pool_management_target::bound_zero_requires_both_original_live_objects in pool_management_target::pool_management_zero::bound_zero_reads_keep_the_original_objects_and_provider_error
}

pub fn bound_zero_requires_the_current_binding_and_both_zero_counts() {
    proof { reveal_strlit("pool"); reveal_strlit("pool-uid"); reveal_strlit("template"); reveal_strlit("template-uid"); reveal_strlit("digest"); reveal_strlit("other"); }
    let original = BoundPoolIdentity {
        pool_name: "pool", pool_uid: "pool-uid", template_name: "template",
        template_uid: "template-uid", config_digest: "digest",
    };
    let zero = bound_zero_status(original, original, true, true, true, 0, 0);
    let pool_name = bound_zero_status(original, BoundPoolIdentity { pool_name: "other", ..original }, true, true, true, 0, 0);
    let pool_uid = bound_zero_status(original, BoundPoolIdentity { pool_uid: "other", ..original }, true, true, true, 0, 0);
    let template_name = bound_zero_status(original, BoundPoolIdentity { template_name: "other", ..original }, true, true, true, 0, 0);
    let template_uid = bound_zero_status(original, BoundPoolIdentity { template_uid: "other", ..original }, true, true, true, 0, 0);
    let digest = bound_zero_status(original, BoundPoolIdentity { config_digest: "other", ..original }, true, true, true, 0, 0);
    let spec = bound_zero_status(original, original, false, true, true, 0, 0);
    let policy = bound_zero_status(original, original, true, false, true, 0, 0);
    let stale = bound_zero_status(original, original, true, true, false, 0, 0);
    let desired = bound_zero_status(original, original, true, true, true, 1, 0);
    let ready = bound_zero_status(original, original, true, true, true, 0, 1);
    assert(zero && !pool_name && !pool_uid && !template_name && !template_uid && !digest && !spec && !policy && !stale && !desired && !ready); // checks bound_zero_status_rule with pool_management_target::bound_zero_requires_the_current_binding_and_both_zero_counts in pool_management_target::pool_management_zero::bound_zero_checks_the_current_binding_and_replica_counts
}

pub fn fenced_pool_chooses_patch_keep_or_one_reread() {
    let same = fenced_pool_target_action(1, 1, Some(5), 5, true);
    let older_cached = fenced_pool_target_action(1, 1, Some(4), 5, true);
    let older_live = fenced_pool_target_action(1, 1, Some(4), 5, false);
    let absent = fenced_pool_target_action(1, 1, None, 5, true);
    let newer = fenced_pool_target_action(1, 1, Some(6), 5, true);
    let changed = fenced_pool_target_action(1, 0, Some(5), 5, true);
    assert(same == FencedPoolTargetAction::Keep && older_cached == FencedPoolTargetAction::Reread && older_live == FencedPoolTargetAction::Keep && absent == FencedPoolTargetAction::Patch && newer == FencedPoolTargetAction::Patch && changed == FencedPoolTargetAction::Patch); // checks fenced_pool_target_rule with pool_management_target::fenced_pool_chooses_patch_keep_or_one_reread in pool_management_target::pool_management_fenced::fenced_pool_actions_keep_the_one_reread
}

pub fn fenced_pool_patch_preserves_status_and_the_reread_limit() {
    let missing = fenced_pool_patch_error_action(Some(404), true);
    let conflict = fenced_pool_patch_error_action(Some(409), true);
    let precondition = fenced_pool_patch_error_action(Some(412), true);
    let live_missing = fenced_pool_patch_error_action(Some(404), false);
    let live_conflict = fenced_pool_patch_error_action(Some(409), false);
    let live_precondition = fenced_pool_patch_error_action(Some(412), false);
    let server = fenced_pool_patch_error_action(Some(500), true);
    let transport = fenced_pool_patch_error_action(None, true);
    assert(missing == FencedPoolPatchErrorAction::Reread && conflict == FencedPoolPatchErrorAction::Reread && precondition == FencedPoolPatchErrorAction::Reread && live_missing == FencedPoolPatchErrorAction::ProviderError && live_conflict == FencedPoolPatchErrorAction::ProviderError && live_precondition == FencedPoolPatchErrorAction::PreconditionFailed && server == FencedPoolPatchErrorAction::ProviderError && transport == FencedPoolPatchErrorAction::ProviderError); // checks fenced_pool_patch_error_rule with pool_management_target::fenced_pool_patch_preserves_status_and_the_reread_limit in pool_management_target::pool_management_fenced::fenced_pool_actions_keep_the_one_reread
}

pub fn native_pool_retirement_keeps_exact_identity_and_error_priority() {
    proof { reveal_strlit("scope"); reveal_strlit("owner"); reveal_strlit("uid"); reveal_strlit("kind"); reveal_strlit("digest"); reveal_strlit("other"); }
    let expected = ExpectedPoolRetirement { namespace: "scope", owner: "owner", uid: Some("uid"), kind: "kind", config_digest: "digest" };
    let unpinned = ExpectedPoolRetirement { namespace: "scope", owner: "owner", uid: None, kind: "kind", config_digest: "digest" };
    let original = ObservedPoolRetirement { namespace: Some("scope"), owner: Some("owner"), uid: Some("uid"), kind: Some("kind"), config_digest: Some("digest") };
    let foreign_namespace = ObservedPoolRetirement { namespace: Some("other"), owner: Some("owner"), uid: None, kind: None, config_digest: None };
    let foreign_owner = ObservedPoolRetirement { namespace: Some("scope"), owner: None, uid: None, kind: None, config_digest: None };
    let no_uid = ObservedPoolRetirement { namespace: Some("scope"), owner: Some("owner"), uid: None, kind: Some("kind"), config_digest: Some("digest") };
    let replaced = ObservedPoolRetirement { namespace: Some("scope"), owner: Some("owner"), uid: Some("other"), kind: None, config_digest: None };
    let wrong_kind = ObservedPoolRetirement { namespace: Some("scope"), owner: Some("owner"), uid: Some("uid"), kind: Some("other"), config_digest: Some("digest") };
    let wrong_digest = ObservedPoolRetirement { namespace: Some("scope"), owner: Some("owner"), uid: Some("uid"), kind: Some("kind"), config_digest: None };
    let accepted = pool_retirement_identity(expected, original);
    let namespace = pool_retirement_identity(expected, foreign_namespace);
    let owner = pool_retirement_identity(expected, foreign_owner);
    let uid_missing = pool_retirement_identity(expected, no_uid);
    let replacement = pool_retirement_identity(expected, replaced);
    let kind = pool_retirement_identity(expected, wrong_kind);
    let digest = pool_retirement_identity(expected, wrong_digest);
    let historical = pool_retirement_identity(unpinned, no_uid);
    assert(accepted == PoolRetirementIdentity::Original && namespace == PoolRetirementIdentity::Foreign && owner == PoolRetirementIdentity::Foreign && uid_missing == PoolRetirementIdentity::Replaced && replacement == PoolRetirementIdentity::Replaced && kind == PoolRetirementIdentity::DefinitionMismatch && digest == PoolRetirementIdentity::DefinitionMismatch && historical == PoolRetirementIdentity::Original); // checks pool_retirement_identity_rule with pool_management_target::native_pool_retirement_keeps_exact_identity_and_error_priority in pool_management_target::pool_management_fenced::retirement_identity_prioritizes_the_original_scope_and_uid
}

pub fn named_delete_skips_an_object_already_terminating() {
    let live = named_pool_delete_requires_write::<u32>(None);
    let deleting = named_pool_delete_requires_write(Some(8u32));
    assert(live && !deleting); // checks named_pool_delete_write_rule with pool_management_target::named_delete_skips_an_object_already_terminating in pool_management_target::pool_management_fenced::named_pool_delete_checks_preconditions_and_original_reply
}

pub fn named_delete_distinguishes_absence_preconditions_and_original_error() {
    let acknowledged = named_pool_delete_result::<u32>(Ok(()));
    let absent = named_pool_delete_result(Err((Some(404), 2u32)));
    let precondition = named_pool_delete_result(Err((Some(412), 3u32)));
    let busy = named_pool_delete_result(Err((Some(409), 4u32)));
    let transport = named_pool_delete_result(Err((None, 5u32)));
    assert(acknowledged == Ok(true) && absent == Ok(false) && precondition == Err(NamedPoolDeleteError::PreconditionFailed) && busy == Err(NamedPoolDeleteError::Failure(4)) && transport == Err(NamedPoolDeleteError::Failure(5))); // checks named_pool_delete_rule with pool_management_target::named_delete_distinguishes_absence_preconditions_and_original_error in pool_management_target::pool_management_fenced::named_pool_delete_checks_preconditions_and_original_reply
}

pub fn pool_removal_uses_original_pool_error_or_presence_before_template() {
    let both_failed = pool_removal_observation::<u32, u32, u32>(Err(417), Err(503));
    let remaining_pool = pool_removal_observation::<u32, u32, u32>(Ok(Some(19)), Err(503));
    let failed_template = pool_removal_observation::<u32, u32, u32>(Ok(None), Err(503));
    let remaining_template = pool_removal_observation::<u32, u32, u32>(Ok(None), Ok(Some(29)));
    let absent = pool_removal_observation::<u32, u32, u32>(Ok(None), Ok(None));
    assert(both_failed == Err(417) && remaining_pool == Ok(PoolRemovalStatus::PendingPoolDeletion) && failed_template == Err(503) && remaining_template == Ok(PoolRemovalStatus::PendingTemplateDeletion) && absent == Ok(PoolRemovalStatus::Removed)); // checks pool_removal_observation_rule with pool_management_target::pool_removal_uses_original_pool_error_or_presence_before_template in pool_management_target::pool_management_finality::retirement_readback_requires_both_names_and_pool_first_results
}

pub fn cached_retirement_requires_the_original_uid_before_a_write() {
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit(""); }
    let live = cached_pool_retirement(Some("old"), Some("old"), false);
    let deleting = cached_pool_retirement(Some("old"), Some("old"), true);
    let replaced_deleting = cached_pool_retirement(Some("old"), Some("new"), true);
    let replaced_live = cached_pool_retirement(Some("old"), Some("new"), false);
    let empty = cached_pool_retirement(None, Some(""), false);
    let missing = cached_pool_retirement(None, None, false);
    let deleting_without_uid = cached_pool_retirement(None, None, true);
    assert(live == CachedPoolRetirement::Delete("old") && deleting == CachedPoolRetirement::Pending && replaced_deleting == CachedPoolRetirement::ReadLive && replaced_live == CachedPoolRetirement::ReadLive && empty == CachedPoolRetirement::ReadLive && missing == CachedPoolRetirement::ReadLive && deleting_without_uid == CachedPoolRetirement::Pending); // checks cached_pool_retirement_rule with pool_management_target::cached_retirement_requires_the_original_uid_before_a_write in pool_management_target::pool_management_cached_retire::cached_retirement_requires_the_original_uid_before_writing
}

pub fn cached_delete_uses_exact_precondition_fallbacks_and_errors() {
    let acknowledged = cached_pool_delete_result::<u32>(Ok(()));
    let absent = cached_pool_delete_result(Err((Some(404), 41u32)));
    let conflict = cached_pool_delete_result(Err((Some(409), 42u32)));
    let stale = cached_pool_delete_result(Err((Some(412), 43u32)));
    let service = cached_pool_delete_result(Err((Some(503), 44u32)));
    let transport = cached_pool_delete_result(Err((None, 45u32)));
    assert(acknowledged == Ok(CachedPoolDelete::Pending) && absent == Ok(CachedPoolDelete::Absent) && conflict == Ok(CachedPoolDelete::ReadLive) && stale == Ok(CachedPoolDelete::ReadLive) && service == Err(44) && transport == Err(45)); // checks cached_pool_delete_rule with pool_management_target::cached_delete_uses_exact_precondition_fallbacks_and_errors in pool_management_target::pool_management_cached_retire::cached_delete_uses_only_the_original_uid_and_preserves_provider_replies
}

pub fn pool_watch_absence_requires_sync_and_the_missing_name() {
    let absent = pool_watch_absent(true, false);
    let unsynced = pool_watch_absent(false, false);
    let present = pool_watch_absent(true, true);
    assert(absent && !unsynced && !present); // checks pool_watch_absent_rule with pool_management_target::pool_watch_absence_requires_sync_and_the_missing_name in pool_management_target::pool_management_cached_retire::watch_retirement_needs_original_witnesses
}

pub fn pool_watch_removal_requires_the_retained_uid_and_absent_name() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let removed = pool_watch_removed(false, Some("original"), Some("original"));
    let present = pool_watch_removed(true, Some("original"), Some("original"));
    let changed = pool_watch_removed(false, Some("original"), Some("replacement"));
    let unwitnessed = pool_watch_removed(false, Some("original"), None);
    let unpinned = pool_watch_removed(false, None, Some("original"));
    assert(removed && !present && !changed && !unwitnessed && !unpinned); // checks pool_watch_removed_rule with pool_management_target::pool_watch_removal_requires_the_retained_uid_and_absent_name in pool_management_target::pool_management_cached_retire::watch_retirement_needs_original_witnesses
}

pub fn pool_watch_deleting_respects_the_optional_retained_uid() {
    proof { reveal_strlit("original"); reveal_strlit("replacement"); }
    let matched = pool_watch_deleting(Some("original"), Some("original"));
    let unpinned = pool_watch_deleting(None, Some("original"));
    let changed = pool_watch_deleting(Some("original"), Some("replacement"));
    let no_witness = pool_watch_deleting(None, None);
    assert(matched && unpinned && !changed && !no_witness); // checks pool_watch_deleting_rule with pool_management_target::pool_watch_deleting_respects_the_optional_retained_uid in pool_management_target::pool_management_cached_retire::watch_retirement_needs_original_witnesses
}

pub fn pool_watch_rereads_unless_both_cache_observations_confirm_absence() {
    let no_cache = pool_watch_requires_get(None);
    let complete = pool_watch_requires_get(Some((true, Some(true))));
    let pool_present = pool_watch_requires_get(Some((false, None)));
    let template_present = pool_watch_requires_get(Some((true, Some(false))));
    let missing_template_observation = pool_watch_requires_get(Some((true, None)));
    assert(!no_cache && !complete && pool_present && template_present && missing_template_observation); // checks pool_watch_requires_get_rule with pool_management_target::pool_watch_rereads_unless_both_cache_observations_confirm_absence in pool_management_target::pool_management_cached_retire::watch_retirement_needs_original_witnesses
}

pub fn pool_reconcile_fence_counts_bytes_and_requires_a_positive_fence() {
    let empty = pool_reconcile_fence_valid(0, 1);
    let shortest = pool_reconcile_fence_valid(1, 1);
    let longest = pool_reconcile_fence_valid(128, 1);
    let too_long = pool_reconcile_fence_valid(129, 1);
    let no_fence = pool_reconcile_fence_valid(1, 0);
    assert(shortest && longest && !empty && !too_long && !no_fence); // checks pool_reconcile_fence_rule with pool_management_target::pool_reconcile_fence_counts_bytes_and_requires_a_positive_fence in pool_management_target::pool_management_reconcile::pool_reconcile_fence_has_a_byte_limit_and_a_positive_fence
}

pub fn definition_observation_distinguishes_missing_sync_from_a_missing_object() {
    let unsynced = pool_definition_observation::<u32>(None);
    let absent = pool_definition_observation::<u32>(Some(None));
    let cached = pool_definition_observation(Some(Some(7u32)));
    assert(unsynced == PoolDefinitionObservation::ReadLive && absent == PoolDefinitionObservation::Cached(None) && cached == PoolDefinitionObservation::Cached(Some(7))); // checks pool_definition_observation_rule with pool_management_target::definition_observation_distinguishes_missing_sync_from_a_missing_object in pool_management_target::pool_management_reconcile::named_definition_observation_preserves_the_synchronized_absence
}

}
