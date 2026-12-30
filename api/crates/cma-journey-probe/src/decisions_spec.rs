verus! {

pub(crate) open spec fn fixture_match_rule(candidate: Seq<u8>, selected: Seq<u8>, matches: bool) -> bool {
    matches == (candidate =~= selected)
}


pub(crate) open spec fn serving_identity_rule(identity: ServingIdentity, accepted: bool) -> bool {
    let authority = (identity.run, identity.lane, identity.candidate, identity.origin,
        identity.replica, identity.process);
    let response = (identity.nonce, identity.method, identity.path, identity.status, identity.body);
    accepted == (authority == (true, true, true, true, true, true)
        && response == (true, true, true, true, true))
}

pub(crate) open spec fn slot_claimable_rule(
    since: Option<i64>, last: Option<i64>, slot: i64, now: i64, claimable: bool,
) -> bool {
    claimable == (
        (exists |enabled: i64| since == Some(enabled) && enabled <= slot <= now)
        && (forall |prior: i64| last == Some(prior) ==> prior < slot)
    )
}

pub(crate) open spec fn funding_window_rule(
    count: i64, cost: i64, attempt_limit: u32, credit_limit: u32, max_cost: u32,
    allowed: bool,
) -> bool {
    allowed == (attempt_limit as int - count as int >= 1
        && credit_limit as int - cost as int >= max_cost as int)
}

pub(crate) open spec fn receipt_preflight_rule(
    identity_matches: bool, original_status: u16, observed_status: u16, decision: ReceiptPreflight,
) -> bool {
    let authorized = identity_matches && 200 <= original_status <= 202;
    let observed_admission_or_result = 200 <= observed_status <= 202;
    match decision {
        ReceiptPreflight::OriginalSubmissionMismatch => !authorized,
        ReceiptPreflight::HttpStatusMismatch => authorized && !observed_admission_or_result,
        ReceiptPreflight::ReadBody => authorized && observed_admission_or_result,
    }
}

} // verus!
