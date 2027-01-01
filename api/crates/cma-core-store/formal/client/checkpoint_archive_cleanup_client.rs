use cma_core_store::checkpoint_objects::cleanup::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {
    fn tally(first: u8, second: u8) {
        let none = CleanupTally::<u8> { completed: 2, first_failure: None };
        let counted = cleanup_tally(none, Ok(3));
        assert(counted.completed == 5 && counted.first_failure is None);
        let failed = cleanup_tally(counted, Err(first));
        let later = cleanup_tally(failed, Err(second));
        let after = cleanup_tally(later, Ok(1));
        assert(later.completed == 5 && after.completed == 6);
        assert(after.first_failure == Some(first)); // checks cleanup_tally_rule with checkpoint_archive_cleanup_client::tally in checkpoint_archive_cleanup::a_failure_never_hides_an_earlier_one
    }

    fn answer(failure: u8) {
        let clean = cleanup_answer(CleanupTally::<u8> { completed: 4, first_failure: None });
        let failed = cleanup_answer(CleanupTally { completed: 4, first_failure: Some(failure) });
        assert(clean == Ok::<usize, u8>(4));
        assert(failed == Err::<usize, u8>(failure)); // checks cleanup_answer_rule with checkpoint_archive_cleanup_client::answer in checkpoint_archive_cleanup::a_cleanup_with_a_failure_gives_no_count
    }

    fn commit(error: u8) {
        let kept = fence_commit(&CommitResolution::<u8>::Committed);
        let retry = fence_commit(&CommitResolution::Retry(error));
        let failed = fence_commit(&CommitResolution::Failed(error));
        assert(kept is Kept && retry is Refused && failed is Refused);
        let unknown = fence_commit(&CommitResolution::Unknown(error));
        assert(unknown is Uncertain); // checks fence_commit_rule with checkpoint_archive_cleanup_client::commit in checkpoint_archive_cleanup::only_a_lost_answer_reads_the_fence_again
    }

    fn hold() {
        let held = hold_row(999, true, true);
        let finished = hold_row(0, false, true);
        let other = hold_row(0, true, false);
        assert(held is Held && finished is Next && other is Next);
        let beyond = hold_row(1_000, true, true);
        assert(beyond is TooMany); // checks hold_row_rule with checkpoint_archive_cleanup_client::hold in checkpoint_archive_cleanup::too_many_archives_give_no_answer
    }
}
