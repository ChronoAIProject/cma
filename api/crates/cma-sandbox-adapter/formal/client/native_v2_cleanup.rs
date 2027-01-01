use cma_sandbox_adapter::v2_cleanup_policy::*;
use vstd::prelude::*;

verus! {

pub fn a_conflicting_member_blocks_first_descendant_custody() {
    let conflicting = aborted_conflicting_member(None, false);
    let original = aborted_conflicting_member(None, true);
    let retained = aborted_conflicting_member(Some("uid"), false);
    assert(conflicting && !original && !retained); // checks aborted_conflicting_member_rule with native_v2_cleanup::a_conflicting_member_blocks_first_descendant_custody in native_v2_cleanup::foreign_live_member_does_not_supply_descendant_custody
}

pub fn pvc_observation_requires_qualified_owner_or_retained_uid() {
    proof { reveal_strlit("member"); reveal_strlit("volume"); reveal_strlit("other"); }
    let owner = aborted_volume_observation_matches(Some("member"), "member", None, "volume");
    let recorded = aborted_volume_observation_matches(None, "member", Some("volume"), "volume");
    let foreign = aborted_volume_observation_matches(Some("other"), "member", Some("other"), "volume");
    assert(owner && recorded && !foreign); // checks aborted_volume_observation_matches_rule with native_v2_cleanup::pvc_observation_requires_qualified_owner_or_retained_uid in native_v2_cleanup::cleanup_actions_keep_discovery_before_delete
}

pub fn checkpoint_equality_distinguishes_missing_and_changed_identity() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = same_checkpoint_field(Some("uid"), Some("uid"));
    let absent = same_checkpoint_field(None, None);
    let changed = same_checkpoint_field(Some("uid"), Some("other"));
    let added = same_checkpoint_field(None, Some("uid"));
    assert(exact && absent && !changed && !added); // checks aborted_checkpoint_field_rule with native_v2_cleanup::checkpoint_equality_distinguishes_missing_and_changed_identity in native_v2_cleanup::cleanup_actions_keep_discovery_before_delete
}

pub fn checkpoint_precedes_delete_or_wait_when_any_identity_changes() {
    let before = AbortedCheckpointFields { claim: None, member_name: None, member_uid: None, volume: None };
    let claim = AbortedCheckpointFields { claim: Some("claim"), ..before };
    let member_name = AbortedCheckpointFields { member_name: Some("member"), ..before };
    let member_uid = AbortedCheckpointFields { member_uid: Some("uid"), ..before };
    let volume = AbortedCheckpointFields { volume: Some("volume"), ..before };
    let changed_claim = aborted_cleanup_action(before, claim, true);
    let changed_name = aborted_cleanup_action(before, member_name, true);
    let changed_uid = aborted_cleanup_action(before, member_uid, true);
    let changed_volume = aborted_cleanup_action(before, volume, false);
    let deleting = aborted_cleanup_action(before, before, false);
    let ready = aborted_cleanup_action(before, before, true);
    assert(changed_claim is Checkpoint && changed_name is Checkpoint && changed_uid is Checkpoint && changed_volume is Checkpoint && deleting is Wait && ready is Delete); // checks aborted_cleanup_action_rule with native_v2_cleanup::checkpoint_precedes_delete_or_wait_when_any_identity_changes in native_v2_cleanup::cleanup_actions_keep_discovery_before_delete
}

pub fn an_unlinked_survivor_blocks_finality_even_with_no_retained_uid() {
    proof { reveal_strlit("member"); reveal_strlit("foreign"); }
    let no_survivor = aborted_unlinked_descendants(None, None, None, None);
    let pod = aborted_unlinked_descendants(None, None, Some(Some("member")), None);
    let pvc = aborted_unlinked_descendants(None, None, None, Some(Some("member")));
    let ownerless_pod = aborted_unlinked_descendants(Some("member"), None, Some(None), None);
    let ownerless_pvc = aborted_unlinked_descendants(Some("member"), None, None, Some(None));
    let foreign_pvc = aborted_unlinked_descendants(Some("member"), None, None, Some(Some("foreign")));
    let linked_pod = aborted_unlinked_descendants(Some("member"), None, Some(Some("member")), None);
    let linked_pvc = aborted_unlinked_descendants(Some("member"), None, None, Some(Some("member")));
    let retained_pvc = aborted_unlinked_descendants(None, Some("volume"), None, Some(None));
    assert(!no_survivor && pod && pvc && ownerless_pod && ownerless_pvc && foreign_pvc && !linked_pod && !linked_pvc && !retained_pvc); // checks aborted_unlinked_descendants_rule with native_v2_cleanup::an_unlinked_survivor_blocks_finality_even_with_no_retained_uid in native_v2_cleanup::retained_member_does_not_settle_unlinked_descendants_or_delete_reowned_volume
}

pub fn delete_replies_keep_acknowledgement_absence_and_retry_distinct() {
    let success = aborted_delete_action(true, None);
    let absent = aborted_delete_action(false, Some(404));
    let retry = aborted_delete_action(false, Some(412));
    let forbidden = aborted_delete_action(false, Some(403));
    let transport = aborted_delete_action(false, None);
    assert(success is Wait && absent is Absent && retry is Retry && forbidden is ProviderError && transport is ProviderError); // checks aborted_delete_action_rule with native_v2_cleanup::delete_replies_keep_acknowledgement_absence_and_retry_distinct in native_v2_cleanup::cleanup_actions_keep_discovery_before_delete
}

pub fn exact_original_value_must_be_present() {
    proof { reveal_strlit("value"); reveal_strlit("foreign"); }
    let same = aborted_value_matches(Some("value"), "value");
    let changed = aborted_value_matches(Some("foreign"), "value");
    let absent = aborted_value_matches(None, "value");
    assert(same && !changed && !absent); // checks aborted_value_matches_rule with native_v2_cleanup::exact_original_value_must_be_present in native_v2_cleanup::original_claim_is_checkpointed_before_delete
}

pub fn known_uid_must_match_while_absent_uid_can_be_recorded() {
    proof { reveal_strlit("uid"); reveal_strlit("other"); }
    let exact = optional_uid_matches(Some("uid"), "uid");
    let foreign = optional_uid_matches(Some("other"), "uid");
    let newly_observed = optional_uid_matches(None, "uid");
    assert(exact && !foreign && newly_observed); // checks aborted_optional_uid_matches_rule with native_v2_cleanup::known_uid_must_match_while_absent_uid_can_be_recorded in native_v2_cleanup::original_claim_is_checkpointed_before_delete
}

pub fn retirement_scope_precedes_uid_and_definition_refusals() {
    proof { reveal_strlit("scope"); reveal_strlit("owner"); reveal_strlit("uid"); reveal_strlit("kind"); reveal_strlit("digest"); reveal_strlit("other"); }
    let foreign = retirement_ownership_route(Some("other"), Some("owner"), "scope", "owner", Some("other"), Some("uid"), Some("other"), "kind", Some("other"), "digest");
    let rebound = retirement_ownership_route(Some("scope"), Some("owner"), "scope", "owner", Some("other"), Some("uid"), Some("other"), "kind", Some("other"), "digest");
    let wrong_definition = retirement_ownership_route(Some("scope"), Some("owner"), "scope", "owner", Some("uid"), Some("uid"), Some("kind"), "kind", Some("other"), "digest");
    let original = retirement_ownership_route(Some("scope"), Some("owner"), "scope", "owner", Some("uid"), Some("uid"), Some("kind"), "kind", Some("digest"), "digest");
    assert(foreign is Foreign && rebound is UidChanged && wrong_definition is DefinitionChanged && original is Original); // checks aborted_retirement_route_rule with native_v2_cleanup::retirement_scope_precedes_uid_and_definition_refusals in native_v2_cleanup::retirement_ownership_preserves_refusal_precedence
}

pub fn claim_requires_original_scope_owner_and_key() {
    proof { reveal_strlit("scope"); reveal_strlit("owner"); reveal_strlit("key"); reveal_strlit("other"); }
    let exact = aborted_claim_identity_matches(Some("scope"), Some("owner"), Some("key"), "scope", "owner", "key");
    let wrong_scope = aborted_claim_identity_matches(Some("other"), Some("owner"), Some("key"), "scope", "owner", "key");
    let wrong_owner = aborted_claim_identity_matches(Some("scope"), Some("other"), Some("key"), "scope", "owner", "key");
    let wrong_key = aborted_claim_identity_matches(Some("scope"), Some("owner"), Some("other"), "scope", "owner", "key");
    assert(exact && !wrong_scope && !wrong_owner && !wrong_key); // checks aborted_claim_identity_rule with native_v2_cleanup::claim_requires_original_scope_owner_and_key in native_v2_cleanup::original_claim_is_checkpointed_before_delete
}

pub fn member_retains_uid_or_requires_compatible_claim_owner() {
    proof { reveal_strlit("member"); reveal_strlit("claim"); reveal_strlit("other"); }
    let exact_uid = aborted_member_matches(Some("member"), "member", Some("claim"), None);
    let new_member = aborted_member_matches(None, "member", Some("claim"), Some("claim"));
    let wrong_owner = aborted_member_matches(None, "member", Some("claim"), Some("other"));
    let wrong_member = aborted_member_matches(Some("other"), "member", Some("claim"), Some("claim"));
    let unknown = aborted_member_matches(None, "member", None, Some("claim"));
    assert(exact_uid && new_member && !wrong_owner && !wrong_member && !unknown); // checks aborted_member_matches_rule with native_v2_cleanup::member_retains_uid_or_requires_compatible_claim_owner in native_v2_cleanup::retained_descendant_identity_does_not_follow_replacements
}

pub fn pod_requires_the_independently_linked_member_uid() {
    proof { reveal_strlit("member"); reveal_strlit("other"); }
    let exact = aborted_pod_matches(Some("member"), "member");
    let rebound = aborted_pod_matches(Some("member"), "other");
    let unknown = aborted_pod_matches(None, "member");
    assert(exact && !rebound && !unknown); // checks aborted_pod_matches_rule with native_v2_cleanup::pod_requires_the_independently_linked_member_uid in native_v2_cleanup::retained_descendant_identity_does_not_follow_replacements
}

pub fn volume_requires_retained_uid_or_compatible_owner_evidence() {
    proof { reveal_strlit("volume"); reveal_strlit("member"); reveal_strlit("other"); }
    let exact = aborted_pvc_matches(Some("volume"), "volume", None, None);
    let original_parent = aborted_pvc_matches(None, "volume", Some("member"), Some("member"));
    let unconfirmed = aborted_pvc_matches(None, "volume", None, Some("member"));
    let replacement = aborted_pvc_matches(Some("other"), "volume", Some("member"), Some("member"));
    assert(exact && original_parent && !unconfirmed && !replacement); // checks aborted_pvc_matches_rule with native_v2_cleanup::volume_requires_retained_uid_or_compatible_owner_evidence in native_v2_cleanup::retained_descendant_identity_does_not_follow_replacements
}

pub fn only_an_unowned_non_deleting_volume_needs_a_delete() {
    let unowned = aborted_pvc_needs_delete(0, false);
    let owned = aborted_pvc_needs_delete(1, false);
    let deleting = aborted_pvc_needs_delete(0, true);
    assert(unowned && !owned && !deleting); // checks aborted_pvc_needs_delete_rule with native_v2_cleanup::only_an_unowned_non_deleting_volume_needs_a_delete in native_v2_cleanup::retained_member_does_not_settle_unlinked_descendants_or_delete_reowned_volume
}

pub fn owner_requires_exact_api_kind_name_and_nonempty_uid() {
    proof { reveal_strlit("api"); reveal_strlit("kind"); reveal_strlit("name"); reveal_strlit("uid"); reveal_strlit("other"); reveal_strlit(""); }
    let exact = aborted_owner_ref_matches("api", "kind", "name", "uid", "api", "kind", "name");
    let wrong_api = aborted_owner_ref_matches("other", "kind", "name", "uid", "api", "kind", "name");
    let wrong_kind = aborted_owner_ref_matches("api", "other", "name", "uid", "api", "kind", "name");
    let wrong_name = aborted_owner_ref_matches("api", "kind", "other", "uid", "api", "kind", "name");
    let empty_uid = aborted_owner_ref_matches("api", "kind", "name", "", "api", "kind", "name");
    assert(exact && !wrong_api && !wrong_kind && !wrong_name && !empty_uid); // checks aborted_owner_ref_matches_rule with native_v2_cleanup::owner_requires_exact_api_kind_name_and_nonempty_uid in native_v2_cleanup::retained_descendant_identity_does_not_follow_replacements
}

pub fn owner_selection_uses_the_first_complete_reference() {
    proof { reveal_strlit("api"); reveal_strlit("kind"); reveal_strlit("name"); reveal_strlit(""); reveal_strlit("uid"); reveal_strlit("later"); reveal_strlit("foreign"); }
    let empty = ("api", "kind", "name", "");
    let first = ("api", "kind", "name", "uid");
    let later = ("api", "kind", "name", "later");
    let owners: &[(&str, &str, &str, &str)] = &[empty, first, later];
    proof { assert(owners@ =~= seq![empty, first, later]); }
    let found = aborted_first_owner_ref(owners, "api", "kind", "name");
    let absent = aborted_first_owner_ref(owners, "api", "kind", "foreign");
    assert(found == Some(1) && absent.is_none()); // checks aborted_first_owner_rule with native_v2_cleanup::owner_selection_uses_the_first_complete_reference in native_v2_cleanup::retained_descendant_identity_does_not_follow_replacements
}

}
