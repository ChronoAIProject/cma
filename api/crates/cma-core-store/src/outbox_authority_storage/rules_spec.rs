verus! {

pub open spec fn sole_evidence_rule<F, N>(found: Option<F>, next: N, taken: Option<N>) -> bool {
    match found {
        None => taken == Some(next),
        Some(_) => taken is None,
    }
}

}
