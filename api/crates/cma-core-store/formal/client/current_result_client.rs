use cma_core_store::agent_capacity_recovery::{
    current_result::{current_result_action, current_result_publication_matches, CurrentResultAction, ResultPosition},
    result_rules::ResultPhase,
};
use vstd::prelude::*;

verus! {
    fn select_current_result() {
        let retained = ResultPosition { revision: 7, sequence: 40 };
        let later_output = ResultPosition { revision: 7, sequence: 41 };
        let same = current_result_action(retained, retained, ResultPhase::Admitted);
        assert(same is CheckRetainedAgent);
        let completed = current_result_action(retained, later_output, ResultPhase::Completed);
        assert(completed is ReadCurrentPublication);
        let backwards = current_result_action(later_output, retained, ResultPhase::Completed);
        assert(backwards is Refuse);
        let not_completed = current_result_action(retained, later_output, ResultPhase::Admitted);
        assert(not_completed is Refuse); // checks current_result_action_rule with current_result_client::select_current_result in recovery_current_result::later_result_requires_completed_work_and_both_coordinates
    }

    fn qualify_current_publication() {
        let position = ResultPosition { revision: 7, sequence: 41 };
        let exact = current_result_publication_matches(position, 7, 41);
        assert(exact);
        let future = current_result_publication_matches(position, 8, 41);
        assert(!future);
        let stale = current_result_publication_matches(position, 7, 40);
        assert(!stale); // checks current_result_publication_rule with current_result_client::qualify_current_publication in recovery_current_result::current_receipt_requires_both_exact_signed_coordinates
    }
}
