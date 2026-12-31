use cma_core_store::sandbox_quarantine::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    pub fn only_an_unmarked_unreadable_row_is_damaged(sandbox: u8) {
        let marked = first_look(true, Some(sandbox));
        let healthy = first_look(false, Some(sandbox));
        let damaged = first_look(false, None::<u8>);
        assert(marked is Held && healthy == FirstLook::Healthy(sandbox) && damaged is Damaged); // checks first_look_rule with sandbox_quarantine_client::only_an_unmarked_unreadable_row_is_damaged in sandbox_quarantine::a_first_look_passes_over_marks_and_serves_healthy_rows
    }

    pub fn only_a_known_unreadable_unclaimed_row_is_marked(sandbox: u8) {
        let row = |known: bool, healthy: Option<u8>, claimed: bool| -> (row: Option<CurrentRow<u8>>)
            ensures row == Some(CurrentRow { known, healthy, claimed })
        { Some(CurrentRow { known, healthy, claimed }) };
        let gone = recheck(None::<CurrentRow<u8>>);
        let unknown = recheck(row(false, None, false));
        let repaired = recheck(row(true, Some(sandbox), true));
        let claimed = recheck(row(true, None, true));
        let damaged = recheck(row(true, None, false));
        let ghost kept = gone == Checked::Kept(Kept::<u8>::Gone) && unknown == Checked::Kept(Kept::<u8>::Unknown)
            && repaired == Checked::Kept(Kept::Healthy(sandbox)) && claimed == Checked::Kept(Kept::<u8>::Claimed);
        assert(kept && damaged is Damaged); // checks recheck_rule with sandbox_quarantine_client::only_a_known_unreadable_unclaimed_row_is_marked in sandbox_quarantine::a_recheck_marks_only_a_row_that_is_still_damaged
    }

    pub fn only_one_matched_row_is_committed() {
        let (none, one, two) = (marks_one_row(0), marks_one_row(1), marks_one_row(2));
        assert(!none && one && !two); // checks marks_one_row_rule with sandbox_quarantine_client::only_one_matched_row_is_committed in sandbox_quarantine::a_recheck_marks_only_a_row_that_is_still_damaged
    }

    pub fn only_a_confirmed_commit_is_a_mark(error: u8) {
        let marked = quarantine_step::<u8, u8>(QuarantineEnd::Sent(CommitResolution::Committed));
        let unknown = quarantine_step::<u8, u8>(QuarantineEnd::Sent(CommitResolution::Unknown(error)));
        let changed = quarantine_step::<u8, u8>(QuarantineEnd::Unmatched);
        let lost = quarantine_step::<u8, u8>(QuarantineEnd::Failed { stage: QuarantineStage::Write, transient: true, error });
        let refused = quarantine_step::<u8, u8>(QuarantineEnd::Failed { stage: QuarantineStage::Session, transient: true, error });
        let ghost again = unknown is Again && changed is Again && lost is Again;
        assert(marked is Marked && again && refused is Refused); // checks quarantine_step_rule with sandbox_quarantine_client::only_a_confirmed_commit_is_a_mark in sandbox_quarantine::only_a_lost_attempt_is_repeated
    }
}
