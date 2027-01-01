use vstd::prelude::*;
use cma_conversation_service::linear_input::rules::{linear_metadata, linear_predecessor};

verus! {

pub fn check_linear_metadata(pairs: &[(usize, usize)]) {
    let invalid = linear_metadata(&[(1, 0), (64, 513)]);
    assert(!invalid); // checks linear_metadata_rule with linear_input_client::check_linear_metadata in linear_input::linear_input_requires_current_predecessor_and_metadata
    let accepted = linear_metadata(&[(64, 512)]);
    assert(accepted);
    let result = linear_metadata(pairs);
    assert(result ==> pairs@.len() <= 16);
    assert(result ==> forall|i: int| 0 <= i < pairs@.len() ==> (#[trigger] pairs@[i]).0 <= 64 && pairs@[i].1 <= 512);
}

pub fn check_linear_predecessor(latest: Option<u64>, previous: Option<u64>) {
    let stale = linear_predecessor(Some(4), None);
    assert(!stale); // checks linear_predecessor_rule with linear_input_client::check_linear_predecessor in linear_input::linear_input_requires_current_predecessor_and_metadata
    let first = linear_predecessor(None, None);
    assert(first);
    let result = linear_predecessor(latest, previous);
    assert(result ==> latest == previous);
    assert(latest == previous ==> result);
}

}
