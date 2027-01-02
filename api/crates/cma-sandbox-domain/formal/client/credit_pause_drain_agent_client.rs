use cma_sandbox_domain::owner_pause::drain_agent::{
    credit_pause_drain_agent, CreditPauseAgentFacts, CreditPauseOperationState as Operation,
    CreditPauseSkillState as Skill, FirstMessageDelivery as First,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_credit_pause_drain_agent() {
    let base = CreditPauseAgentFacts {
        status: AgentStatus::Paused, turn: None, timeout: false, operation_lease: false,
        cleanup_count: 0, cleanup_not_before: None, latest_skill: Some(Skill::Failed),
        requested_stop: false, operation: Some(Operation::WriteConfirmed),
        first_message: Some(First::Queued),
    };
    let accepted = credit_pause_drain_agent(&base);
    let confirmed_first = credit_pause_drain_agent(&CreditPauseAgentFacts {
        first_message: Some(First::WriteConfirmed), ..base
    });
    let recovery = credit_pause_drain_agent(&CreditPauseAgentFacts {
        operation: Some(Operation::RecoveryRequired), ..base
    });
    let pending_skill = credit_pause_drain_agent(&CreditPauseAgentFacts {
        latest_skill: Some(Skill::Pending), ..base
    });
    let held_lease = credit_pause_drain_agent(&CreditPauseAgentFacts {
        operation_lease: true, ..base
    });
    let cleanup = credit_pause_drain_agent(&CreditPauseAgentFacts {
        cleanup_count: 1, ..base
    });
    let cleanup_retry = credit_pause_drain_agent(&CreditPauseAgentFacts {
        cleanup_not_before: Some(""), ..base
    });
    let terminal_first = credit_pause_drain_agent(&CreditPauseAgentFacts {
        first_message: Some(First::Failed), ..base
    });
    let ghost exact = accepted && terminal_first && !confirmed_first && !recovery
        && !pending_skill && !held_lease && !cleanup && !cleanup_retry;
    assert(exact); // checks credit_pause_drain_agent_result with credit_pause_drain_agent_client::check_credit_pause_drain_agent in owner_pause::credit_pause_drain_observes_each_original_slot
}

}
