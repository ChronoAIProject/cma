use cma_core_store::workspace_effect_target::rules::*;
use cma_sandbox_domain::lease::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn effect_parent_requires_both_coordinates(id: &str, parent_id: &str, owner: &str, parent_owner: &str) {
        let exact = effect_parent_matches(id, parent_id, owner, parent_owner);
        let allowed = effect_parent_matches("sandbox", "sandbox", "owner", "owner");
        let foreign = effect_parent_matches("sandbox", "sandbox", "owner", "other");
        assert((exact <==> id@ == parent_id@ && owner@ == parent_owner@) && allowed && !foreign); // checks workspace_effect_parent_rule as workspace-effect-parent with workspace_effect_target_client::effect_parent_requires_both_coordinates in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }

    pub fn only_exact_create_and_remove_pairs_qualify() {
        let create = effect_kind("preparing", EffectOperation::Create);
        let remove = effect_kind("removing", EffectOperation::Remove);
        let mixed = effect_kind("preparing", EffectOperation::Remove);
        let foreign = effect_kind("preparing", EffectOperation::Other);
        assert((create matches Some((state, kind)) && state@ == "preparing"@ && kind@ == "create_workspace"@) && (remove matches Some((state, kind)) && state@ == "removing"@ && kind@ == "remove_workspace"@) && mixed is None && foreign is None); // checks workspace_effect_kind_rule as workspace-effect-kind with workspace_effect_target_client::only_exact_create_and_remove_pairs_qualify in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }

    pub fn runtime_generation_must_be_the_retained_positive_value(input: Option<u64>, retained: u64) {
        let selected = effect_generation(input, retained);
        let allowed = effect_generation(Some(7), 7);
        let zero = effect_generation(Some(0), 0);
        let stale = effect_generation(Some(7), 8);
        assert((selected matches Some(value) ==> value == retained && value > 0) && allowed == Some(7u64) && zero is None && stale is None); // checks workspace_effect_generation_rule as workspace-effect-generation with workspace_effect_target_client::runtime_generation_must_be_the_retained_positive_value in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }

    pub fn an_effect_needs_generation_boot_and_home() {
        proof { reveal_strlit("boot"); reveal_strlit(""); }
        let ready = effect_runtime(Some(7), 7, Some("boot"), Some(5u64));
        let no_boot = effect_runtime(Some(7), 7, None, Some(5u64));
        let empty_boot = effect_runtime(Some(7), 7, Some(""), Some(5u64));
        let no_home = effect_runtime(Some(7), 7, Some("boot"), None::<u64>);
        let stale = effect_runtime(Some(6), 7, Some("boot"), Some(5u64));
        assert("boot"@.len() == 4 && ""@.len() == 0);
        assert((ready matches Some(pinned) && pinned.generation == 7 && pinned.boot == "boot" && pinned.home == 5) && no_boot is None && empty_boot is None && no_home is None && stale is None); // checks workspace_effect_runtime_rule as workspace-effect-runtime with workspace_effect_target_client::an_effect_needs_generation_boot_and_home in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }

    pub fn only_executing_before_the_deadline_sets_a_first_pin() {
        let executing = effect_pin_window(OpExecPhase::Executing);
        let rollback = effect_pin_window(OpExecPhase::FencingRollback);
        assert(pin_accepted(executing, None, 1int, 6, 7) && !pin_accepted(executing, None, 1int, 7, 7) && pin_accepted(executing, Some(1int), 1int, 9, 7) && !pin_accepted(executing, Some(2int), 1int, 6, 7) && !pin_accepted(rollback, None, 1int, 6, 7) && pin_accepted(rollback, Some(1int), 1int, 9, 7)); // checks workspace_effect_window_rule as workspace-effect-window with workspace_effect_target_client::only_executing_before_the_deadline_sets_a_first_pin in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }
}
