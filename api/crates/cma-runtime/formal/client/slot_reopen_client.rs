use cma_runtime::agent_slot_rules::{slot_in, worktree_in, HeldSlot, SlotRefusal};
use cma_runtime::slot_reopen_rules::{
    dormant_reopen_usage, foreign_prefix, foreign_slot, foreign_worktree, prepare_reopen_writer,
    publish_reopen_writer, reopen_admission, reopen_paths_match, reopen_write_confirmed,
    retained_reopen_matches, same_reopen_writer, DormantClaim, PrepareWriter, ReopenPaths,
    ReopenWriter,
};
use vstd::prelude::*;

verus! {

pub fn readback_requires_the_exact_boot_and_operation() {
    let expected = ReopenWriter { boot: "boot", operation: "current" };
    let old_operation = ReopenWriter { boot: "boot", operation: "previous" };
    let old_boot = ReopenWriter { boot: "old", operation: "current" };
    let matches = same_reopen_writer(expected, expected);
    let different_operation = same_reopen_writer(old_operation, expected);
    let different_boot = same_reopen_writer(old_boot, expected);
    assert(matches && !different_operation && !different_boot); // checks same_reopen_writer_rule as slot-reopen-writer-identity with slot_reopen::readback_requires_the_exact_boot_and_operation in slot_reopen_boundary::writer_contract
}

pub fn preparation_requires_preclaims_to_match_and_returns_the_observed_boot() {
    let expected = ReopenWriter { boot: "now", operation: "open" };
    let observed = ReopenWriter { boot: "earlier", operation: "open" };
    let preclaimed = prepare_reopen_writer(Some(observed), expected, true);
    let absent = prepare_reopen_writer(None, expected, false);
    let verify = prepare_reopen_writer(Some(observed), expected, false);
    assert(preclaimed is Refuse && absent is Unclaimed); // checks prepare_writer_rule as slot-reopen-writer-prepare with slot_reopen::preparation_requires_preclaims_to_match_and_returns_the_observed_boot in slot_reopen_boundary::writer_contract
    assert(verify matches PrepareWriter::CheckPriorBoot(boot) && boot@ == "earlier"@);
}

pub fn publication_requires_a_claim_match_or_writes_an_absent_claim() {
    let expected = ReopenWriter { boot: "now", operation: "open" };
    let occupied = ReopenWriter { boot: "now", operation: "other" };
    let reuse = publish_reopen_writer(Some(expected), expected, true, Some("thread"), "thread");
    let record = publish_reopen_writer(None, expected, false, Some("thread"), "thread");
    let wrong_writer =
        publish_reopen_writer(Some(occupied), expected, false, Some("thread"), "thread");
    let absent_claim = publish_reopen_writer(None, expected, true, Some("thread"), "thread");
    let wrong_thread = publish_reopen_writer(Some(expected), expected, true, Some("old"), "thread");
    assert(reuse is Reuse && record is Record); // checks publish_writer_rule as slot-reopen-writer-publish with slot_reopen::publication_requires_a_claim_match_or_writes_an_absent_claim in slot_reopen_boundary::writer_contract
    assert(wrong_writer is Refuse && absent_claim is Refuse && wrong_thread is Refuse);
}

pub fn retained_identity_requires_both_paths_and_the_current_conversation() {
    let exact = reopen_paths_match(
        ReopenPaths { home: "/a", worktree: "/b" },
        ReopenPaths { home: "/a", worktree: "/b" },
    );
    let foreign = reopen_paths_match(
        ReopenPaths { home: "/a", worktree: "/b" },
        ReopenPaths { home: "/a", worktree: "/c" },
    );
    assert(exact && !foreign); // checks reopen_paths_rule as slot-reopen-paths with slot_reopen::retained_identity_requires_both_paths_and_the_current_conversation in slot_reopen_boundary::identity_contract
    let matched = retained_reopen_matches::<u8>(
        ReopenPaths { home: "/a", worktree: "/b" },
        ReopenPaths { home: "/a", worktree: "/b" },
        None, Some("thread"), "thread",
    );
    let adopting = retained_reopen_matches(
        ReopenPaths { home: "/a", worktree: "/b" },
        ReopenPaths { home: "/a", worktree: "/b" },
        Some(0u8), Some("thread"), "thread",
    );
    assert(matched && !adopting); // checks retained_reopen_rule as slot-reopen-retained with slot_reopen::retained_identity_requires_both_paths_and_the_current_conversation in slot_reopen_boundary::identity_contract
}

pub fn same_operation_is_excluded_and_worktree_refusal_precedes_capacity() {
    let live: &[HeldSlot] = &[];
    let dormant: &[DormantClaim] = &[
        DormantClaim { slot: HeldSlot { id: "slot-a", worktree: "/a" }, operation: "batch" },
    ];
    reveal_with_fuel(foreign_prefix, 2);
    assert(foreign_prefix(dormant@, "batch", 1) == 0);
    assert(foreign_prefix(dormant@, "other", 1) == 1);
    assert(!foreign_slot(&dormant@[0], "batch", "slot-a"));
    assert(!foreign_worktree(&dormant@[0], "batch", "/a"));
    assert(foreign_slot(&dormant@[0], "other", "slot-a"));
    assert(foreign_worktree(&dormant@[0], "other", "/a"));
    let shared = dormant_reopen_usage(dormant, "batch", "slot-a", "/a");
    let unrelated = dormant_reopen_usage(dormant, "other", "slot-a", "/a");
    assert(shared.count == 0 && unrelated.count == 1); // checks reopen_usage_rule as slot-reopen-usage with slot_reopen::same_operation_is_excluded_and_worktree_refusal_precedes_capacity in slot_reopen_boundary::admission_contract
    assert(!shared.slot_held && !shared.worktree_held && unrelated.slot_held && unrelated.worktree_held);
    assert(!slot_in(live@, "slot-a") && !slot_in(live@, "slot-b"));
    assert(!worktree_in(live@, "/a", None) && !worktree_in(live@, "/b", None));
    assert(!foreign_slot(&dormant@[0], "other", "slot-b"));
    assert(!foreign_worktree(&dormant@[0], "other", "/b"));
    let reopened = reopen_admission(live, dormant, "batch", "slot-a", "/a", 1);
    let held_slot = reopen_admission(live, dormant, "other", "slot-a", "/a", 1);
    let held_worktree = reopen_admission(live, dormant, "other", "slot-b", "/a", 1);
    let full = reopen_admission(live, dormant, "other", "slot-b", "/b", 1);
    assert(reopened is None && held_slot == Some(SlotRefusal::AlreadyOpen) && held_worktree == Some(SlotRefusal::WorktreeOwned) && full == Some(SlotRefusal::CapacityReached)); // checks reopen_admission_rule as slot-reopen-admission with slot_reopen::same_operation_is_excluded_and_worktree_refusal_precedes_capacity in slot_reopen_boundary::admission_contract
}

pub fn only_a_required_missing_write_blocks_publication() {
    let reused = reopen_write_confirmed(false, false);
    let failed_write = reopen_write_confirmed(true, false);
    let successful_write = reopen_write_confirmed(true, true);
    assert(reused && !failed_write && successful_write); // checks reopen_write_rule as slot-reopen-write with slot_reopen::only_a_required_missing_write_blocks_publication in slot_reopen_boundary::writer_contract
}

}
