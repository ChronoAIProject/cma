use cma_core_store::reconciliation_wait::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_late_reconciliation_gives_no_result(result: u8, error: u16) {
        let finished = reconciliation_answer::<u8, u16>(ReconciliationEnd::Finished(result));
        let stopped = reconciliation_answer::<u8, u16>(ReconciliationEnd::Stopped(error));
        let late = reconciliation_answer::<u8, u16>(ReconciliationEnd::Late);
        let ghost read = finished == ReconciliationAnswer::<u8, u16>::Result(result);
        let ghost lost = stopped == ReconciliationAnswer::<u8, u16>::Lost(error);
        assert(read && lost && late is RunsOn); // checks reconciliation_answer_rule with reconciliation_wait_client::a_late_reconciliation_gives_no_result in reconciliation_wait::a_late_reconciliation_is_refused_but_runs_to_its_end
    }
}
