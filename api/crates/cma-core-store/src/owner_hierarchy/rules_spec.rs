verus! {

pub open spec fn page_conditions_rule(
    status: Option<&str>, exclude_retired: bool, cursor: Option<&str>, conditions: PageConditions<'_>,
) -> bool {
    &&& conditions.status == status
    &&& (conditions.skips_retired <==> exclude_retired)
    &&& conditions.after == cursor
}

pub open spec fn inventory_policy_rule(
    policies: usize, first: Option<PolicyOwner>, refusal: Option<PolicyRefusal>,
) -> bool {
    &&& (refusal == Some(PolicyRefusal::Duplicate) <==> policies >= 2)
    &&& (refusal is None <==> policies <= 1 && (first is None || first == Some(PolicyOwner::Person)))
    &&& (policies <= 1 && first == Some(PolicyOwner::Malformed) ==> refusal == Some(PolicyRefusal::Malformed))
    &&& (policies <= 1 && first == Some(PolicyOwner::Unreadable) ==> refusal == Some(PolicyRefusal::Unreadable))
    &&& (policies <= 1 && first == Some(PolicyOwner::Organization) ==> refusal == Some(PolicyRefusal::Organization))
}

pub open spec fn owner_archive_identity_rule(
    completed: ArchiveIdentity<'_>, downloaded: ArchiveIdentity<'_>, matches: bool,
) -> bool {
    matches <==> (downloaded.object_reference@, downloaded.sha256@) == (completed.object_reference@, completed.sha256@)
}

}
