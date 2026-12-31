//! Select the earliest reference matching the requested deliverable ID.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_lookup_spec.rs");

/// Select the first successful equality observation in retained answer order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|index: usize| index < length ==> (#[trigger] matches.requires((index,))
        && crate::agent_artifact_authority::unique_artifact_observation_at(matches, index)),
    ensures deliverable_lookup_result(length, matches, result)
))]
pub fn first_matching_reference<F: Fn(usize) -> bool>(length: usize, matches: F) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length,
            forall|candidate: usize| candidate < length ==> #[trigger] matches.requires((candidate,)),
            forall|prior: usize| prior < index ==> #[trigger] matches.ensures((prior,), false),
        decreases length - index
    ))]
    while index < length {
        if matches(index) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Return the first reference whose encoded ID equals the requested ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires forall|index: usize| index < length ==> (#[trigger] encode.requires((index,))
        && unique_encoded_reference_at(encode, index)),
    ensures encoded_reference_lookup_result(length, requested, encode, result)
))]
pub fn first_encoded_reference<F: Fn(usize) -> Option<String>>(
    length: usize,
    requested: &str,
    encode: F,
) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= length,
            forall|candidate: usize| candidate < length ==> #[trigger] encode.requires((candidate,)),
            forall|prior: usize| prior < index ==>
                #[trigger] encoded_reference_missed(requested, encode, prior),
        decreases length - index
    ))]
    while index < length {
        let observed = encode(index);
        if let Some(ref id) = observed {
            if id.as_str() == requested {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(encode.ensures((index,), observed));
                    assert(encoded_reference_hit(requested, encode, index));
                }
                return Some(index);
            }
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(encode.ensures((index,), observed));
            assert(encoded_reference_missed(requested, encode, index));
        }
        index += 1;
    }
    None
}
