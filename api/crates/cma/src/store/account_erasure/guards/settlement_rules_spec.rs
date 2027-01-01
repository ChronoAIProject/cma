verus! {

/// A deferred check may commit progress, and only Ready establishes settlement.
pub open spec fn erasure_settlement_plan_rule<E>(
    outcome: Result<Removal, E>, plan: SettlementPlan<E>,
) -> bool {
    match plan {
        SettlementPlan::Commit { settled } =>
            outcome == Ok(if settled { Removal::Ready } else { Removal::Deferred }),
        SettlementPlan::Abort { result } => match result {
            Ok(settled) => !settled && outcome == Ok(Removal::Blocked),
            Err(error) => outcome == Err(error),
        },
    }
}

pub open spec fn erasure_owner_settlement_next_rule(
    debts_closed: bool, observed: Option<Removal>, unread: usize, next: OwnerSettlementNext,
) -> bool {
    let latest_clear = observed is None || observed == Some(Removal::Ready);
    match next {
        OwnerSettlementNext::ReadSandbox => debts_closed && latest_clear && unread != 0,
        OwnerSettlementNext::Finish(Removal::Ready) => debts_closed && latest_clear && unread == 0,
        OwnerSettlementNext::Finish(Removal::Deferred) => debts_closed && observed == Some(Removal::Deferred),
        OwnerSettlementNext::Finish(Removal::Blocked) => !debts_closed || observed == Some(Removal::Blocked),
    }
}

pub open spec fn erasure_confirm_debt_removal_rule(expected: u64, deleted: u64, confirmed: Option<u64>) -> bool {
    &&& (confirmed is Some) == (expected == deleted)
    &&& (confirmed is Some) ==> confirmed == Some(deleted)
}

}

verus! {

pub open spec fn erasure_retirement_credential_outcome_rule(
    work: RetirementCredentialWork, outcome: Removal,
) -> bool {
    match outcome {
        Removal::Ready => work matches RetirementCredentialWork::Supplements { settled }
            && settled != Some(false),
        Removal::Deferred => work matches RetirementCredentialWork::LateKey { scheduled: true },
        Removal::Blocked => (work matches RetirementCredentialWork::LateKey { scheduled: false })
            || (work matches RetirementCredentialWork::Supplements { settled: Some(false) }),
    }
}

pub open spec fn erasure_debt_removal_end_rule<E>(
    result: Result<Option<u64>, E>, end: DebtRemovalEnd<E>,
) -> bool {
    match end {
        DebtRemovalEnd::Commit(count) => result == Ok(Some(count)),
        DebtRemovalEnd::Abort(Ok(count)) => count is None && result == Ok(None),
        DebtRemovalEnd::Abort(Err(error)) => result == Err(error),
    }
}

pub open spec fn erasure_debt_page_after_read_rule(
    identities: usize, unread_linked: usize, next: DebtPageAfterRead,
) -> bool {
    match next {
        DebtPageAfterRead::Empty => identities == 0,
        DebtPageAfterRead::ReadLinked => identities > 0 && unread_linked > 0,
        DebtPageAfterRead::CheckParents => identities > 0 && unread_linked == 0,
    }
}

}
