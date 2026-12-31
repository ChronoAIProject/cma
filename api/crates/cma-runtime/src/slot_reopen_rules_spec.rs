verus! {

use crate::agent_slot_rules::{slot_in, worktree_in};

pub open spec fn exact_writer(left: ReopenWriter<'_>, right: ReopenWriter<'_>) -> bool {
    (left.boot@, left.operation@) == (right.boot@, right.operation@)
}

pub open spec fn same_reopen_writer_rule(left: ReopenWriter<'_>, right: ReopenWriter<'_>, result: bool) -> bool {
    result <==> exact_writer(left, right)
}

pub open spec fn prepare_writer_rule(
    observed: Option<ReopenWriter<'_>>,
    expected: ReopenWriter<'_>,
    preclaimed: bool,
    result: PrepareWriter<'_>,
) -> bool {
    let matches_claim = observed matches Some(writer) && exact_writer(writer, expected);
    &&& result is Reuse <==> matches_claim
    &&& result is Refuse <==> preclaimed && !matches_claim
    &&& result is Unclaimed <==> !preclaimed && observed is None
    &&& result matches PrepareWriter::CheckPriorBoot(boot) ==> observed matches Some(writer) && boot@ == writer.boot@
}

pub open spec fn publish_writer_rule(
    observed: Option<ReopenWriter<'_>>,
    expected: ReopenWriter<'_>,
    claimed: bool,
    conversation: Option<&str>,
    requested: &str,
    result: PublishWriter,
) -> bool {
    let admitted = conversation matches Some(id) && id@ == requested@;
    &&& result is Reuse <==> admitted && (observed matches Some(writer) && exact_writer(writer, expected))
    &&& result is Record <==> admitted && observed is None && !claimed
}

pub open spec fn reopen_paths_rule(retained: ReopenPaths<'_>, requested: ReopenPaths<'_>, result: bool) -> bool {
    result <==> (retained.home@, retained.worktree@) == (requested.home@, requested.worktree@)
}

pub open spec fn retained_reopen_rule<T>(
    retained: ReopenPaths<'_>, requested: ReopenPaths<'_>, adoption: &Option<T>,
    conversation: Option<&str>, requested_id: &str, result: bool,
) -> bool {
    result <==> (retained.home@, retained.worktree@) == (requested.home@, requested.worktree@)
        && adoption is None
        && (conversation matches Some(id) && id@ == requested_id@)
}

pub open spec fn foreign_slot(claim: &DormantClaim<'_>, operation: &str, slot: &str) -> bool {
    claim.operation@ != operation@ && claim.slot.id@ == slot@
}

pub open spec fn foreign_worktree(claim: &DormantClaim<'_>, operation: &str, worktree: &str) -> bool {
    claim.operation@ != operation@ && claim.slot.worktree@ == worktree@
}

pub open spec fn foreign_prefix(slots: Seq<DormantClaim<'_>>, operation: &str, end: nat) -> nat
    decreases end,
{
    if end == 0 {
        0
    } else {
        foreign_prefix(slots, operation, (end - 1) as nat)
        + if slots[end as int - 1].operation@ == operation@ { 0nat } else { 1nat }
    }
}

pub open spec fn reopen_usage_rule(
    slots: Seq<DormantClaim<'_>>, operation: &str, slot: &str, worktree: &str, result: DormantUsage,
) -> bool {
    &&& result.count as nat == foreign_prefix(slots, operation, slots.len())
    &&& result.slot_held == (exists |i: int| 0 <= i < slots.len() && #[trigger] foreign_slot(&slots[i], operation, slot))
    &&& result.worktree_held == (exists |i: int| 0 <= i < slots.len() && #[trigger] foreign_worktree(&slots[i], operation, worktree))
}

pub open spec fn reopen_admission_rule(
    live: Seq<HeldSlot<'_>>, dormant: Seq<DormantClaim<'_>>, operation: &str, slot: &str,
    worktree: &str, limit: usize, result: Option<SlotRefusal>,
) -> bool {
    let taken = slot_in(live, slot)
        || (exists |i: int| 0 <= i < dormant.len() && #[trigger] foreign_slot(&dormant[i], operation, slot));
    let occupied = worktree_in(live, worktree, None)
        || (exists |i: int| 0 <= i < dormant.len() && #[trigger] foreign_worktree(&dormant[i], operation, worktree));
    let full = live.len() + foreign_prefix(dormant, operation, dormant.len()) >= limit;
    &&& result == Some(SlotRefusal::AlreadyOpen) <==> taken
    &&& result == Some(SlotRefusal::WorktreeOwned) <==> !taken && occupied
    &&& result == Some(SlotRefusal::CapacityReached) <==> !taken && !occupied && full
    &&& result is None <==> !taken && !occupied && !full
}

pub open spec fn reopen_write_rule(required: bool, written: bool, result: bool) -> bool {
    result <==> (required ==> written)
}

}
