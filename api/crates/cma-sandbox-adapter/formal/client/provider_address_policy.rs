use cma_sandbox_adapter::hosted_provider_address_policy::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

pub fn creator_text(value: &str) {
    let valid = provider_creator_allowed(value);
    assert(valid <==> { // checks provider_creator_rule with provider_address_policy::creator_text in provider_address_policy::creator_uses_exact_byte_limit_and_scalars
        &&& 1 <= value.spec_bytes().len() <= 256
        &&& forall |i: int| 0 <= i < value@.len() ==> {
            let code = (#[trigger] value@[i]) as u32;
            32 <= code < 127 || code >= 160
        }
        &&& !value@[0].is_whitespace() && !value@[value@.len()-1].is_whitespace()
    });
}

pub fn endpoint_text(value: &str) {
    let valid = provider_address_text_allowed(value);
    let ghost bytes = value.spec_bytes();
    assert(valid <==> { // checks provider_address_text_rule with provider_address_policy::endpoint_text in provider_address_policy::address_uses_exact_byte_limit_and_scalars
        &&& 1 <= bytes.len() <= 2048
        &&& !(bytes.len() >= 2 && bytes[0] == 47 && bytes[1] == 47)
        &&& forall |i: int| 0 <= i < value@.len() ==> {
            let scalar = #[trigger] value@[i];
            let code = scalar as u32;
            (32 <= code < 127 || code >= 160) && !scalar.is_whitespace()
        }
    });
}

}
