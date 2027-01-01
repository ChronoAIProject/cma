use cma_core_store::sandbox_transactions::retirement_entry::rules::*;
use vstd::prelude::*;

verus! {
    pub fn an_operator_needs_its_own_snapshot(owner: &str, sandbox: &str, other: &str)
        requires other@ != owner@, other@ != sandbox@,
    {
        let own = retirement_source(None, owner, sandbox);
        let exact = retirement_source(Some((owner, sandbox)), owner, sandbox);
        let foreign = retirement_source(Some((other, sandbox)), owner, sandbox);
        let moved = retirement_source(Some((owner, other)), owner, sandbox);
        let ghost refused = foreign is Conflict && moved is Conflict;
        assert(own is Owner && exact is Operator && refused); // checks retirement_source_rule with retirement_entry_client::an_operator_needs_its_own_snapshot in retirement_entry::an_operator_retires_only_the_sandbox_of_its_snapshot
    }

    pub fn only_a_retired_sandbox_wakes_nothing() {
        let sealed = wakes_cleanup(SealKind::Sealed);
        let replayed = wakes_cleanup(SealKind::Replayed);
        let retired = wakes_cleanup(SealKind::Retired);
        assert(sealed && replayed && !retired); // checks wakes_cleanup_rule with retirement_entry_client::only_a_retired_sandbox_wakes_nothing in retirement_entry::a_seal_wakes_the_cleanup_only_while_there_is_one
    }

    pub fn an_unread_account_is_not_open() {
        let open = retirement_account(Some(false));
        let erasing = retirement_account(Some(true));
        let unread = retirement_account(None);
        assert(open is Open && erasing is Erasing && unread is Unreadable); // checks retirement_account_rule with retirement_entry_client::an_unread_account_is_not_open in retirement_entry::a_claimed_retirement_checks_the_account_before_it_answers
    }

    pub fn only_a_stored_claim_confirms_a_commit() {
        let nothing = claim_confirmation(false, None);
        let unread = claim_confirmation(true, None);
        let stored = claim_confirmation(true, Some(true));
        let missing = claim_confirmation(true, Some(false));
        let ghost kept = nothing is Keep && stored is Keep;
        assert(kept && unread is Read && missing is Unconfirmed); // checks claim_confirmation_rule with retirement_entry_client::only_a_stored_claim_confirms_a_commit in retirement_entry::only_a_written_claim_is_read_back
    }

    pub fn only_a_committed_seal_answers_without_the_account(outcome: u8, encoded: u16) {
        let committed = claimed_retirement::<u8, u16, u32>(ClaimedEnd::Committed { outcome, encoded });
        let replayed = claimed_retirement::<u8, u16, u32>(ClaimedEnd::Replayed(encoded));
        let refused = claimed_retirement::<u8, u16, u32>(ClaimedEnd::Refused);
        let failed = claimed_retirement::<u8, u16, u32>(ClaimedEnd::Failed(7));
        let ghost at_once = !committed.check_account && committed.committed == Some(outcome) && replayed.committed is None;
        let ghost checked = replayed.check_account && refused.check_account && failed.check_account;
        let ghost answers = refused.answer is Fallback && failed.answer == ClaimedAnswer::<u16, u32>::Error(7);
        assert(at_once && checked && answers); // checks claimed_retirement_rule with retirement_entry_client::only_a_committed_seal_answers_without_the_account in retirement_entry::a_claimed_retirement_checks_the_account_before_it_answers
    }
    pub fn an_invalid_time_is_reported_before_a_missing_manager(member: &str) {
        let started = ordinary_admission::<u8>(Ok(5), Some(member), 2);
        let unmanaged = ordinary_admission::<u8>(Ok(5), None, 2);
        let neither = ordinary_admission::<u8>(Err(1), None, 2);
        let ghost start = started == Ok::<(i64, &str), u8>((5, member));
        assert(start && unmanaged == Err::<(i64, &str), u8>(2) && neither == Err::<(i64, &str), u8>(1)); // checks ordinary_admission_rule with retirement_entry_client::an_invalid_time_is_reported_before_a_missing_manager in retirement_entry::an_invalid_time_or_a_missing_manager_seals_nothing
    }

    pub fn only_a_valid_request_is_left_to_the_ordinary_path(member: &str) {
        let started = claimed_admission::<u8, u16, u32>(Ok(5), Some(member));
        let unmanaged = claimed_admission::<u8, u16, u32>(Ok(5), None);
        let neither = claimed_admission::<u8, u16, u32>(Err(1), None);
        let ghost start = started is Ok && started->Ok_0 == (5i64, member);
        let ghost first = neither is Err && neither->Err_0 == ClaimedEnd::<u8, u16, u32>::InvalidTime(1);
        assert(start && unmanaged is Err && unmanaged->Err_0 is NoManager && first); // checks claimed_admission_rule with retirement_entry_client::only_a_valid_request_is_left_to_the_ordinary_path in retirement_entry::an_invalid_time_or_a_missing_manager_seals_nothing
    }

    pub fn only_the_exact_errors_are_left_to_the_ordinary_path(near: &'static str)
        requires near@ != "sandbox cannot transition to retirement"@,
    {
        let exact = failed_attempts::<u8, u16, u32>(AttemptError::InvalidTransaction("sandbox cannot transition to retirement"), 7);
        let near = failed_attempts::<u8, u16, u32>(AttemptError::InvalidTransaction(near), 7);
        let other = failed_attempts::<u8, u16, u32>(AttemptError::Other, 7);
        let erasing = failed_attempts::<u8, u16, u32>(AttemptError::AccountDeletion, 7);
        let ghost failed = ClaimedEnd::<u8, u16, u32>::Failed(7);
        let ghost kept = near == failed && other == failed && erasing == ClaimedEnd::<u8, u16, u32>::Erasing(7);
        assert(exact is Refused && kept); // checks failed_attempts_rule with retirement_entry_client::only_the_exact_errors_are_left_to_the_ordinary_path in retirement_entry::every_store_error_keeps_its_place
    }
}
