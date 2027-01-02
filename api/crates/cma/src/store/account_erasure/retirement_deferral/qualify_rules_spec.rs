verus! {

pub open spec fn erasure_retirement_qualification_scope_rule<L>(
    retained: Option<RetainedLease<L>>,
    expected_shard: i64,
    scope: RetirementScope<L>,
) -> bool {
    match retained {
        None => scope is Ready,
        Some(retained) => {
            let allowed = !retained.removal_held && retained.shard == Some(expected_shard);
            if allowed {
                scope matches RetirementScope::ReadSeal(lease) && lease == retained.lease
            } else {
                scope is Blocked
            }
        }
    }
}

pub open spec fn erasure_retirement_credential_qualification_rule(
    seal_settled: bool, required: Option<bool>, fence: Option<i64>, next: CredentialQualification,
) -> bool {
    let retained_issuance = fence matches Some(value) && value >= 1;
    let reads_custody = seal_settled && required is None;
    let reads_debts = seal_settled && required == Some(false);
    let reads_late_key = seal_settled && required == Some(true) && retained_issuance;
    &&& (next is ReadCredentials) == reads_custody
    &&& (next is ReadDebts) == reads_debts
    &&& (next is ReadLateKey) == reads_late_key
    &&& (next is Blocked) == !(reads_custody || reads_debts || reads_late_key)
}

}

verus! {

pub open spec fn erasure_retirement_adoption_rule<E>(
    prepared: bool, receipt: Option<Result<bool, E>>, next: AdoptionAction<E>,
) -> bool {
    &&& (next is ReadReceipt) == (prepared && receipt is None)
    &&& (next is NextDebt) == (prepared && receipt == Some(Ok(true)))
    &&& (next is Blocked) == (!prepared || receipt == Some(Ok(false)))
    &&& (next is Driver) == (prepared && receipt matches Some(Err(_)))
    &&& match next {
        AdoptionAction::Driver(error) => receipt == Some(Err(error)),
        _ => true,
    }
}

pub open spec fn erasure_direct_retirement_debt_rule(
    sandbox: Option<&str>, owner: Option<&str>, status: Option<&str>,
    expected_sandbox: &str, expected_owner: &str, next: DirectDebtAction,
) -> bool {
    let readable = (sandbox matches Some(id) && id@ == expected_sandbox@)
        && owner is Some && status is Some;
    let settled_owned_debt = readable
        && (owner matches Some(person) && person@ == expected_owner@)
        && (status matches Some(state) && state@ == "settled"@);
    &&& (next is Blocked) == !readable
    &&& (next is NextDebt) == settled_owned_debt
}

}
