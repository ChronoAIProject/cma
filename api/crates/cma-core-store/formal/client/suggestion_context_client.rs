use cma_core_store::suggestions::context::rules::*;
use vstd::prelude::*;

verus! {
    fn range(after: u64, through: u64, limit: u64) {
        let exact = suggestion_range_readable(10, 138, 128);
        assert(exact); // checks suggestion_range_rule with suggestion_context_client::range in suggestion_context::a_long_log_range_is_not_read
        let longer = suggestion_range_readable(10, 139, 128);
        assert(!longer);
        let backwards = suggestion_range_readable(11, 10, 0);
        assert(backwards);
        let readable = suggestion_range_readable(after, through, limit);
        assert(readable == (through as int <= after as int + limit as int));
    }

    fn lineage(agent: Option<u64>, parent: Option<u64>) {
        let running = suggestion_lineage_runs(Some(4), Some(2));
        assert(running); // checks suggestion_lineage_rule with suggestion_context_client::lineage in suggestion_context::both_parents_need_a_running_generation
        let stopped_agent = suggestion_lineage_runs(Some(0), Some(2));
        assert(!stopped_agent);
        let stopped_parent = suggestion_lineage_runs(Some(4), Some(0));
        assert(!stopped_parent);
        let no_parent = suggestion_lineage_runs(Some(4), None);
        assert(!no_parent);
        let runs = suggestion_lineage_runs(agent, parent);
        assert(agent.is_none() || parent.is_none() ==> !runs);
    }

    fn turn(started: u64, ended: u64, limit: u64) {
        let last = suggestion_turn(true, Some((4, 131)), 128);
        assert(last == Some(SuggestionTurn { after: 3, through: 131 })); // checks suggestion_turn_rule with suggestion_context_client::turn in suggestion_context::only_a_short_finished_turn_earns_a_suggestion
        let long = suggestion_turn(true, Some((4, 132)), 128);
        assert(long.is_none());
        let unnumbered = suggestion_turn(true, Some((0, 7)), 128);
        assert(unnumbered.is_none());
        let refused = suggestion_turn(false, Some((4, 7)), 128);
        assert(refused.is_none());
        let unfinished = suggestion_turn(true, None, 128);
        assert(unfinished.is_none());
        if let Some(turn) = suggestion_turn(true, Some((started, ended)), limit) {
            assert(turn.after < started && turn.through == ended);
        }
    }

    fn batch_step(previous: u64, sequence: u64) {
        let next = suggestion_batch_step(Some(6), 7, true);
        assert(next); // checks suggestion_batch_step_rule with suggestion_context_client::batch_step in suggestion_context::a_batch_has_no_gap_and_no_foreign_row
        let first = suggestion_batch_step(None, 6, true);
        assert(first);
        let gap = suggestion_batch_step(Some(6), 8, true);
        assert(!gap);
        let foreign = suggestion_batch_step(Some(6), 7, false);
        assert(!foreign);
        let wrapped = suggestion_batch_step(Some(u64::MAX), 0, true);
        assert(!wrapped);
        let accepted = suggestion_batch_step(Some(previous), sequence, true);
        assert(accepted ==> previous < sequence);
    }

    fn batch_end(head: u64) {
        let complete = suggestion_batch_end(Some(7), 7);
        assert(complete); // checks suggestion_batch_end_rule with suggestion_context_client::batch_end in suggestion_context::a_batch_ends_at_the_last_row_of_its_agent
        let short = suggestion_batch_end(Some(6), 7);
        assert(!short);
        let empty = suggestion_batch_end(None, head);
        assert(!empty);
    }

    fn row(sequence: u64, stored: bool) {
        let turn = SuggestionTurn { after: 3, through: 7 };
        let kept = suggestion_row_accepted(4, turn, true);
        assert(kept); // checks suggestion_row_rule with suggestion_context_client::row in suggestion_context::an_appended_row_of_the_turn_must_be_stored
        let lost = suggestion_row_accepted(7, turn, false);
        assert(!lost);
        let outside = suggestion_row_accepted(8, turn, false);
        assert(outside);
        let accepted = suggestion_row_accepted(sequence, turn, stored);
        assert(stored ==> accepted);
    }

    fn read_error(error: u64, unavailable: u64) {
        let own = suggestion_read_error(Ok::<u64, bool>(5), 9);
        assert(own == 5); // checks suggestion_read_error_rule with suggestion_context_client::read_error in suggestion_context::each_failure_keeps_its_kind
        let driver = suggestion_read_error(Err::<u64, bool>(true), 9);
        assert(driver == 9);
        let kept = suggestion_read_error(Ok::<u64, bool>(error), unavailable);
        assert(kept == error);
    }
}
