use crate::byte_sink::digest_hex;
use crate::byte_sink::{field_u64, ByteSink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("framing_spec.rs");

// Rule — Append the claim domain and frame deployment, Sandbox and generation in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures claim_name_encoding(old(sink).written(), final(sink).written(), deployment.spec_bytes(), sandbox.spec_bytes(), generation.spec_bytes()),
))]
pub fn encode_claim_name(
    sink: &mut impl ByteSink,
    deployment: &str,
    sandbox: &str,
    generation: &str,
) {
    sink.append(b"cma:v2:pool-claim:");
    field_u64(sink, deployment);
    field_u64(sink, sandbox);
    field_u64(sink, generation);
}

// Rule — Render the retained claim prefix and the first 24 digest bytes in lowercase hexadecimal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_digest_text_rule(digest@, result@)))]
pub fn claim_name_from_digest(digest: &[u8; 32]) -> String {
    let hex = digest_hex(digest);
    let mut name = "cma-claim-".to_owned();
    let mut chars = hex.as_str().chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant name@ =~= "cma-claim-"@ + hex@.take(_index as int),
            hex@.len() == 64,
            vstd::std_specs::iter::IteratorSpec::remaining(&chars) =~= hex@.skip(_index as int),
    ))]
    for _index in 0..48 {
        let Some(digit) = chars.next() else {
            unreachable!()
        };
        name.push(digit);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(digit == hex@[_index as int]);
            assert(hex@.take((_index + 1) as int) =~= hex@.take(_index as int).push(digit));
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("cma-claim-");
        assert(name@.skip(10) =~= hex@.take(48));
        assert(digest@.take(24) =~= digest@.subrange(0, 24));
    }
    name
}
