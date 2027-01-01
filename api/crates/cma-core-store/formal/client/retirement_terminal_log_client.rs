use cma_core_store::sandbox_storage::retirement_terminal_log::rules::*;
use cma_kit_mongo::guarded::PreemptionOutcome;
use vstd::prelude::*;

verus! {
    pub fn only_an_unproved_log_is_read_in_full() {
        let trusted = terminal_history(Some((7u64, Some(3u8))));
        let bare = terminal_history::<u64, u8>(Some((7u64, None)));
        let unproved = terminal_history::<u64, u8>(None);
        let ghost used = trusted == TerminalHistory::Trusted(7u64, 3u8);
        assert(used && bare is WithoutCheckpoint && unproved is Unproved); // checks terminal_history_rule with retirement_terminal_log_client::only_an_unproved_log_is_read_in_full in retirement_terminal_log::only_an_unproved_log_is_read_in_full
    }

    pub fn only_the_next_fence_closes_a_row() {
        let taken = retired_row_fence(PreemptionOutcome::Applied { fence: 5 }, 9u8);
        let stale = retired_row_fence(PreemptionOutcome::StaleFence, 9u8);
        let newer = retired_row_fence(PreemptionOutcome::Superseded, 9u8);
        assert(taken == Ok::<u64, u8>(5u64) && stale == Err::<u64, u8>(9u8) && newer == Err::<u64, u8>(9u8)); // checks retired_row_fence_rule with retirement_terminal_log_client::only_the_next_fence_closes_a_row in retirement_terminal_log::only_the_next_fence_closes_a_row
    }
}
