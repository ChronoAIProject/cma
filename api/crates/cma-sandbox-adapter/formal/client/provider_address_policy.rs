use cma_sandbox_adapter::hosted_provider_address_policy::*;
use vstd::prelude::*;

verus! {

pub fn creator_text() {
    let valid = provider_creator_allowed("team north");
    let leading = provider_creator_allowed(" team");
    let trailing = provider_creator_allowed("team ");
    let empty = provider_creator_allowed("");
    assert(valid && !leading && !trailing && !empty); // checks provider_creator_rule with provider_address_policy::creator_text in provider_address_policy::creator_uses_exact_byte_limit_and_scalars
}

pub fn endpoint_text() {
    let valid = provider_address_text_allowed("https://runtime.example/proxy");
    let whitespace = provider_address_text_allowed("runtime.example/proxy\nother");
    let protocol_relative = provider_address_text_allowed("//runtime.example");
    let empty = provider_address_text_allowed("");
    assert(valid && !whitespace && !protocol_relative && !empty); // checks provider_address_text_rule with provider_address_policy::endpoint_text in provider_address_policy::address_uses_exact_byte_limit_and_scalars
}

}
