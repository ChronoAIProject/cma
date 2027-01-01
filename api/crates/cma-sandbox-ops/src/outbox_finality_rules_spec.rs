verus! {
pub open spec fn pool_claim_uid_finality_rule(recorded: Option<&str>, observed: Option<&str>, result: ClaimUidFinality) -> bool {
    let exact = recorded.is_some() && observed.is_some() && recorded.unwrap()@ == observed.unwrap()@;
    match result {
        ClaimUidFinality::Confirmed => exact || (recorded.is_none() && observed.is_some()),
        ClaimUidFinality::Missing => recorded.is_some() && observed.is_none(),
        ClaimUidFinality::Mismatch => recorded.is_some() && observed.is_some() && !exact,
        ClaimUidFinality::RequireSendFinality => recorded.is_none() && observed.is_none(),
    }
}
pub open spec fn pool_send_finality_rule(executing: bool, refused: bool, has_post: bool, result: PoolSendFinality) -> bool {
    match result {
        PoolSendFinality::Confirmed => !executing && refused,
        PoolSendFinality::CheckUnsentJournal => !executing && !refused && !has_post,
        PoolSendFinality::Defer => executing || (!refused && has_post),
    }
}
pub open spec fn watch_target_evidence_rule(status: WatchTarget, observed: usize, revoked: usize, result: WatchTargetEvidence) -> bool {
    match result {
        WatchTargetEvidence::Open => status is Active,
        WatchTargetEvidence::Closed => observed == 0 && (((status is Revoked) && revoked > 0) || ((status is Exhausted) && revoked == 0)),
        WatchTargetEvidence::OutstandingKeys => !(status is Active) && observed > 0,
        WatchTargetEvidence::MissingRevokedKeys => (status is Revoked) && observed == 0 && revoked == 0,
        WatchTargetEvidence::ExhaustedWithKeys => (status is Exhausted) && observed == 0 && revoked > 0,
    }
}
pub open spec fn revoked_watch_time_rule(created: i64, expires: i64, revoked: i64, exhausted: bool, result: bool) -> bool {
    result <==> (created <= revoked && (exhausted ==> expires <= revoked))
}
pub open spec fn debt_reference_retirement_rule(prior: u64, retire: u64, exact: bool, result: bool) -> bool {
    result <==> (prior <= retire && (prior == retire ==> exact))
}
pub open spec fn debt_retry_floor_rule(due: i64, floor: i64, result: i64) -> bool {
    result >= due && result >= floor && (result == due || result == floor)
}
pub open spec fn home_debt_origin_rule(origin: (&str, &str, &str), debt: (&str, &str, &str), result: bool) -> bool {
    result <==> ((origin.0@, origin.1@, origin.2@) == (debt.0@, debt.1@, debt.2@))
}
pub open spec fn home_dispatch_route_rule(dispatch: u64, origin: u64, grouped: bool, result: HomeDispatchRoute) -> bool {
    match result {
        HomeDispatchRoute::FailedCreate => dispatch == origin,
        HomeDispatchRoute::Retirement => dispatch < origin && grouped,
        HomeDispatchRoute::Invalid => dispatch > origin || (dispatch < origin && !grouped),
    }
}
}
