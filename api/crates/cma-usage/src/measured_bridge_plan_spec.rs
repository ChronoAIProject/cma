verus! {

use crate::diagnostic_identity::diagnostic_optional_text_equal_rule;

pub open spec fn bridge_parent_rule(parent: &BridgeParent<'_>, binding: &BridgeBinding<'_>, allowed: bool) -> bool {
    allowed <==> {
        &&& binding.sandbox@ == parent.sandbox@
        &&& binding.owner@ == parent.owner@
        &&& parent.resource.home_generation matches Some(generation) && generation@ == binding.volume_uid@
        &&& binding.compute ==> binding.runtime_generation == parent.resource.runtime_generation
    }
}

pub open spec fn bridge_same_resource(compute: bool, current: &BridgeResource<'_>, previous: &BridgeResource<'_>) -> bool {
    &&& diagnostic_optional_text_equal_rule(current.home_id, previous.home_id, true)
    &&& diagnostic_optional_text_equal_rule(current.home_generation, previous.home_generation, true)
    &&& compute ==> (diagnostic_optional_text_equal_rule(current.runtime_id, previous.runtime_id, true)
        && current.runtime_generation == previous.runtime_generation)
}

pub open spec fn bridge_resource_rule(
    compute: bool, current: &BridgeResource<'_>, previous: &BridgeResource<'_>, matches: bool,
) -> bool {
    matches <==> bridge_same_resource(compute, current, previous)
}

pub open spec fn bridge_start_rule(
    previous: Option<&BridgeProof<'_>>, current: &BridgeResource<'_>, owner: &str, physical: &str,
    compute: bool, at: u64, result: Option<u64>,
) -> bool {
    match previous {
        None => result == Some(at),
        Some(previous) => {
            let bound = previous.owner@ == owner@ && previous.physical@ == physical@
                && bridge_same_resource(compute, current, &previous.resource) && at >= previous.until;
            match result {
                None => !bound,
                Some(from) => bound && (
                    (at as int <= previous.until as int + 90 && from == previous.from)
                    || (at as int > previous.until as int + 90 && from == at)
                ),
            }
        },
    }
}

}
