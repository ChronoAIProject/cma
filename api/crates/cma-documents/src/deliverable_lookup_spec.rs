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

}
