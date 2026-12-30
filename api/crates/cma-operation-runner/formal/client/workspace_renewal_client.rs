use cma_operation_runner::workspace::renewal::{
    ordinary_renewal_live, plan_memory_workspace_renewal, workspace_renewal_ms,
};

verus! {

pub fn check_ordinary_renewal_live() {
    let equal = ordinary_renewal_live(
        OrdinaryCustody { holder: "member", fence: 7, expiry: "11" },
        OrdinaryCustody { holder: "member", fence: 7, expiry: "10" },
        "10",
    );
    assert(!equal); // checks ordinary_renewal_live_result with check_ordinary_renewal_live in workspace_renewal::ordinary_renewal_fences_the_holder_and_excludes_expiry_equality
    let live = ordinary_renewal_live(
        OrdinaryCustody { holder: "member", fence: 7, expiry: "11" },
        OrdinaryCustody { holder: "member", fence: 7, expiry: "10" },
        "09",
    );
    assert(live);
}

pub fn check_memory_workspace_renewal(incumbent: &ActiveOpLease)
    requires lease_facts(incumbent).1 is CreateWorkspace,
        lease_facts(incumbent).4 == "member"@,
        lease_facts(incumbent).5 == 6_000,
{
    let legacy = plan_memory_workspace_renewal(None, None, "member", 1_001);
    assert(legacy is Ordinary); // checks memory_workspace_renewal_result with check_memory_workspace_renewal in workspace_renewal::numbered_renewal_keeps_the_exact_incumbent_and_requires_both_facts
    let eligible = plan_memory_workspace_renewal(
        Some(MajorOpKind::CreateWorkspace), Some(incumbent), "member", 1_001,
    );
    assert(eligible is Paired);
    let ghost renewed = lease_facts(&eligible->Paired_0);
    assert(renewed.5 == 6_001 && renewed.2 == lease_facts(incumbent).2
        && renewed.3 == lease_facts(incumbent).3 && renewed.6 == lease_facts(incumbent).6);
    let mismatched = plan_memory_workspace_renewal(
        Some(MajorOpKind::RemoveWorkspace), Some(incumbent), "member", 1_001,
    );
    assert(mismatched is Refused);
    let expired = plan_memory_workspace_renewal(
        Some(MajorOpKind::CreateWorkspace), Some(incumbent), "member", 6_000,
    );
    assert(expired is Refused);
}

pub fn check_workspace_renewal_ms() {
    let last = workspace_renewal_ms(Some(9_223_372_036_854_775u64));
    assert(last == Some(9_223_372_036_854_775_000i64)); // checks workspace_renewal_ms_result with check_workspace_renewal_ms in workspace_renewal::parsed_seconds_conversion_is_exact_and_total
    let overflow = workspace_renewal_ms(Some(9_223_372_036_854_776u64));
    assert(overflow is None);
    let unreadable = workspace_renewal_ms(None);
    assert(unreadable is None);
}

}
