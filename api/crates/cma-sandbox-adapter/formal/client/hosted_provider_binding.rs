use cma_sandbox_adapter::provider_binding_policy::{
    provider_binding_authority, provider_binding_rejoin, provider_tool_descriptor,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_provider_binding_authority(provenance: &str, fence: u64) {
    let accepted = provider_binding_authority(provenance, fence);
    let ghost expected = fence != 0 && provenance.spec_bytes().len() == 64
        && forall |i: int| 0 <= i < 64 ==> {
            let byte = #[trigger] provenance.spec_bytes()[i];
            (b'0' <= byte <= b'9') || (b'a' <= byte <= b'f')
        };
    assert(accepted == expected); // checks provider_binding_authority_rule with check_provider_binding_authority in hosted_provider_binding::binding_constructor_preserves_refusal_order
}

pub fn check_provider_binding_rejoin(
    retained: Option<(&str, &str)>, observed: Option<&str>, conversation: &str,
) {
    let accepted = provider_binding_rejoin(retained, observed, conversation);
    let ghost expected = match retained {
        Some((held, boot)) => match observed {
            Some(seen) => held@ == conversation@ && boot@ == seen@,
            None => false,
        },
        None => false,
    };
    assert(accepted == expected); // checks provider_binding_rejoin_rule with check_provider_binding_rejoin in hosted_provider_binding::binding_rejoin_uses_the_exact_observed_boot_and_conversation
}

pub fn check_provider_tool_descriptor(relay: Option<(&str, &u64)>, local: &str) {
    let result = provider_tool_descriptor(relay, local);
    let ghost expected = if relay is Some {
        (relay->Some_0.0, Some(relay->Some_0.1))
    } else {
        (local, None)
    };
    assert(result == expected); // checks provider_tool_descriptor_rule with check_provider_tool_descriptor in hosted_provider_binding::binding_preserves_descriptor_and_clone_lengths
}

}
