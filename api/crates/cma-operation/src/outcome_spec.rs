verus! {

pub open spec fn outcome_result(evidence: Evidence, result: Outcome) -> bool {
    let stale = evidence is Stale;
    let discard = evidence matches Evidence::Discard { confirmed } && confirmed;
    let receipt = evidence is Receipt;
    let complete = evidence matches Evidence::Receipt { valid } && valid;
    &&& (result is Stale <==> stale)
    &&& (result is Discarded <==> discard)
    &&& (result is Complete <==> complete)
    &&& (result is InvalidReceipt <==> receipt && !complete)
    &&& (result is Unavailable <==> !stale && !discard && !receipt)
}

}
