verus! {

pub open spec fn scheduled_renewal_rule(remaining: u128, interval: u128, result: RenewalDeadline) -> bool {
    let selected = if result is Scheduled { interval } else { remaining };
    &&& selected <= remaining
    &&& selected <= interval
    &&& (result is Scheduled ==> selected == interval)
    &&& (result is ConfirmedSafetyDeadline ==> selected < interval)
}

pub open spec fn completed_renewal_rule(confirmed: u128, renewed: u128, result: RenewalUpdate) -> bool {
    let still_live = 0 < confirmed;
    &&& (result is Expired) == !still_live
    &&& (result is Keep) == (still_live && renewed <= confirmed)
    &&& (result is Extend) == (still_live && confirmed < renewed)
}

} // verus!
