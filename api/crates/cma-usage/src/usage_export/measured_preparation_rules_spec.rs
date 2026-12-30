use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_input_identity_rule(
    actual: [&str; 3],
    expected: [&str; 3],
    result: bool,
) -> bool {
    result <==> actual@[0].spec_bytes() == expected@[0].spec_bytes()
        && actual@[1].spec_bytes() == expected@[1].spec_bytes()
        && actual@[2].spec_bytes() == expected@[2].spec_bytes()
}

pub open spec fn lifecycle_slice_rule(
    capture: Range, minute: Range, covered: u64, gap: bool, result: (Range, Option<&str>),
) -> bool {
    let (slice, hold) = result;
    &&& slice.from >= capture.from && slice.from >= minute.from
    &&& (slice.from == capture.from || slice.from == minute.from)
    &&& slice.to <= capture.to && slice.to <= minute.to
    &&& (slice.to == capture.to || slice.to == minute.to)
    &&& ((hold matches Some(reason) && reason@ == "lifecycle_gap"@)
        <==> gap || slice.from != covered)
    &&& (hold.is_none() <==> !gap && slice.from == covered)
}

pub open spec fn lifecycle_hold_rule(
    covered: u64, end: u64, prior: Option<&str>, result: Option<&str>,
) -> bool {
    &&& (covered == end ==> result == prior)
    &&& (covered != end ==> (result matches Some(reason) && reason@ == "lifecycle_incomplete"@))
}

pub open spec fn same_incarnation_text(left: Option<&str>, right: Option<&str>) -> bool {
    (left.is_none() && right.is_none())
    || (left matches Some(a) && right matches Some(b) && a.spec_bytes() == b.spec_bytes())
}

pub open spec fn incarnation_text_rule(left: Option<&str>, right: Option<&str>, equal: bool) -> bool {
    equal <==> same_incarnation_text(left, right)
}

pub open spec fn same_incarnation(left: Incarnation<'_>, right: Incarnation<'_>) -> bool {
    &&& same_incarnation_text(left.id, right.id)
    &&& match (left.generation, right.generation) {
        (Generation::Runtime(a), Generation::Runtime(b)) => a == b,
        (Generation::Home(a), Generation::Home(b)) => same_incarnation_text(a, b),
        _ => false,
    }
}

pub open spec fn incarnation_rule(left: Incarnation<'_>, right: Incarnation<'_>, equal: bool) -> bool {
    equal <==> same_incarnation(left, right)
}

pub open spec fn incarnation_update_rule(
    current: Incarnation<'_>, incoming: Incarnation<'_>, update: IncarnationUpdate,
) -> bool {
    &&& (update.replace <==> current.id.is_none() || same_incarnation(current, incoming))
    &&& match incoming.generation {
        Generation::Runtime(generation) => {
            &&& (!update.replace ==> (update.hold matches Some(reason) && reason@ == "mixed_runtime_incarnations"@))
            &&& (update.replace && (incoming.id.is_none() || generation.is_none())
                ==> (update.hold matches Some(reason) && reason@ == "logical_runtime_missing"@))
            &&& (update.replace && incoming.id.is_some() && generation.is_some() ==> update.hold.is_none())
        },
        Generation::Home(generation) => {
            &&& (!update.replace ==> (update.hold matches Some(reason) && reason@ == "mixed_home_incarnations"@))
            &&& (update.replace && (incoming.id.is_none() || generation.is_none())
                ==> (update.hold matches Some(reason) && reason@ == "logical_home_missing"@))
            &&& (update.replace && incoming.id.is_some() && generation.is_some() ==> update.hold.is_none())
        },
    }
}

pub open spec fn measured_bridge_update_rule(
    current: bool, residual: bool, binding: bool, physical: bool, update: BridgeUpdate,
) -> bool {
    &&& (update.merge_residual <==> residual && !current)
    &&& (update.hold.is_none() <==> binding && physical && (current || residual))
    &&& (!update.hold.is_none() ==>
        (update.hold matches Some(reason) && reason@ == "resource_attribution_conflict"@))
}

}
