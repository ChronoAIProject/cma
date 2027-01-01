verus! {

pub open spec fn offered_ability_rule(offered: Seq<RuntimeCapability>, wanted: RuntimeCapability, found: bool) -> bool {
    found <==> offered.contains(wanted)
}

pub open spec fn missing_ability_rule(
    offered: Seq<RuntimeCapability>, required: Seq<RuntimeCapability>, missing: Option<RuntimeCapability>,
) -> bool {
    match missing {
        None => forall |i: int| 0 <= i < required.len() ==> offered.contains(#[trigger] required[i]),
        Some(first) => exists |at: int| 0 <= at < required.len() && #[trigger] required[at] == first
            && !offered.contains(first) && forall |i: int| 0 <= i < at ==> offered.contains(#[trigger] required[i]),
    }
}

} // verus!
