verus! {

/// A row without a list of windows is damaged, whatever else it says.
pub open spec fn erasure_billing_rule<B>(
    pending: bool, windows: Option<usize>, unsettled: B, damaged: B, hold: Option<B>,
) -> bool {
    &&& windows is None ==> hold == Some(damaged)
    &&& windows == Some(0usize) && !pending ==> hold is None
    &&& windows is Some && (pending || windows != Some(0usize)) ==> hold == Some(unsettled)
}

}
