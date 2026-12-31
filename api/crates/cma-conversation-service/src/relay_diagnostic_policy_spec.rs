verus! {

pub open spec fn relay_recovery_outcome_rule(status: Option<u16>, outcome: &str) -> bool {
    &&& (outcome@ == "started"@ <==> status is None)
    &&& (outcome@ == "recovered"@ <==> (status matches Some(code) && 200 <= code < 300))
    &&& (outcome@ == "refused"@ <==> (status matches Some(code) && (code < 200 || 300 <= code)))
}

}
