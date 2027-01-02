verus! {

pub open spec fn account_reference_first_subject_rule<'a>(
    observed: Seq<AttributedSubject<'a>>, found: Option<&'a str>,
) -> bool {
    match found {
        Some(subject) => exists|i: int| 0 <= i < observed.len()
            && (#[trigger] observed[i]).in_cohort && observed[i].subject@ == subject@
            && (forall|j: int| 0 <= j < i ==> !((#[trigger] observed[j]).in_cohort)),
        None => forall|i: int| 0 <= i < observed.len() ==> !((#[trigger] observed[i]).in_cohort),
    }
}

pub open spec fn scoped_expiry_prefix(slots: Seq<GateSlot>, end: nat) -> Seq<i64>
    decreases end,
{
    if end == 0 {
        Seq::empty()
    } else {
        let previous = scoped_expiry_prefix(slots, (end - 1) as nat);
        let next = slots[end - 1];
        if next.scoped { previous.push(next.expires_at) } else { previous }
    }
}

pub open spec fn account_reference_gate_slots_rule(slots: Seq<GateSlot>, now: i64, plan: GateSlots) -> bool {
    let live = exists|i: int| 0 <= i < slots.len() && (#[trigger] slots[i]).scoped && slots[i].expires_at > now;
    match plan {
        GateSlots::Wait => live,
        GateSlots::Remove(expired) => !live && expired@ == scoped_expiry_prefix(slots, slots.len()),
    }
}

pub open spec fn account_reference_gate_rollout_rule(
    was_enabled: bool, owners: usize, agents: usize, zero_rollout: bool, enabled: bool,
) -> bool {
    !enabled <==> (!was_enabled || (owners == 0 && agents == 0 && zero_rollout))
}

}
