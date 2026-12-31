verus! {

pub open spec fn tombstone_parent_rule(expected: &TombstoneParentFacts<'_>, observed: &TombstoneParentFacts<'_>, matches: bool) -> bool {
    matches <==> (
        (expected.owner@, expected.revision, expected.status@)
            == (observed.owner@, observed.revision, observed.status@)
        && observed.status@ != "retired"@
    )
}

pub open spec fn tombstone_home_rule(expected: &str, observed: &str, matches: bool) -> bool {
    matches <==> observed@ == expected@
}

pub open spec fn tombstone_control_rule(scalar: u32, control: bool) -> bool {
    control <==> (scalar <= 0x1f || 0x7f <= scalar <= 0x9f)
}

pub open spec fn tombstone_component_rule(component: &str, valid: bool) -> bool {
    valid <==> component@.len() > 0 && !set!["."@, ".."@].contains(component@)
}

}
