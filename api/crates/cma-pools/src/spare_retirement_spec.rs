use vstd::string::StringSliceAdditionalSpecFns;
verus! {

/// What the two stored records and the lease of a spare must show before it goes.
pub open spec fn spare_has_ended(spare: &StoredSpare<'_>, at: &str) -> bool {
    &&& spare.state matches Some(state) && state@ == "ready"@
    &&& !spare.owned
    &&& spare.payload_state matches Some(state) && state@ == "ready"@
    &&& spare.revision is Some && spare.payload_revision == spare.revision
    &&& spare.lease_is_time
    &&& spare.lease_until matches Some(until)
        && !crate::text_order::text_before(at.spec_bytes(), until.spec_bytes())
}

pub open spec fn retirable_spare_rule(spare: &StoredSpare<'_>, at: &str, result: Option<i64>) -> bool {
    &&& (result is Some) <==> spare_has_ended(spare, at)
    &&& result is Some ==> result == spare.revision
}

pub open spec fn spare_may_go(spare: &StoredSpare<'_>, at: &str) -> bool {
    spare.id is Some && spare_has_ended(spare, at)
}

pub open spec fn goes_from_its_row(
    spares: Seq<StoredSpare<'_>>, kept: int, at: &str, spare: RetiringSpare<'_>,
) -> bool {
    &&& kept <= spare.position as int && (spare.position as int) < spares.len()
    &&& spare_may_go(&spares[spare.position as int], at)
    &&& spares[spare.position as int].id == Some(spare.id)
    &&& spares[spare.position as int].revision == Some(spare.revision)
}

pub open spec fn names_row(chosen: Seq<RetiringSpare<'_>>, row: int) -> bool {
    exists |place: int| 0 <= place < chosen.len() && (#[trigger] chosen[place]).position as int == row
}

pub open spec fn retiring_spares_rule(
    spares: Seq<StoredSpare<'_>>, kept: int, at: &str, chosen: Seq<RetiringSpare<'_>>,
) -> bool {
    &&& forall |place: int| 0 <= place < chosen.len() ==> goes_from_its_row(spares, kept, at, #[trigger] chosen[place])
    &&& forall |left: int, right: int| 0 <= left < right < chosen.len()
        ==> (#[trigger] chosen[left]).position > (#[trigger] chosen[right]).position
    &&& forall |row: int| #![trigger spares[row]] kept <= row < spares.len() && spare_may_go(&spares[row], at)
        ==> names_row(chosen, row)
}

pub open spec fn lost_spare_write(conflict: Option<&str>) -> bool {
    conflict matches Some(reason) && reason@ == "surplus_cas_lost"@
}

pub open spec fn recount_spares_rule(attempt: usize, conflict: Option<&str>, result: bool) -> bool {
    result <==> lost_spare_write(conflict) && (attempt as int) + 1 < 8
}

}
