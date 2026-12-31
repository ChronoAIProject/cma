verus! {

pub open spec fn same_slot_spec(excluding: Option<&str>, id: &str) -> bool {
    excluding matches Some(slot) && slot@ == id@
}

pub open spec fn same_slot_rule(excluding: Option<&str>, id: &str, result: bool) -> bool {
    result <==> same_slot_spec(excluding, id)
}

pub open spec fn slot_in(slots: Seq<HeldSlot<'_>>, request: &str) -> bool {
    exists |i: int| 0 <= i < slots.len() && (#[trigger] slots[i]).id@ == request@
}

pub open spec fn held_slot_rule(slots: Seq<HeldSlot<'_>>, request: &str, excluding: Option<&str>, result: bool) -> bool {
    result <==> !same_slot_spec(excluding, request) && slot_in(slots, request)
}

pub open spec fn worktree_held(slot: &HeldSlot<'_>, request: &str, excluding: Option<&str>) -> bool {
    !same_slot_spec(excluding, slot.id) && slot.worktree@ == request@
}

pub open spec fn worktree_in(slots: Seq<HeldSlot<'_>>, request: &str, excluding: Option<&str>) -> bool {
    exists |i: int| 0 <= i < slots.len() && #[trigger] worktree_held(&slots[i], request, excluding)
}

pub open spec fn held_worktree_rule(slots: Seq<HeldSlot<'_>>, request: &str, excluding: Option<&str>, result: bool) -> bool {
    result <==> worktree_in(slots, request, excluding)
}

pub open spec fn occupied_prefix(slots: Seq<HeldSlot<'_>>, excluding: Option<&str>, end: nat) -> nat
    decreases end,
{
    if end == 0 {
        0
    } else {
        occupied_prefix(slots, excluding, (end - 1) as nat)
        + if same_slot_spec(excluding, slots[end as int - 1].id) { 0nat } else { 1nat }
    }
}

pub open spec fn dormant_count_rule(slots: Seq<HeldSlot<'_>>, excluding: Option<&str>, result: usize) -> bool {
    result as nat == occupied_prefix(slots, excluding, slots.len())
}

pub open spec fn occupancy_rule(live: usize, dormant: usize, limit: usize, result: bool) -> bool {
    result <==> (live as int) + dormant < limit
}

pub open spec fn slot_admission_rule(
    live: Seq<HeldSlot<'_>>, dormant: Seq<HeldSlot<'_>>, slot: &str,
    worktree: &str, excluding: Option<&str>, limit: usize, result: Option<SlotRefusal>,
) -> bool {
    let taken = slot_in(live, slot) || (!same_slot_spec(excluding, slot) && slot_in(dormant, slot));
    let full = live.len() + occupied_prefix(dormant, excluding, dormant.len()) >= limit;
    let worktree_taken = worktree_in(live, worktree, None) || worktree_in(dormant, worktree, excluding);
    &&& result == Some(SlotRefusal::AlreadyOpen) <==> taken
    &&& result == Some(SlotRefusal::CapacityReached) <==> !taken && full
    &&& result == Some(SlotRefusal::WorktreeOwned) <==> !taken && !full && worktree_taken
    &&& result is None <==> !taken && !full && !worktree_taken
}

pub open spec fn agent_nul_rule(bytes: Seq<u8>, result: bool) -> bool {
    result <==> exists |i: int| 0 <= i < bytes.len() && #[trigger] bytes[i] == 0
}

pub open spec fn agent_command_rule(program: Seq<u8>, args: Seq<&[u8]>, result: bool) -> bool {
    result <==> program.len() != 0 && !agent_nul_rule(program, true)
        && forall |i: int| 0 <= i < args.len() ==> !(#[trigger] agent_nul_rule(args[i]@, true))
}

pub open spec fn slot_home_rule(requested: Seq<PathPart<'_>>, expected: Seq<PathPart<'_>>, published: bool, result: PublishedPath) -> bool {
    let same = requested.len() == expected.len()
        && crate::filesystem_rules::path_window(requested, 0, expected, 0, requested.len() as int);
    &&& result is Refuse <==> !same
    &&& result is CheckDirectory <==> same && published
}

pub open spec fn worktree_path_rule<T>(parsed: &Option<T>, published: bool, result: PublishedPath) -> bool {
    &&& result is Refuse <==> parsed is None
    &&& result is CheckDirectory <==> parsed is Some && published
}

pub open spec fn durable_open_rule(identity: DurableIdentity, active: bool, result: Result<(), (&str, &str)>) -> bool {
    &&& result is Ok <==> !active
    &&& result matches Err((code, detail)) ==> match identity {
        DurableIdentity::Slot => code@ == "agent_already_open"@ && detail@ == "agent slot has a durable open without a completed close"@,
        DurableIdentity::Worktree => code@ == "worktree_agent_exists"@ && detail@ == "worktree already has a durable agent open"@,
    }
}

pub open spec fn prior_writer_rule(writer: Option<&str>, current: &str, result: bool) -> bool {
    result <==> (writer matches Some(boot) && boot@ != current@)
}

pub open spec fn writer_preflight_rule(count: usize, fresh_namespace: bool, result: WriterPreflight) -> bool {
    &&& result is ReturnFaults <==> count == 0
    &&& result is RequireBoundary <==> count > 0 && !fresh_namespace
}

pub open spec fn retained_launch_rule(record: &SlotResourceIdentity<'_>, request: &SlotResourceIdentity<'_>, result: bool) -> bool {
    result <==> seq![record.id@, record.home@, record.worktree@] == seq![request.id@, request.home@, request.worktree@]
}

pub open spec fn retained_conversation_rule<T>(adoption: &Option<T>, conversation: Option<&str>, requested: &str, result: bool) -> bool {
    result <==> adoption is None && same_slot_spec(conversation, requested)
}

}
