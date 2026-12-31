use cma_sandbox_ops::lifecycle_guidance_admission::{instruction_update, InstructionUpdate};
use cma_sandbox_ops::lifecycle_guidance_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_guidance_version_rule(v4: bool, v5: bool, v6: bool, v7: bool, v8: bool, v9: bool) {
    let latest = guidance_version(v4, v5, v6, v7, v8, v9);
    assert(latest is V3 ==> !(v4 || v5 || v6 || v7 || v8 || v9));
    let ordinary = guidance_version(false, false, false, false, false, false);
    assert(ordinary is V3);
    let priority = guidance_version(false, false, false, false, true, true);
    assert(priority is V9); // checks guidance_version_rule with lifecycle_guidance_client::check_guidance_version_rule in lifecycle_guidance::guidance_version_rule
}
pub fn check_guidance_prepared_aligned_rule(aligned: bool, public_reads: bool) {
    let current = guidance_prepared_aligned(aligned, public_reads);
    assert(current ==> aligned || public_reads);
    let legacy = guidance_prepared_aligned(false, false);
    assert(!legacy);
    let public_access = guidance_prepared_aligned(false, true);
    assert(public_access); // checks guidance_prepared_aligned_rule with lifecycle_guidance_client::check_guidance_prepared_aligned_rule in lifecycle_guidance::guidance_prepared_aligned_rule
}
pub fn check_guidance_revision_rule() {
    let none = &[(false, 5u32)];
    let invalid = guidance_revision(none);
    assert(invalid.is_none());
    let ordered = &[(true, 5u32), (true, 12u32)];
    let first = guidance_revision(ordered);
    assert(first == Some(5u32)); // checks guidance_revision_rule with lifecycle_guidance_client::check_guidance_revision_rule in lifecycle_guidance::guidance_revision_rule
}
pub fn check_guidance_owner_suffix_rule(exact: bool, separated: Option<&str>) {
    let owner = guidance_owner_suffix(exact, separated);
    assert(!exact ==> owner == separated);
    let foreign = guidance_owner_suffix(false, None);
    assert(foreign.is_none());
    let exact = guidance_owner_suffix(true, None);
    assert(exact.is_some() && exact.unwrap()@ == ""@); // checks guidance_owner_suffix_rule with lifecycle_guidance_client::check_guidance_owner_suffix_rule in lifecycle_guidance::guidance_owner_suffix_rule
}
pub fn check_guidance_composition_rule(managed: bool, owner_empty: bool) {
    let choice = guidance_composition(managed, owner_empty);
    assert(choice is ManagedAndOwner ==> managed && !owner_empty);
    let foreign = guidance_composition(false, false);
    assert(foreign is OwnerOnly);
    let both = guidance_composition(true, false);
    assert(both is ManagedAndOwner); // checks guidance_composition_rule with lifecycle_guidance_client::check_guidance_composition_rule in lifecycle_guidance::guidance_composition_rule
}
pub fn check_guidance_authority_rule(pinned: Option<&str>, generation: u64, current: Option<&str>, profile: Option<&str>, baseline: &str) {
    let choice = guidance_authority(pinned, generation, current, profile, baseline);
    assert(pinned.is_some() ==> choice == pinned);
    let captured = guidance_authority(Some("captured"), 1, Some("live"), None, "base");
    assert(captured.is_some() && captured.unwrap()@ == "captured"@);
    let no_guidance = guidance_authority(None, 0, None, None, "base");
    assert(no_guidance.is_none());
    let committed = guidance_authority(None, 1, Some("live"), None, "base");
    assert(committed.is_some() && committed.unwrap()@ == "base"@); // checks guidance_authority_rule with lifecycle_guidance_client::check_guidance_authority_rule in lifecycle_guidance::guidance_authority_rule
}
pub fn check_guidance_pinned_rule(recognized: bool, baseline: bool) {
    let eligible = guidance_pinned(recognized, baseline);
    assert(eligible ==> recognized && !baseline);
    let exact = guidance_pinned(true, false);
    assert(exact);
    let base = guidance_pinned(true, true);
    assert(!base); // checks guidance_pinned_rule with lifecycle_guidance_client::check_guidance_pinned_rule in lifecycle_guidance::guidance_pinned_rule
}
pub fn check_guidance_prepared_prompt_rule(empty: bool, v1: bool, v2: bool, recognized: bool) {
    let allowed = guidance_prepared_prompt(empty, v1, v2, recognized);
    assert(allowed ==> empty || v1 || v2 || recognized);
    let foreign = guidance_prepared_prompt(false, false, false, false);
    assert(!foreign);
    let legacy = guidance_prepared_prompt(false, false, true, false);
    assert(legacy); // checks guidance_prepared_prompt_rule with lifecycle_guidance_client::check_guidance_prepared_prompt_rule in lifecycle_guidance::guidance_prepared_prompt_rule
}
pub fn check_guidance_instruction_update_rule<T>(instructions: Option<&str>, previous: Option<T>) {
    let updated = instruction_update(instructions, previous);
    let absent = instruction_update(None, Some(3u8));
    let present_empty = instruction_update(Some(""), Some(7u8));
    let create = instruction_update(Some("managed"), None::<u8>);
    assert(absent == InstructionUpdate::Keep(Some(3u8)) && present_empty == InstructionUpdate::Existing("", 7u8) && create == InstructionUpdate::New("managed")); // checks guidance_instruction_update_rule with lifecycle_guidance_client::check_guidance_instruction_update_rule in lifecycle_guidance::profile_update_distinguishes_absence_and_empty_guidance
    match updated {
        InstructionUpdate::Keep(original) => assert(instructions is None && original == previous),
        InstructionUpdate::Existing(managed, original) => assert(instructions == Some(managed) && previous == Some(original)),
        InstructionUpdate::New(managed) => assert(instructions == Some(managed) && previous is None),
    }
}
}
