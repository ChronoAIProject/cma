use cma_runtime::agent_slot_rules::{
    admit_durable_open, agent_contains_nul, dormant_count, fits_agent_capacity, holds_agent_slot,
    holds_agent_worktree, prior_writer_preflight, requires_prior_writer_clear,
    retained_conversation_matches, retained_launch_matches, same_slot, slot_admission, slot_home,
    slot_worktree, valid_agent_command, DurableIdentity, HeldSlot, SlotResourceIdentity,
    SlotRefusal, occupied_prefix, slot_in, worktree_held, worktree_in, agent_nul_rule,
};
use cma_runtime::filesystem_rules::PathPart;
use vstd::prelude::*;

verus! {

pub fn admission_checks_exact_slot_and_worktree_in_refusal_order() {
    let live: &[HeldSlot] = &[HeldSlot { id: "serving", worktree: "/work/current" }];
    let dormant: &[HeldSlot] = &[HeldSlot { id: "paused", worktree: "/work/other" }];
    let found = holds_agent_slot(live, "serving", None);
    let absent = holds_agent_slot(live, "other", None);
    assert(found && !absent); // checks held_slot_rule as slot-admission-held with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
    let excluded = same_slot(Some("paused"), "paused");
    let not_excluded = same_slot(Some("other"), "paused");
    assert(excluded && !not_excluded); // checks same_slot_rule as slot-admission-exclusion with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
    let requested = "/work/other";
    let reopening = Some("paused");
    assert(worktree_held(&dormant@[0], requested, None));
    assert forall |i: int| 0 <= i < dormant.len() implies !(#[trigger] worktree_held(&dormant@[i], requested, reopening)) by {
        assert(i == 0);
    }
    let owns = holds_agent_worktree(dormant, requested, None);
    let free = holds_agent_worktree(dormant, requested, reopening);
    assert(owns && !free); // checks held_worktree_rule as slot-admission-worktree with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
    reveal_with_fuel(occupied_prefix, 2);
    let used = dormant_count(dormant, None);
    let reserved = dormant_count(dormant, Some("paused"));
    assert(used == 1 && reserved == 0); // checks dormant_count_rule as slot-admission-dormant-count with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
    let space = fits_agent_capacity(14, 1, 16);
    let full = fits_agent_capacity(15, 1, 16);
    assert(space && !full); // checks occupancy_rule as slot-admission-capacity with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
    assert(slot_in(live@, "serving"));
    assert(!slot_in(live@, "new") && !slot_in(dormant@, "new") && !slot_in(live@, "paused"));
    assert(worktree_held(&live@[0], "/work/current", None));
    assert(worktree_in(live@, "/work/current", None));
    assert(!worktree_held(&live@[0], "/work/other", None));
    assert(!worktree_in(live@, "/work/other", None));
    assert(!worktree_in(dormant@, requested, reopening));
    assert(occupied_prefix(dormant@, None, 1) == 1);
    assert(occupied_prefix(dormant@, reopening, 1) == 0);
    let already_open = slot_admission(live, dormant, "serving", "/work/current", None, 2);
    let at_capacity = slot_admission(live, dormant, "new", "/work/current", None, 2);
    let claimed = slot_admission(live, dormant, "new", "/work/current", None, 3);
    let reopen = slot_admission(live, dormant, "paused", "/work/other", Some("paused"), 2);
    assert(already_open == Some(SlotRefusal::AlreadyOpen) && at_capacity == Some(SlotRefusal::CapacityReached) && claimed == Some(SlotRefusal::WorktreeOwned) && reopen is None); // checks slot_admission_rule as slot-admission-precedence with agent_slot::admission_checks_exact_slot_and_worktree_in_refusal_order in agent_slot_boundary::agent_slot_admission_contract
}

pub fn launch_inputs_preserve_the_existing_byte_and_path_boundaries() {
    let bad_bytes: &[u8] = &[104, 0, 116];
    let good_bytes: &[u8] = &[104, 116];
    assert(bad_bytes@[1] == 0u8);
    assert forall |i: int| 0 <= i < good_bytes.len() implies #[trigger] good_bytes@[i] != 0 by {
        assert(i == 0 || i == 1);
    }
    let bad = agent_contains_nul(bad_bytes);
    let good = agent_contains_nul(good_bytes);
    assert(bad && !good); // checks agent_nul_rule as slot-admission-nul with agent_slot::launch_inputs_preserve_the_existing_byte_and_path_boundaries in agent_slot_boundary::agent_slot_path_contract
    let bad_arg: &[u8] = &[0];
    let invalid_args: &[&[u8]] = &[bad_arg];
    let valid_args: &[&[u8]] = &[];
    let program: &[u8] = &[112];
    assert forall |i: int| 0 <= i < program.len() implies #[trigger] program@[i] != 0 by {
        assert(i == 0);
    }
    assert(agent_nul_rule(bad_arg@, true));
    assert(agent_nul_rule(invalid_args@[0]@, true));
    let refused = valid_agent_command(program, invalid_args);
    let admitted = valid_agent_command(program, valid_args);
    assert(!refused && admitted); // checks agent_command_rule as slot-admission-command with agent_slot::launch_inputs_preserve_the_existing_byte_and_path_boundaries in agent_slot_boundary::agent_slot_path_contract
    let home: &[PathPart] = &[PathPart::Root];
    let different_home: &[PathPart] = &[];
    assert(cma_runtime::filesystem_rules::path_part_matches(home@[0], home@[0]));
    assert(cma_runtime::filesystem_rules::path_window(home@, 0, home@, 0, 1));
    let exact = slot_home(home, home, true);
    let different = slot_home(different_home, home, true);
    assert(exact is CheckDirectory && different is Refuse); // checks slot_home_rule as slot-admission-home with agent_slot::launch_inputs_preserve_the_existing_byte_and_path_boundaries in agent_slot_boundary::agent_slot_path_contract
    let staged = slot_worktree(Some(6u8), false);
    let missing = slot_worktree::<u8>(None, false);
    assert(staged is Proceed && missing is Refuse); // checks worktree_path_rule as slot-admission-parsed-worktree with agent_slot::launch_inputs_preserve_the_existing_byte_and_path_boundaries in agent_slot_boundary::agent_slot_path_contract
    let occupied = admit_durable_open(DurableIdentity::Slot, true);
    let allowed = admit_durable_open(DurableIdentity::Worktree, false);
    assert((occupied matches Err((code, detail)) && code@ == "agent_already_open"@ && detail@ == "agent slot has a durable open without a completed close"@) && allowed is Ok); // checks durable_open_rule as slot-admission-durable with agent_slot::launch_inputs_preserve_the_existing_byte_and_path_boundaries in agent_slot_boundary::agent_slot_path_contract
}

pub fn recover_only_the_retained_slot_and_prior_writer() {
    let prior = requires_prior_writer_clear(Some("prior"), "current");
    let current = requires_prior_writer_clear(Some("current"), "current");
    assert(prior && !current); // checks prior_writer_rule as slot-admission-prior-boot with agent_slot::recover_only_the_retained_slot_and_prior_writer in agent_slot_boundary::agent_slot_recovery_contract
    let check = prior_writer_preflight(2, false);
    let skip = prior_writer_preflight(0, false);
    let publish = prior_writer_preflight(2, true);
    assert(check is RequireBoundary && skip is ReturnFaults && publish is Publish); // checks writer_preflight_rule as slot-admission-preflight with agent_slot::recover_only_the_retained_slot_and_prior_writer in agent_slot_boundary::agent_slot_recovery_contract
    let exact = retained_launch_matches(
        SlotResourceIdentity { id: "slot", home: "/home/slot", worktree: "/work/tree" },
        SlotResourceIdentity { id: "slot", home: "/home/slot", worktree: "/work/tree" },
    );
    let different = retained_launch_matches(
        SlotResourceIdentity { id: "slot", home: "/home/slot", worktree: "/work/tree" },
        SlotResourceIdentity { id: "other", home: "/home/slot", worktree: "/work/tree" },
    );
    assert(exact && !different); // checks retained_launch_rule as slot-admission-retained-resource with agent_slot::recover_only_the_retained_slot_and_prior_writer in agent_slot_boundary::agent_slot_recovery_contract
    let unchanged = retained_conversation_matches::<u8>(None, Some("conversation"), "conversation");
    let in_progress = retained_conversation_matches(Some(4u8), Some("conversation"), "conversation");
    assert(unchanged && !in_progress); // checks retained_conversation_rule as slot-admission-retained-conversation with agent_slot::recover_only_the_retained_slot_and_prior_writer in agent_slot_boundary::agent_slot_recovery_contract
}

}
