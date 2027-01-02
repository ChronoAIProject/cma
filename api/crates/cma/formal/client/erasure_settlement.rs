use cma::store::account_erasure::guards::settlement_rules::{debt_page_after_read, debt_removal_end, DebtRemovalEnd};
use cma::store::account_erasure::guards::settlement_rules::{confirm_debt_removal, owner_settlement_next, retirement_credential_outcome, settlement_plan, OwnerSettlementNext, Removal, RetirementCredentialWork, SettlementPlan};
use vstd::prelude::*;

verus! {
fn only_ready_commits_a_settled_answer() {
    let ready = settlement_plan::<u8>(Ok(Removal::Ready));
    let deferred = settlement_plan::<u8>(Ok(Removal::Deferred));
    let blocked = settlement_plan::<u8>(Ok(Removal::Blocked));
    let failed = settlement_plan(Err(17u8));
    let ghost commits = (ready matches SettlementPlan::Commit { settled: true })
        && (deferred matches SettlementPlan::Commit { settled: false });
    let ghost aborts = (blocked matches SettlementPlan::Abort { result: Ok(false) })
        && (failed matches SettlementPlan::Abort { result } && result == Err(17u8));
    assert(commits && aborts); // checks erasure_settlement_plan_rule with only_ready_commits_a_settled_answer in store::account_erasure::guards::settlement_tests::all_owner_settlement_outcomes_preserve_their_terminal_action
}

fn owner_settlement_finishes_only_after_the_last_ready_sandbox() {
    let debt = owner_settlement_next(false, Some(Removal::Ready), 0);
    let pending = owner_settlement_next(true, Some(Removal::Deferred), 1);
    let last_blocked = owner_settlement_next(true, Some(Removal::Blocked), 0);
    let more = owner_settlement_next(true, Some(Removal::Ready), 1);
    let last_ready = owner_settlement_next(true, Some(Removal::Ready), 0);
    let ghost keeps_holds = (debt matches OwnerSettlementNext::Finish(Removal::Blocked))
        && (pending matches OwnerSettlementNext::Finish(Removal::Deferred))
        && (last_blocked matches OwnerSettlementNext::Finish(Removal::Blocked));
    assert(keeps_holds && more is ReadSandbox && (last_ready matches OwnerSettlementNext::Finish(Removal::Ready))); // checks erasure_owner_settlement_next_rule with owner_settlement_finishes_only_after_the_last_ready_sandbox in store::account_erasure::guards::settlement_tests::owner_settlement_preserves_holds_before_the_end_of_the_scan
}

fn the_page_confirms_only_the_exact_observed_delete_count() {
    let exact = confirm_debt_removal(9, 9);
    let short = confirm_debt_removal(9, 8);
    let long = confirm_debt_removal(9, 10);
    assert(exact == Some(9) && short is None && long is None); // checks erasure_confirm_debt_removal_rule with the_page_confirms_only_the_exact_observed_delete_count in store::account_erasure::guards::settlement_tests::debt_page_refuses_both_short_and_long_counts
}

fn unsettled_or_new_credential_work_cannot_release_a_sandbox() {
    use RetirementCredentialWork::{LateKey, Supplements};
    let scheduled = retirement_credential_outcome(LateKey { scheduled: true });
    let missing_key = retirement_credential_outcome(LateKey { scheduled: false });
    let no_supplements = retirement_credential_outcome(Supplements { settled: None });
    let settled = retirement_credential_outcome(Supplements { settled: Some(true) });
    let unsettled = retirement_credential_outcome(Supplements { settled: Some(false) });
    assert(scheduled is Deferred && missing_key is Blocked && no_supplements is Ready && settled is Ready && unsettled is Blocked); // checks erasure_retirement_credential_outcome_rule with unsettled_or_new_credential_work_cannot_release_a_sandbox in store::account_erasure::guards::settlement_tests::retirement_keeps_new_or_unsettled_credential_debt
}
fn a_refused_debt_page_cannot_be_committed_as_empty() {
    let empty = debt_removal_end::<u64>(Ok(Some(0)));
    let count = debt_removal_end::<u64>(Ok(Some(4)));
    let refused = debt_removal_end::<u64>(Ok(None));
    let original = debt_removal_end(Err(12u64));
    let ghost exact = empty matches DebtRemovalEnd::Commit(n) && n == 0;
    let ghost exact_count = count matches DebtRemovalEnd::Commit(n) && n == 4;
    let ghost aborted = refused matches DebtRemovalEnd::Abort(Ok(None));
    let ghost error = original matches DebtRemovalEnd::Abort(Err(code)) && code == 12;
    assert(exact && exact_count && aborted && error); // checks erasure_debt_removal_end_rule with a_refused_debt_page_cannot_be_committed_as_empty in store::account_erasure::guards::settlement_tests::a_debt_page_commits_only_the_confirmed_exact_count
}

fn an_unread_link_keeps_the_page_from_the_parent_check() {
    let empty = debt_page_after_read(0, 0);
    let read_linked = debt_page_after_read(4, 1);
    let read_parent = debt_page_after_read(4, 0);
    assert(empty is Empty && read_linked is ReadLinked && read_parent is CheckParents); // checks erasure_debt_page_after_read_rule with an_unread_link_keeps_the_page_from_the_parent_check in store::account_erasure::guards::settlement_tests::only_a_nonempty_debt_page_reads_the_missing_linked_watches_and_then_parents
}

}
