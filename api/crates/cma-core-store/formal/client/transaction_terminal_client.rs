use cma_core_store::transaction_terminal::terminal_rules::{
    admission_cleanup, admitted_permit, ambiguous_session, cleanup_covered, command_outcome,
    guard_arming, guard_release, kill_custody, member_admitted, member_mismatched,
    quarantine_admission, quarantine_capacity, quarantine_cleanup, quarantine_drop,
    quarantine_session_pair, scoped_quarantine, terminal_drop, AmbiguousSession, CommandOutcome,
    KillCustody, KillReply, MemberAdmission, SessionRelease, TerminalDrop,
};
use cma_core_store::transaction_terminal::terminal_rules::{quarantine_runtime, QuarantineRuntime};
use vstd::prelude::*;

verus! {
    pub fn cancellation_uses_the_original_spare(spare: u64) {
        let replaced = terminal_drop(Some(spare));
        let covered = terminal_drop(None::<u64>);
        assert(covered is Keep && (replaced matches TerminalDrop::Replace(value) && value == spare)); // checks terminal_drop_rule with transaction_terminal_client::cancellation_uses_the_original_spare in transaction_terminal::a_cancelled_terminal_guard_replaces_only_the_uncovered_session
    }

    pub fn only_the_scoped_session_is_covered() {
        let current = scoped_quarantine::<u8>(Ok(true));
        let another = scoped_quarantine::<u8>(Ok(false));
        let absent = scoped_quarantine(Err(42u8));
        assert(current && !another && !absent); // checks scoped_quarantine_rule with transaction_terminal_client::only_the_scoped_session_is_covered in transaction_terminal::a_cancelled_terminal_guard_replaces_only_the_uncovered_session
    }

    pub fn quarantine_compares_the_retained_session_before_the_requested_one(retained: u64, requested: u64) {
        let relation = |left: &u64, right: &u64| -> (less: bool) ensures less == (*left < *right), { *left < *right };
        let matched = quarantine_session_pair(&retained, &requested, relation);
        assert(matched == (retained < requested)); // checks quarantine_session_pair_rule with transaction_terminal_client::quarantine_compares_the_retained_session_before_the_requested_one in transaction_terminal::a_cancelled_terminal_guard_replaces_only_the_uncovered_session
    }

    pub fn admissions_keep_their_scope_and_permit_order(scope: u64, first: u64, second: u64) {
        let held = vec![first, second];
        let transferred = quarantine_admission(Some((scope, held)));
        let absent = quarantine_admission::<u64, u64>(None);
        let ghost expected = transferred.0 == Some(scope)
            && transferred.1@ == seq![first, second]
            && absent.0 is None && absent.1@.len() == 0;
        assert(expected); // checks quarantine_admission_rule with transaction_terminal_client::admissions_keep_their_scope_and_permit_order in transaction_terminal::a_cancelled_terminal_guard_replaces_only_the_uncovered_session
    }

    pub fn the_held_session_is_stashed_before_retirement(session: u64) {
        let held = ambiguous_session(Some(session));
        let released = ambiguous_session(None::<u64>);
        assert((held matches AmbiguousSession::StashBeforeRetiring(value) && value == session) && released is Retire); // checks ambiguous_session_rule with transaction_terminal_client::the_held_session_is_stashed_before_retirement in transaction_terminal::ambiguous_cleanup_retires_the_epoch_before_releasing_admission
    }

    pub fn only_armed_drop_carries_the_permits() {
        let armed = quarantine_drop(true);
        let disarmed = quarantine_drop(false);
        assert(armed is CarryPermits && disarmed is Keep); // checks quarantine_drop_rule with transaction_terminal_client::only_armed_drop_carries_the_permits in transaction_terminal::dropping_an_armed_quarantine_ends_only_its_session
    }

    pub fn an_outer_owner_keeps_cancellation(admitted: bool, quarantined: bool) {
        let covered = cleanup_covered(admitted, quarantined);
        let nobody = cleanup_covered(false, false);
        let by_quarantine = cleanup_covered(false, true);
        assert((admitted ==> covered) && !nobody && by_quarantine); // checks cleanup_covered_rule with transaction_terminal_client::an_outer_owner_keeps_cancellation in transaction_terminal::an_outer_owner_leaves_the_inner_guard_unarmed
        let armed = guard_arming(true, covered);
        let unasked = guard_arming(false, nobody);
        let alone = guard_arming(true, nobody);
        assert((covered ==> !armed) && !unasked && alone); // checks guard_arming_rule with transaction_terminal_client::an_outer_owner_keeps_cancellation in transaction_terminal::an_outer_owner_leaves_the_inner_guard_unarmed
    }

    pub fn the_admission_receives_the_session_first(armed: Option<bool>) {
        let admitted = guard_release(true, armed);
        let own = guard_release(false, Some(true));
        let replaced = guard_release(false, Some(false));
        let unarmed = guard_release(false, None);
        assert(admitted is HandToAdmission && own is EndServerSession && replaced is ReturnToPool && unarmed is ReturnToPool); // checks guard_release_rule with transaction_terminal_client::the_admission_receives_the_session_first in transaction_terminal::one_cleanup_starts_after_both_owners_release
    }

    pub fn cleanup_needs_every_owned_part(session: u64, permits: u64, slot: u64) {
        let both = admission_cleanup(Some(session), Some(permits));
        let held = admission_cleanup(Some(session), None::<u64>);
        let absent = admission_cleanup(None::<u64>, Some(permits));
        assert(both == Some((session, permits)) && held is None && absent is None); // checks admission_cleanup_rule with transaction_terminal_client::cleanup_needs_every_owned_part in transaction_terminal::one_cleanup_starts_after_both_owners_release
        let all = quarantine_cleanup(Some(session), Some(permits), Some(slot));
        let freed = quarantine_cleanup(Some(session), Some(permits), None::<u64>);
        assert(all == Some((session, permits, slot)) && freed is None); // checks quarantine_cleanup_rule with transaction_terminal_client::cleanup_needs_every_owned_part in transaction_terminal::only_an_acknowledged_kill_keeps_the_client_epoch
    }

    pub fn an_admission_names_its_own_session(permit: u64, any_member: bool, this_member: bool) {
        let same = admitted_permit(true, Some(permit));
        let other = admitted_permit(false, Some(permit));
        assert(same == Some(permit) && other is None); // checks admitted_permit_rule with transaction_terminal_client::an_admission_names_its_own_session in transaction_terminal::admission_names_only_its_own_session_and_members
        let foreign = MemberAdmission { same_session: false, any_member, this_member };
        let named = MemberAdmission { same_session: true, any_member: true, this_member: true };
        let others = MemberAdmission { same_session: true, any_member: true, this_member: false };
        let empty = MemberAdmission { same_session: true, any_member: false, this_member: false };
        let foreign_admitted = member_admitted(&foreign);
        let named_admitted = member_admitted(&named);
        let others_admitted = member_admitted(&others);
        assert(!foreign_admitted && named_admitted && !others_admitted); // checks member_admitted_rule with transaction_terminal_client::an_admission_names_its_own_session in transaction_terminal::admission_names_only_its_own_session_and_members
        let foreign_mismatch = member_mismatched(&foreign);
        let named_mismatch = member_mismatched(&named);
        let others_mismatch = member_mismatched(&others);
        let empty_mismatch = member_mismatched(&empty);
        assert(!foreign_mismatch && !named_mismatch && others_mismatch && !empty_mismatch); // checks member_mismatched_rule with transaction_terminal_client::an_admission_names_its_own_session in transaction_terminal::admission_names_only_its_own_session_and_members
    }

    pub fn an_uncertain_kill_retires_the_client() {
        let known = kill_custody(&KillReply::Acknowledged);
        let refused = kill_custody(&KillReply::Refused);
        let late = kill_custody(&KillReply::DeadlineElapsed);
        assert(known is ReturnSession && refused is RetireEpoch && late is RetireEpoch); // checks kill_custody_rule with transaction_terminal_client::an_uncertain_kill_retires_the_client in transaction_terminal::only_an_acknowledged_kill_keeps_the_client_epoch
    }

    pub fn a_code_matters_only_on_failure(code: Option<i32>) {
        let completed = command_outcome(false, code);
        let conflict = command_outcome(true, Some(112));
        let duplicate = command_outcome(true, Some(11000));
        let transport = command_outcome(true, None);
        assert(completed is Succeeded && conflict is WriteConflict && duplicate is DriverError && transport is DriverError); // checks command_outcome_rule with transaction_terminal_client::a_code_matters_only_on_failure in transaction_terminal::command_outcomes_keep_the_recorded_labels
    }

    pub fn a_quarantine_keeps_both_limits(size: usize, nanos: u128) {
        let accepted = quarantine_capacity(size, nanos);
        let empty = quarantine_capacity(0, 1);
        let smallest = quarantine_capacity(1, 1);
        let middle = quarantine_capacity(17, 250_000_001);
        let largest = quarantine_capacity(64, 10_000_000_000);
        let overflow = quarantine_capacity(65, 1);
        let zero = quarantine_capacity(1, 0);
        let late = quarantine_capacity(1, 10_000_000_001);
        let valid = 1 <= size && size <= 64 && 1 <= nanos && nanos <= 10_000_000_000;
        assert((valid ==> accepted == Some((size, nanos as u64))) && (!valid ==> accepted is None) && empty is None && smallest == Some((1usize, 1u64)) && middle == Some((17usize, 250_000_001u64)) && largest == Some((64usize, 10_000_000_000u64)) && overflow is None && zero is None && late is None); // checks quarantine_capacity_rule with transaction_terminal_client::a_quarantine_keeps_both_limits in transaction_terminal::a_quarantine_refuses_zero_and_keeps_the_supplied_capacity
    }
    pub fn a_failed_runtime_lookup_retires_the_same_custody(held: u64, runtime: u64, error: u64) {
        let none = quarantine_runtime::<u64, u64, u64>(None);
        let kill = quarantine_runtime::<u64, u64, u64>(Some((held, Ok(runtime))));
        let retire = quarantine_runtime::<u64, u64, u64>(Some((held, Err(error))));
        assert(none is NoCustody && (kill matches QuarantineRuntime::Kill(custody, chosen) && custody == held && chosen == runtime) && (retire matches QuarantineRuntime::RetireWithoutKill(custody, original) && custody == held && original == error)); // checks quarantine_runtime_rule with transaction_terminal_client::a_failed_runtime_lookup_retires_the_same_custody in transaction_terminal::unavailable_cleanup_runtime_retires_the_original_epoch
    }
}
