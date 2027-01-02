use super::settlement_rules::{
    confirm_debt_removal, owner_settlement_next, retirement_credential_outcome, settlement_plan,
    OwnerSettlementNext, Removal, RetirementCredentialWork, SettlementPlan,
};

#[test]
fn all_owner_settlement_outcomes_preserve_their_terminal_action() {
    assert!(matches!(
        settlement_plan::<u8>(Ok(Removal::Ready)),
        SettlementPlan::Commit { settled: true },
    ));
    assert!(matches!(
        settlement_plan::<u8>(Ok(Removal::Deferred)),
        SettlementPlan::Commit { settled: false },
    ));
    assert!(matches!(
        settlement_plan::<u8>(Ok(Removal::Blocked)),
        SettlementPlan::Abort { result: Ok(false) },
    ));
    assert!(matches!(
        settlement_plan(Err(17_u8)),
        SettlementPlan::Abort { result: Err(17) },
    ));
}

#[test]
fn owner_settlement_preserves_holds_before_the_end_of_the_scan() {
    use OwnerSettlementNext::{Finish, ReadSandbox};
    assert!(matches!(
        owner_settlement_next(false, Some(Removal::Ready), 0),
        Finish(Removal::Blocked)
    ));
    assert!(matches!(
        owner_settlement_next(true, Some(Removal::Deferred), 1),
        Finish(Removal::Deferred)
    ));
    assert!(matches!(
        owner_settlement_next(true, Some(Removal::Blocked), 0),
        Finish(Removal::Blocked)
    ));
    assert!(matches!(owner_settlement_next(true, None, 1), ReadSandbox));
    assert!(matches!(
        owner_settlement_next(true, Some(Removal::Ready), 1),
        ReadSandbox
    ));
    assert!(matches!(
        owner_settlement_next(true, Some(Removal::Ready), 0),
        Finish(Removal::Ready)
    ));
}

#[test]
fn debt_page_refuses_both_short_and_long_counts() {
    for (expected, deleted, verdict) in [
        (9, 8, None),
        (9, 9, Some(9)),
        (9, 10, None),
        (0, 0, Some(0)),
    ] {
        assert_eq!(confirm_debt_removal(expected, deleted), verdict);
    }
}

#[test]
fn retirement_keeps_new_or_unsettled_credential_debt() {
    use RetirementCredentialWork::{LateKey, Supplements};
    for (work, expected) in [
        (LateKey { scheduled: true }, Removal::Deferred),
        (LateKey { scheduled: false }, Removal::Blocked),
        (Supplements { settled: None }, Removal::Ready),
        (
            Supplements {
                settled: Some(true),
            },
            Removal::Ready,
        ),
        (
            Supplements {
                settled: Some(false),
            },
            Removal::Blocked,
        ),
    ] {
        assert_eq!(retirement_credential_outcome(work), expected);
    }
}

#[test]
fn a_debt_page_commits_only_the_confirmed_exact_count() {
    use super::settlement_rules::{debt_removal_end, DebtRemovalEnd};
    assert!(matches!(
        debt_removal_end::<u64>(Ok(Some(0))),
        DebtRemovalEnd::Commit(0)
    ));
    assert!(matches!(
        debt_removal_end::<u64>(Ok(Some(4))),
        DebtRemovalEnd::Commit(4)
    ));
    assert!(matches!(
        debt_removal_end::<u64>(Ok(None)),
        DebtRemovalEnd::Abort(Ok(None))
    ));
    assert!(matches!(
        debt_removal_end(Err(12)),
        DebtRemovalEnd::Abort(Err(12))
    ));
}

#[test]
fn only_a_nonempty_debt_page_reads_the_missing_linked_watches_and_then_parents() {
    use super::settlement_rules::{debt_page_after_read, DebtPageAfterRead};
    assert!(matches!(
        debt_page_after_read(0, 0),
        DebtPageAfterRead::Empty
    ));
    assert!(matches!(
        debt_page_after_read(4, 1),
        DebtPageAfterRead::ReadLinked
    ));
    assert!(matches!(
        debt_page_after_read(4, 0),
        DebtPageAfterRead::CheckParents
    ));
}
