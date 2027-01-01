use cma_core_store::agent_capacity_recovery::{
    result_rules::ResultPhase,
    settlement_claim::recovery_claim_is_terminal,
};
use vstd::prelude::*;

verus! {
    fn claim_returns_the_original_terminal_work() {
        let admitted = recovery_claim_is_terminal(ResultPhase::Admitted);
        let attaching = recovery_claim_is_terminal(ResultPhase::Attaching);
        let completed = recovery_claim_is_terminal(ResultPhase::Completed);
        assert(!admitted && !attaching && completed);
        let superseded = recovery_claim_is_terminal(ResultPhase::Superseded);
        assert(superseded); // checks recovery_claim_terminal_rule with settlement_claim_client::claim_returns_the_original_terminal_work in recovery_settlement_claim::claim_preserves_completed_and_superseded_work
    }
}
