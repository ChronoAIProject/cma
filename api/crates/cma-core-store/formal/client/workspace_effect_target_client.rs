use cma_core_store::workspace_effect_target::rules::*;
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

    pub fn rollback_only_reuses_the_existing_pin() {
        let executing = effect_pin_window(true);
        let rollback = effect_pin_window(false);
        assert(executing is BeforeDeadlineOrAlreadyPinned && rollback is AlreadyPinned); // checks workspace_effect_window_rule as workspace-effect-window with workspace_effect_target_client::rollback_only_reuses_the_existing_pin in workspace_effect_target::effect_target_keeps_the_exact_parent_runtime_and_window
    }
}
