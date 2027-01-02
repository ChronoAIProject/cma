verus! {

pub open spec fn erasure_purge_next_rule(sealed: bool, required: Option<bool>, action: PurgeNext) -> bool {
    &&& (action is Qualify) == (sealed || required == Some(false))
    &&& (action is ReadCredentials) == (!sealed && required is None)
    &&& (action is Block) == (!sealed && required == Some(true))
}

pub open spec fn erasure_purge_deadline_rule(deadline: Option<i64>, now: Option<i64>, due: bool) -> bool {
    due <==> (deadline matches Some(end) && now matches Some(at) && at >= end)
}

pub open spec fn erasure_purge_admission_rule(
    expected: u64, revision: u64, retired: bool, debts_clear: bool, due: bool, admitted: bool,
) -> bool {
    admitted <==> (retired && due && debts_clear && revision == expected)
}

pub open spec fn erasure_unknown_purge_rule(
    outcome: PurgeOutcome, present: Option<bool>, action: UnknownPurgeAction,
) -> bool {
    &&& (action is ReadSandbox) == (outcome == PurgeOutcome::Purged && present is None)
    &&& (action is Confirmed) == (outcome == PurgeOutcome::Purged && present == Some(false))
    &&& (action is Unresolved) == (outcome == PurgeOutcome::Deferred || present == Some(true))
}

pub open spec fn erasure_retired_purge_claim_rule(
    retired: bool, owner: &str, expected_owner: &str,
    lease_matches: bool, retire_kind: bool, deadline: Option<&str>, claim: Option<&str>,
) -> bool {
    claim == if retired && owner@ == expected_owner@ && lease_matches && retire_kind { deadline } else { None }
}

}
