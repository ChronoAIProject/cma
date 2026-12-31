verus! {

#[verifier::prophetic]
pub open spec fn deliverable_lookup_result<F: Fn(usize) -> bool>(
    length: usize,
    matches: F,
    result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < length && matches.ensures((index,), true)
            && forall|prior: usize| prior < index ==> #[trigger] matches.ensures((prior,), false),
        None => forall|prior: usize| prior < length ==> #[trigger] matches.ensures((prior,), false),
    }
}

#[verifier::prophetic]
pub open spec fn encoded_reference_hit<F: Fn(usize) -> Option<String>>(
    requested: &str, encode: F, index: usize,
) -> bool {
    exists|observed: Option<String>| #[trigger] encode.ensures((index,), observed)
        && observed is Some && observed->Some_0@ == requested@
}

#[verifier::prophetic]
pub open spec fn encoded_reference_missed<F: Fn(usize) -> Option<String>>(
    requested: &str, encode: F, index: usize,
) -> bool {
    exists|observed: Option<String>| #[trigger] encode.ensures((index,), observed)
        && (observed is None || observed->Some_0@ != requested@)
}

#[verifier::prophetic]
pub open spec fn encoded_reference_lookup_result<F: Fn(usize) -> Option<String>>(
    length: usize, requested: &str, encode: F, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < length && encoded_reference_hit(requested, encode, index)
            && forall|prior: usize| prior < index ==>
                #[trigger] encoded_reference_missed(requested, encode, prior),
        None => forall|prior: usize| prior < length ==>
            #[trigger] encoded_reference_missed(requested, encode, prior),
    }
}

}
