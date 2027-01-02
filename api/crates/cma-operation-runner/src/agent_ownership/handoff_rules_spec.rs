verus! {

pub open spec fn drain_handoff_result(contained: bool, draining: bool, admitted: bool) -> bool {
    admitted <==> !contained && draining
}

pub open spec fn finished_cleanup_result(settlement: Option<Settlement>, forgotten: bool, finished: bool) -> bool {
    finished <==> settlement is Some || forgotten
}

pub open spec fn ended_pacing_result(owns_slot: Option<bool>, ends: bool) -> bool {
    ends <==> owns_slot == Some(true)
}

pub open spec fn legacy_slot_result(slot: Option<(bool, bool)>, change: LegacySlotChange) -> bool {
    &&& (change is Keep <==> !(slot matches Some(found) && found.0))
    &&& (change is ClearAuthority <==> slot == Some((true, true)))
}

pub open spec fn checked_holds_result(held: usize, serving: bool, checked: bool) -> bool {
    checked <==> held > 0 && serving
}

pub open spec fn lifted_hold_result(held: bool, current: bool, replaced: bool, lifted: bool) -> bool {
    lifted <==> held && current && replaced
}

pub open spec fn deferred_cleanup_result(before: bool, after: bool, deferred: bool) -> bool {
    deferred <==> before && after
}

pub open spec fn held_owner_result(observed: Option<(bool, bool)>, held: HeldOwner) -> bool {
    &&& (held is Absent <==> observed is None)
    &&& (held is Reuse <==> (observed matches Some(owner) && owner.0))
    &&& (held is Replace <==> observed == Some((false, true)))
}

pub open spec fn unconfirmed_retirement_result(
    contained: bool, retiring: bool, cancelled: bool, holds: bool,
) -> bool {
    holds <==> !contained && retiring && !cancelled
}

}
