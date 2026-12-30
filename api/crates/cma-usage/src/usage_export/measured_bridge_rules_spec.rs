use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn bridge_parent_rule(
    parent: BridgeParent<'_>, binding: BridgeBinding<'_>, allowed: bool,
) -> bool {
    allowed <==> {
        &&& parent.sandbox.spec_bytes() == binding.sandbox.spec_bytes()
        &&& parent.owner.spec_bytes() == binding.owner.spec_bytes()
        &&& (parent.home_generation matches Some(uid) && uid.spec_bytes() == binding.volume_uid.spec_bytes())
        &&& (binding.compute ==> parent.runtime_generation == binding.runtime_generation)
    }
}

pub open spec fn bridge_resource_scope_rule(
    compute: bool, same_home: bool, same_runtime: bool, allowed: bool,
) -> bool {
    allowed <==> same_home && (compute ==> same_runtime)
}

pub open spec fn bridge_can_continue(old: PreviousBridge<'_>, at: u64, physical: &str, owner: &str) -> bool {
    &&& old.same_resource
    &&& old.physical.spec_bytes() == physical.spec_bytes()
    &&& old.owner.spec_bytes() == owner.spec_bytes()
    &&& old.until <= at
}

pub open spec fn bridge_start_rule(
    previous: Option<PreviousBridge<'_>>, at: u64, physical: &str, owner: &str,
    result: Result<u64, EvidenceError>,
) -> bool {
    match previous {
        None => result == Ok(at),
        Some(old) => {
            &&& (!bridge_can_continue(old, at, physical, owner) ==> result == Err(EvidenceError::Corrupt))
            &&& (bridge_can_continue(old, at, physical, owner) && at as int <= old.until as int + 90
                 ==> result == Ok(old.from))
            &&& (bridge_can_continue(old, at, physical, owner) && at as int > old.until as int + 90
                 ==> result == Ok(at))
        },
    }
}

}
