use cma_core_store::transaction_terminal::terminal_rules::{
    admission_cleanup, admitted_permit, cleanup_covered, cleanup_permits, command_outcome, guard_arming,
    guard_release, kill_custody, member_admission, member_admitted, member_mismatched, quarantine_capacity, quarantine_cleanup,
    CommandOutcome, KillCustody, KillReply, MemberAdmission, QuarantineEnd, SessionRelease,
};
use vstd::prelude::*;

verus! {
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

    pub fn an_empty_admission_never_reports_another_member(members: usize) {
        let empty = member_admission(true, 0, false);
        let others = member_admission(true, 2, false);
        let own = member_admission(true, 1, true);
        let foreign = member_admission(false, members, true);
        let (silent, reported) = (member_mismatched(&empty), member_mismatched(&others));
        let (admitted, refused) = (member_admitted(&own), member_admitted(&foreign));
        assert(!silent && reported && admitted && !refused); // checks member_admission_rule with transaction_terminal_client::an_empty_admission_never_reports_another_member in transaction_terminal::admission_names_only_its_own_session_and_members
    }

    pub fn only_a_dropped_quarantine_carries_its_permits(first: u64, second: u64) {
        let mut asked: Vec<u64> = Vec::new();
        asked.push(first);
        asked.push(second);
        let mut left: Vec<u64> = Vec::new();
        left.push(first);
        left.push(second);
        let requested = cleanup_permits(QuarantineEnd::Requested, asked);
        let dropped = cleanup_permits(QuarantineEnd::Dropped, left);
        assert(requested.released@ =~= seq![first, second] && requested.carried@.len() == 0 && dropped.carried@ =~= seq![first, second] && dropped.released@.len() == 0); // checks cleanup_permits_rule with transaction_terminal_client::only_a_dropped_quarantine_carries_its_permits in transaction_terminal::dropping_an_armed_quarantine_ends_only_its_session
    }

}
