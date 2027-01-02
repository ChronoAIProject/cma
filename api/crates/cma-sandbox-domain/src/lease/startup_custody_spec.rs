use super::{lease_facts, lease_renew_rule};

verus! {

pub open spec fn custody_request_rule(incumbent: Option<&ActiveOpLease>, recovery: bool, request: CustodyRequest<'_>) -> bool {
    match request {
        CustodyRequest::Renew(renewing) => incumbent == Some(renewing),
        CustodyRequest::Recover => incumbent is None && recovery,
        CustodyRequest::Read => incumbent is None && !recovery,
    }
}

pub open spec fn same_start_rule(claimed: &ActiveOpLease, stored: &ActiveOpLease, same: bool) -> bool {
    let claim = lease_facts(claimed);
    let row = lease_facts(stored);
    same == {
        &&& claim.1 is StartAgent && row.1 is StartAgent
        &&& row.0 == claim.0 && row.2 == claim.2 && row.4 == claim.4
        &&& row.6 == claim.6 && row.7 == claim.7
        &&& row.3.unwrap_or(row.2) == claim.3.unwrap_or(claim.2)
    }
}

pub open spec fn start_is_live_rule(stored: &ActiveOpLease, recovery: bool, now_ms: i64, live: bool) -> bool {
    let row = lease_facts(stored);
    live == (now_ms < row.5 && (!recovery ==> row.7 is Executing && now_ms < row.6))
}

pub open spec fn same_lease_rule(left: &ActiveOpLease, right: &ActiveOpLease, same: bool) -> bool {
    same == (lease_facts(left) == lease_facts(right))
}

pub open spec fn startup_lease_rule(
    claimed: &ActiveOpLease, stored: Option<&ActiveOpLease>, request: CustodyRequest<'_>,
    now_ms: i64, custody: StartupCustody,
) -> bool {
    match stored {
        None => custody is Refused,
        Some(stored) => {
            let holds = same_start_rule(claimed, stored, true) && start_is_live_rule(stored, request is Recover, now_ms, true);
            match request {
                CustodyRequest::Read | CustodyRequest::Recover => custody == if holds { StartupCustody::Held } else { StartupCustody::Refused },
                CustodyRequest::Renew(incumbent) => {
                    let exact = holds && same_lease_rule(incumbent, stored, true);
                    match custody {
                        StartupCustody::Held => false,
                        StartupCustody::Refused => !exact || lease_renew_rule(stored, now_ms, None),
                        StartupCustody::Renewed(renewed) => exact && lease_renew_rule(stored, now_ms, Some(renewed)),
                    }
                },
            }
        },
    }
}

}
