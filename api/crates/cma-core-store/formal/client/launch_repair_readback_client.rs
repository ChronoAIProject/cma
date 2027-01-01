use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
    launch_default_pin, launch_epoch, launch_key_source, launch_lineage, launch_profile_admitted,
    launch_reservation, launch_reservation_free, launch_reserved_ids, launch_reserved_indices,
    launch_workspace_action, launch_workspace_count_matches, launch_workspace_pin_matches,
    LaunchEpochError, LaunchEpochField, LaunchKeySource, LaunchLineage, LaunchPinSource,
    LaunchReservedIds, LaunchWorkspaceAction,
};
use vstd::prelude::*;

verus! {
    pub fn receiver_epoch_uses_original_presence() {
        let first = launch_epoch(LaunchEpochField::Absent, false);
        let missing = launch_epoch(LaunchEpochField::Absent, true);
        let good = launch_epoch(LaunchEpochField::Integer(7), true);
        let max = launch_epoch(LaunchEpochField::Integer(i64::MAX), true);
        let zero = launch_epoch(LaunchEpochField::Integer(0), false);
        let ghost exact = first == Ok(1) && missing is Err && good == Ok(8)
            && (max matches Err(LaunchEpochError::Exhausted))
            && (zero matches Err(LaunchEpochError::Invalid));
        assert(exact); // checks launch_epoch_rule with launch_repair_readback_client::receiver_epoch_uses_original_presence in launch_repair_readback::epoch_errors_distinguish_missing_invalid_and_exhausted
    }

    pub fn pins_only_the_original_workspace_lineage() {
        let original = ("create:sbx", 1);
        let later = ("replace:sbx", 5);
        let original_predecessor = launch_lineage(original, None, Some(original));
        let different_predecessor = launch_lineage(original, None, Some(later));
        let retained = launch_lineage(original, Some(original), Some(later));
        let wrong_fence = launch_lineage(original, Some(("create:sbx", 2)), Some(later));
        let missing_predecessor = launch_lineage(original, Some(original), None);
        proof { reveal_strlit("create:sbx"); reveal_strlit("replace:sbx"); }
        let ghost exact = original_predecessor is Reconstruct && different_predecessor is StoredPinOnly
            && retained is Reconstruct && wrong_fence is Refused
            && missing_predecessor is Refused;
        assert(exact); // checks launch_lineage_rule with launch_repair_readback_client::pins_only_the_original_workspace_lineage in launch_repair_readback::workspace_pin_requires_matching_lineage
    }

    pub fn checks_the_exact_workspace_index_and_id() {
        let current = launch_workspace_pin_matches((2, "new"), 2, "new", "old");
        let historical = launch_workspace_pin_matches((2, "old"), 2, "new", "old");
        let foreign = launch_workspace_pin_matches((2, "other"), 2, "new", "old");
        let wrong_index = launch_workspace_pin_matches((1, "new"), 2, "new", "old");
        proof { reveal_strlit("new"); reveal_strlit("old"); reveal_strlit("other"); }
        assert(current && historical && !foreign && !wrong_index); // checks launch_workspace_pin_rule with launch_repair_readback_client::checks_the_exact_workspace_index_and_id in launch_repair_readback::workspace_pins_preserve_id_index_and_count
    }

    pub fn reconciles_the_exact_profile_count() {
        let absent = launch_workspace_count_matches(None, 2);
        let exact = launch_workspace_count_matches(Some(2), 2);
        let removed = launch_workspace_count_matches(Some(2), 1);
        let added = launch_workspace_count_matches(Some(2), 3);
        assert(absent && exact && !removed && !added); // checks launch_workspace_count_rule with launch_repair_readback_client::reconciles_the_exact_profile_count in launch_repair_readback::workspace_pins_preserve_id_index_and_count
    }

    pub fn selects_the_exact_workspace_action() {
        let default = launch_workspace_action(0);
        let indexed = launch_workspace_action(4);
        let ghost exact = default is Default
            && (indexed matches LaunchWorkspaceAction::Profile(index) && index == 4);
        assert(exact); // checks launch_workspace_action_rule with launch_repair_readback_client::selects_the_exact_workspace_action in launch_repair_readback::default_workspace_uses_the_exact_pin_source
    }

    pub fn default_pin_chooses_the_original_row_or_reference() {
        let retained = launch_default_pin(LaunchLineage::Reconstruct, Some(&9u64), Some(&17u64));
        let reconstructed = launch_default_pin::<u64, u64>(LaunchLineage::Reconstruct, None, Some(&17u64));
        let missing = launch_default_pin::<u64, u64>(LaunchLineage::StoredPinOnly, None, Some(&17u64));
        let refused = launch_default_pin(LaunchLineage::Refused, Some(&9u64), Some(&17u64));
        let ghost exact = (retained matches LaunchPinSource::Stored(row) && *row == 9)
            && (reconstructed matches LaunchPinSource::Reconstruct(reference) && *reference == 17)
            && missing is Refused && refused is Refused;
        assert(exact); // checks launch_default_pin_rule with launch_repair_readback_client::default_pin_chooses_the_original_row_or_reference in launch_repair_readback::default_workspace_uses_the_exact_pin_source
    }

    pub fn a_saved_workspace_keeps_its_id_only_under_the_same_keys() {
        let kept = launch_reservation(Some(true), true);
        let renumbered = launch_reservation(Some(true), false);
        let foreign = launch_reservation(Some(false), true);
        let new = launch_reservation(None, true);
        assert(kept is Retain && renumbered is Renumber && foreign is Refused && new is Reserve); // checks launch_repair_reservation_rule with launch_repair_readback_client::a_saved_workspace_keeps_its_id_only_under_the_same_keys in launch_repair_readback::a_saved_workspace_keeps_its_id_only_under_the_same_keys
    }

    pub fn every_possible_workspace_id_is_checked() {
        let items: [LaunchReservedIds<'_>; 1] = [LaunchReservedIds {
            index: 1, reserved: "r", prior: "p", prior_historical: "ph", original: "o", original_historical: "oh",
        }];
        let none: [LaunchReservedIds<'_>; 0] = [];
        let first = launch_reserved_ids(["d", "c", "h"], &none);
        let all = launch_reserved_ids(["d", "c", "h"], &items);
        proof {
            reveal_with_fuel(cma_core_store::sandbox_transactions::launch_repair_readback::rules::launch_reserved_ids_prefix, 3);
        }
        assert(first@.len() == 3 && first@[0]@ == "d"@ && first@[2]@ == "h"@);
        let ghost exact = all@.len() == 8 && all@[0]@ == "d"@ && all@[1]@ == "c"@ && all@[2]@ == "h"@
            && all@[3]@ == "r"@ && all@[4]@ == "p"@ && all@[5]@ == "ph"@ && all@[6]@ == "o"@ && all@[7]@ == "oh"@;
        assert(exact); // checks launch_reserved_ids_rule with launch_repair_readback_client::every_possible_workspace_id_is_checked in launch_repair_readback::the_occupied_row_check_names_every_possible_workspace
    }

    pub fn every_profile_index_and_the_default_are_checked() {
        let items: [LaunchReservedIds<'_>; 2] = [
            LaunchReservedIds { index: 1, reserved: "r", prior: "p", prior_historical: "ph", original: "o", original_historical: "oh" },
            LaunchReservedIds { index: 2, reserved: "r", prior: "p", prior_historical: "ph", original: "o", original_historical: "oh" },
        ];
        let indices = launch_reserved_indices(&items);
        assert(items@[0].index == 1 && items@[1].index == 2);
        assert(indices@.len() == 3 && indices@[0] == 1 && indices@[1] == 2 && indices@[2] == 0); // checks launch_reserved_indices_rule with launch_repair_readback_client::every_profile_index_and_the_default_are_checked in launch_repair_readback::the_occupied_row_check_names_every_possible_workspace
    }

    pub fn a_predecessor_names_the_stored_keys(lease: u64) {
        let prior = launch_key_source(Some(lease));
        let first = launch_key_source(None::<u64>);
        assert(prior == LaunchKeySource::Predecessor(lease) && first is Original); // checks launch_key_source_rule with launch_repair_readback_client::a_predecessor_names_the_stored_keys in launch_repair_readback::a_workspace_is_reserved_under_its_key_and_profile
    }

    pub fn a_profile_is_judged_after_its_key(profile: u64, reference: u64) {
        let same = |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r };
        let own = launch_profile_admitted(true, profile, reference, same);
        let foreign = launch_profile_admitted(false, profile, reference, |l: u64, r: u64| -> (same: bool) requires false, { true });
        assert(own == (profile == reference) && !foreign); // checks launch_profile_admitted_rule with launch_repair_readback_client::a_profile_is_judged_after_its_key in launch_repair_readback::a_workspace_is_reserved_under_its_key_and_profile
    }

    pub fn an_occupied_row_refuses_the_reservation(row: u64) {
        let free = launch_reservation_free(None::<u64>);
        let occupied = launch_reservation_free(Some(row));
        assert(free && !occupied); // checks launch_reservation_free_rule with launch_repair_readback_client::an_occupied_row_refuses_the_reservation in launch_repair_readback::a_workspace_is_reserved_under_its_key_and_profile
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::*;

    /// The same inputs have one answer.
    proof fn launch_profile_admitted_has_one_answer<P, R, Call3: FnOnce(P, R) -> bool>(
        pinned: bool, profile: P, reference: R, valid: Call3, one: bool, other: bool,
    )
        requires
            launch_profile_answers(pinned, profile, reference, valid),
            launch_profile_admitted_rule(pinned, profile, reference, valid, one),
            launch_profile_admitted_rule(pinned, profile, reference, valid, other),
        ensures
            one == other,
    {
    }
}
